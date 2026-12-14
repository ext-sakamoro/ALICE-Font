//! ALICE-Font — pixel parity of the lattice shaders, reading the outline textures and the displacement texture,
//! against the CPU drawing of the same lattices
//!
//! ```sh
//! cargo run --release --example lattice_texture_parity --features serde -- parity.html [n] [px]
//! ```
//!
//! Writes a page that draws `P + 2` glyphs, `P` = [`lattice_per_row`]`(n)` (blocks a row of the displacement
//! texture), each on its own `n x n` lattice moved by a smooth displacement of its own (regular everywhere:
//! `det J > 0`, checked here), with [`LATTICE_OUTLINE_VERT_GLSL`] / [`LATTICE_OUTLINE_FRAG_GLSL`]. The last
//! two glyphs sit in the second row of blocks: the page compares a text whose displacements wrap to a second
//! row. `n` defaults to 4 (`P = 341`, 343 glyphs, a light page); `n = 64` fills a row to 2,046 of 2,048 texels
//! (`P = 31`, 33 glyphs, a page of about 140 MB). `px` (pixels per em) defaults to 20. The page reads the pixels back
//! and compares each with the CPU drawing ([`GlyphLattice::rest_point`] per covering triangle of the grown
//! mesh, then the coverage of [`texture_reference::signed_distance`] at the rest point, the most ink of all
//! triangles that draw the pixel). The CPU side never reads the displacement texture: it solves from each
//! glyph's [`GlyphLattice`], so a block read from the wrong place on the GPU (a wrong `uLatticePerRow`, a row
//! dropped) differs from it. The page logs one line, `parity: pixels P, edge E, off-by-1 A, worse W`, and the
//! run passes when `W = 0` and `E > 0`.
//!
//! The tolerance (one 8-bit level) is the one measured for the lattice path in a regular state on three WebGL2
//! back ends (`outline::lattice` module doc): the GPU and the CPU solve the rest point with the same expressions
//! from the same f32 values and differ in rounding only, below one 8-bit step of coverage.
//!
//! SPDX-License-Identifier: LicenseRef-Proprietary; Sample outlines: synthetic, not from any copyrighted font.
//! Author: Moroya Sakamoto

use alice_font::outline::lattice::{
    lattice_displacements, lattice_per_row, lattice_vertices, rest_lattice, GlyphLattice,
    LATTICE_OUTLINE_FRAG_GLSL, LATTICE_OUTLINE_VERT_GLSL, LATTICE_VERTEX_FLOATS,
};
use alice_font::outline::{
    pack_outline_string, texture_reference, OutlineGlyph, OUTLINE_TEXTURE_WIDTH,
};
use std::io::Write;

const TEMPLATE_HTML: &str = include_str!("template.html");
const K: usize = 1;
const Y_PAD_EM: f32 = 0.15;
const ANTI_ALIAS_EM: f32 = 0.004;

/// a circle of 120 points around (0.5, 0.5), clockwise when `hole`
#[allow(clippy::cast_precision_loss)]
fn ring(r: f32, hole: bool, s: f32) -> Vec<[f32; 2]> {
    (0..120)
        .map(|k| {
            let a = std::f32::consts::TAU * k as f32 / 120.0;
            let a = if hole { -a } else { a };
            [0.5 + s + r * a.cos(), 0.5 + r * a.sin()]
        })
        .collect()
}

/// glyph `g`'s nodes: the rest lattice moved by a smooth displacement of its own amplitude and phase
#[allow(clippy::cast_precision_loss)]
fn nodes(n: usize, g: usize) -> Vec<[f32; 2]> {
    let gf = g as f32;
    // amplitudes cycle (small enough that det J > 0 everywhere), phases do not: no two glyphs move alike
    let cf = (g % 30) as f32;
    let (a, b) = (0.02 + 0.0006 * cf, 0.015 + 0.0004 * cf);
    let (fa, fb) = (0.137 * gf, 0.291 * gf);
    let tau = std::f32::consts::TAU;
    rest_lattice(n)
        .expect("n is in range")
        .iter()
        .map(|&[x, y]| {
            [
                x + a * (tau * (y + fa)).sin(),
                y + b * (tau * (x + fb)).sin(),
            ]
        })
        .collect()
}

/// the shader's smoothstep in f32
fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn cross(a: [f32; 2], b: [f32; 2]) -> f32 {
    a[0] * b[1] - a[1] * b[0]
}

fn sub(a: [f32; 2], b: [f32; 2]) -> [f32; 2] {
    [a[0] - b[0], a[1] - b[1]]
}

/// whether `q` is in the triangle `t` (edges included, either orientation)
fn holds(t: &[[f32; 2]; 3], q: [f32; 2]) -> bool {
    let [a, b, c] = *t;
    let e = [
        cross(sub(b, a), sub(q, a)),
        cross(sub(c, b), sub(q, b)),
        cross(sub(a, c), sub(q, c)),
    ];
    (e.iter().all(|x| *x >= 0.0) || e.iter().all(|x| *x <= 0.0)) && e.iter().any(|x| *x != 0.0)
}

#[allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::too_many_lines
)]
fn main() {
    let args: Vec<String> = std::env::args().collect();
    let out_path = args
        .get(1)
        .cloned()
        .unwrap_or_else(|| "lattice_texture_parity.html".into());
    let n: usize = args.get(2).map_or(4, |a| a.parse().expect("n: an integer"));
    let px_per_em: f32 = args
        .get(3)
        .map_or(20.0, |a| a.parse().expect("px: a number"));
    let per_row = lattice_per_row(n);
    let glyphs = per_row + 2;
    let shift = std::cell::Cell::new(0.0f32);
    let text: String = std::iter::repeat_n('◎', glyphs).collect();
    let payload = pack_outline_string(&text, |_| {
        // a different shift per glyph (cycling, so a long text stays inside its boxes)
        shift.set((shift.get() + 0.002) % 0.06);
        let s = shift.get() - 0.03;
        Some(OutlineGlyph {
            codepoint: '◎',
            contours: vec![ring(0.36, false, s), ring(0.24, true, s)],
            advance: 1.0,
        })
    })
    .expect("the parity text packs");
    let tex = payload.to_textures();
    let lattices: Vec<GlyphLattice> = (0..glyphs)
        .map(|g| {
            let l = GlyphLattice::new(n, K, &nodes(n, g)).expect("the lattice is in range");
            assert!(!l.regularity().folded(), "glyph {g}'s lattice is regular");
            l
        })
        .collect();
    let disp = lattice_displacements(&lattices).expect("the displacements fit");
    assert_eq!(disp.per_row(), per_row);
    assert!(glyphs > per_row, "the text wraps to a second row of blocks");
    let mut vertices = Vec::new();
    for (g, l) in lattices.iter().enumerate() {
        lattice_vertices(g, glyphs, l.triangles(), &mut vertices).expect("slot in range");
    }
    let vertex_count = vertices.len() / LATTICE_VERTEX_FLOATS;

    let total_advance = payload.total_advance();
    let em_h = 1.0 + 2.0 * Y_PAD_EM;
    let w = (total_advance * px_per_em).round() as usize;
    let h = (em_h * px_per_em).round() as usize;
    let (wf, hf) = (w as f32, h as f32);
    let canvas_aspect = wf / hf.max(1.0);
    let glyph_aspect = total_advance / em_h;
    let (mut sx, mut sy) = (1.0f32, 1.0f32);
    if glyph_aspect >= canvas_aspect {
        sy = canvas_aspect / glyph_aspect;
    } else {
        sx = glyph_aspect / canvas_aspect;
    }

    // expected red channel, rows from the bottom (as readPixels returns them): per triangle of each glyph's
    // grown mesh, the pixels whose centre it holds, solved and evaluated as the fragment shader does; the most
    // ink of all that draw a pixel
    let mut cover: Vec<Option<f32>> = vec![None; w * h];
    for (g, (at, l)) in payload.layout().iter().zip(&lattices).enumerate() {
        let advance = at.advance;
        let px = [
            total_advance / (wf.max(1.0) * sx * advance.max(1e-30)),
            1.0 / (hf.max(1.0) * sy),
        ];
        for tri in l.triangles() {
            let gr = [0, 1, 2].map(|i| {
                [
                    tri.deformed[i][0] + tri.outward[i][0] * px[0],
                    tri.deformed[i][1] + tri.outward[i][1] * px[1],
                ]
            });
            // the triangle's box in pixels (x from the glyph box's u, y from v; rows from the bottom)
            let to_col = |u: f32| ((at.x_offset + u * advance) / total_advance * 2.0 - 1.0) * sx;
            let to_row = |v: f32| (v * 2.0 - 1.0) * sy;
            let (mut c0, mut c1, mut r0, mut r1) = (f32::MAX, f32::MIN, f32::MAX, f32::MIN);
            for p in &gr {
                let (nx, ny) = (to_col(p[0]), to_row(p[1]));
                let (cx, cy) = ((nx + 1.0) * 0.5 * wf, (ny + 1.0) * 0.5 * hf);
                c0 = c0.min(cx);
                c1 = c1.max(cx);
                r0 = r0.min(cy);
                r1 = r1.max(cy);
            }
            let col_lo = (c0 - 1.0).floor().max(0.0) as usize;
            let col_hi = ((c1 + 1.0).ceil() as usize).min(w);
            let row_lo = (r0 - 1.0).floor().max(0.0) as usize;
            let row_hi = ((r1 + 1.0).ceil() as usize).min(h);
            for row in row_lo..row_hi {
                let ay = row as f32 + 0.5;
                let ny = 1.0 - (hf - ay) / hf * 2.0;
                let v = (ny / sy + 1.0) * 0.5;
                for col in col_lo..col_hi {
                    let ax = col as f32 + 0.5;
                    let nx = ax / wf * 2.0 - 1.0;
                    let x_em = (nx / sx + 1.0) * 0.5 * total_advance;
                    let q = [(x_em - at.x_offset) / advance, v];
                    if !holds(&gr, q) {
                        continue;
                    }
                    let Some([ru, rv]) = l.rest_point(tri, q, px) else {
                        continue;
                    };
                    if advance <= 0.0 || !(0.0..1.0).contains(&ru) || !(0.0..1.0).contains(&rv) {
                        continue;
                    }
                    let d = texture_reference::signed_distance(&tex, g, [ru, rv * em_h - Y_PAD_EM]);
                    let c = 1.0 - smoothstep(-ANTI_ALIAS_EM, ANTI_ALIAS_EM, d);
                    let slot = &mut cover[row * w + col];
                    *slot = Some(slot.map_or(c, |m: f32| m.max(c)));
                }
            }
        }
    }
    let expected: Vec<u8> = cover
        .iter()
        .map(|c| (c.unwrap_or(0.0) * 255.0).round() as u8)
        .collect();
    let drawn = cover.iter().filter(|c| c.is_some()).count();

    let html = TEMPLATE_HTML
        .replace("{{W}}", &w.to_string())
        .replace("{{H}}", &h.to_string())
        .replace("{{OUTLINE_WIDTH}}", &OUTLINE_TEXTURE_WIDTH.to_string())
        .replace("{{POINTS_ROWS}}", &tex.points_rows().to_string())
        .replace("{{CONTOURS_ROWS}}", &tex.contours_rows().to_string())
        .replace("{{GLYPHS_ROWS}}", &tex.glyphs_rows().to_string())
        .replace("{{DISP_W}}", &disp.width().to_string())
        .replace("{{DISP_H}}", &disp.height().to_string())
        .replace("{{PER_ROW}}", &disp.per_row().to_string())
        .replace("{{N}}", &n.to_string())
        .replace("{{K}}", &K.to_string())
        .replace("{{VERTEX_FLOATS}}", &LATTICE_VERTEX_FLOATS.to_string())
        .replace("{{VERTEX_COUNT}}", &vertex_count.to_string())
        .replace("{{TOTAL_ADVANCE}}", &format!("{total_advance:?}"))
        .replace("{{Y_PAD_EM}}", &format!("{Y_PAD_EM:?}"))
        .replace("{{ANTI_ALIAS_EM}}", &format!("{ANTI_ALIAS_EM:?}"))
        .replace("{{VERT_SHADER}}", LATTICE_OUTLINE_VERT_GLSL)
        .replace("{{FRAG_SHADER}}", LATTICE_OUTLINE_FRAG_GLSL)
        .replace(
            "{{POINTS_JSON}}",
            &serde_json::to_string(tex.points()).expect("json"),
        )
        .replace(
            "{{CONTOURS_JSON}}",
            &serde_json::to_string(tex.contours()).expect("json"),
        )
        .replace(
            "{{GLYPHS_JSON}}",
            &serde_json::to_string(tex.glyphs()).expect("json"),
        )
        .replace(
            "{{DISP_JSON}}",
            &serde_json::to_string(disp.texels()).expect("json"),
        )
        .replace(
            "{{VERTICES_JSON}}",
            &serde_json::to_string(&vertices).expect("json"),
        )
        .replace(
            "{{EXPECTED_JSON}}",
            &serde_json::to_string(&expected).expect("json"),
        );
    std::fs::File::create(&out_path)
        .and_then(|mut f| f.write_all(html.as_bytes()))
        .unwrap_or_else(|e| panic!("failed to write {out_path}: {e}"));
    let edge = expected.iter().filter(|&&e| e > 0 && e < 255).count();
    println!(
        "wrote {out_path}: {w}x{h} px, {glyphs} glyphs on {n}x{n} lattices (k {K}), {per_row} blocks a row, displacement texture {}x{}, {vertex_count} vertices, {drawn} pixels drawn, {edge} edge pixels expected",
        disp.width(),
        disp.height()
    );
}
