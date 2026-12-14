//! ALICE-Font — pixel parity of the lattice shaders, reading the outline textures and the displacement texture,
//! against the CPU drawing of the same lattices
//!
//! ```sh
//! cargo run --release --example lattice_texture_parity --features serde -- parity.html [n] [px] [probe|floor|floor-tail]
//! node examples/lattice_texture_parity/run.mjs parity.html [swiftshader|vulkan|gl-egl] [--hardware]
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
//! dropped) differs from it. The page logs one line, `parity: pixels P, edge E, off-by-1 A, worse W, max M,
//! bound B, PASS|FAIL`, and passes when `M <= B` and `E > 0`.
//!
//! `run.mjs` loads the page in headless Chromium (ANGLE's back end of choice) once as written, which must
//! PASS, and once per mutant the page carries (`?mutant=per-row+1`, `per-row-1`: a wrong `uLatticePerRow`;
//! `row`: the row term of the block address dropped from the shader; `contour-block`: a glyph's first contour
//! taken as `glyphIdx x 24`, the per-glyph block the shaders had before), each of which must FAIL; a missing
//! `parity:` line or an error fails the run, and `--hardware` refuses a software renderer.
//!
//! The bound `B` is derived for each scene from its own parameters ([`ByteBound::derive`]: the line's total
//! advance, the canvas fit, the anti-alias width, `||J^-1||` of the lattices and the largest displacement),
//! as the largest difference f32 rounding alone can make between the two sides. The largest term is the
//! pixel's glyph-box point: it is computed through `x_em`, which grows with the line's length, so a long line
//! carries an absolute rounding of the point the lattice solve then passes on (measured: 3.4e-5 em of the
//! point, and the same of the rest point, at the pixels that differ by 2 levels on a desktop data-centre GPU).
//! The two scenes check different things for that reason: at `n = 4` (a 343-em line, 20 px/em) the bound is
//! 37 levels, about 14 % of the range, so that scene proves the addressing of the blocks (a misread block
//! moves pixels by up to 255 levels) and not the values; the value parity rests on `n = 64` (a 33-em line,
//! 48 px/em), whose bound is 4 levels.
//! Measured at `n = 4` on a data-centre GPU (ANGLE Vulkan and GL-EGL): 11 pixels differ by 2 levels, about 5 % of the
//! derived 37; this is the f32 rounding the bound allows, not a defect (the scene proves addressing, not values).
//!
//! Before writing the page the generator renders the CPU side again with each glyph reading another glyph's
//! block (the next block, the previous one, a row dropped, and the blocks `uLatticePerRow = P - 1` and
//! `P + 1` address) and takes, for each, the smallest over the glyphs it moves of that glyph's largest pixel
//! change (pixels attributed to a glyph by its advance box). If any is not above `B` the generator refuses
//! (exit 2): a scene whose bound could hide one misaddressed glyph is not written. Per glyph, because a real
//! `uLatticePerRow` off by one misreads only the glyphs from `P - 1` on. `floor` moves every glyph alike, and
//! `floor-tail` only the glyphs from `P - 2` on, the two cases it must refuse; `probe` adds the solved point
//! and distance of every pixel to the page, read back from the GPU through a float target, and logs the gaps.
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

/// The scene's parameters the bound on the GPU / CPU difference depends on
struct BoundInputs {
    /// the text's total advance (em): the glyph-box point of a pixel is computed through `x_em` up to it
    total_advance: f64,
    /// one glyph's advance (em)
    advance: f64,
    /// the canvas fit scales of the shader (`sX`, `sY`)
    sx: f64,
    sy: f64,
    /// the em box height with padding, and the anti-alias half-width (em)
    em_h: f64,
    anti_alias_em: f64,
    /// the largest `1 / smallest singular value of J` over the glyphs' lattices (`regularity()`)
    inv_j: f64,
    /// the largest displacement component of any node
    disp_max: f64,
}

/// The largest `|GPU byte - CPU byte|` rounding alone can make in this scene
struct ByteBound {
    levels: u8,
    parts: String,
}

impl ByteBound {
    /// The bound, term by term (`u = 2^-24`, the unit roundoff of f32). Both sides evaluate the same
    /// expressions in f32; the GPU (GLSL ES 3.00 highp) rounds `+ - *` correctly and `/` within 2.5 ulp
    /// (`5u` relative), a fused multiply-add only removes a rounding, and the CPU rounds every operation
    /// correctly, so the GPU model bounds both sides and their difference is at most twice it.
    /// 1. the pixel's glyph-box point `q` (fragment shader lines `nx = at.x / w * 2 - 1` to `u0`): `nx`
    ///    within `11u`, `nx / sX` within `16u / sX`, `+ 1` adds `u (1 + 1 / sX)`, `* 0.5 * T` gives `x_em`
    ///    within `T u (9 / sX + 1)`; `(x_em - x_off) / advance` adds `2u` (|u0| <= 2) before the division and
    ///    `10u` after: the error grows with the line's length `T`, not with the glyph; `v0` within
    ///    `0.5 u (16 / sY + 1 + 1 / sY)`
    /// 2. the solve: a change `dq` of the point moves the rest point by at most `||J^-1|| |dq|`; the last
    ///    Newton step's residual `g = c + d` carries the rounding of a 16-term Catmull-Rom sum
    ///    (`sum |w| <= 1.5625`) and of `c`: `33u (2.5625 D) + 2u (1 + D)` per side (`D` the largest
    ///    displacement), which moves the rest point by `||J^-1||` times it
    /// 3. the distance: the outline point is `(u, v em_h - pad)`, so it moves by at most `max(1, em_h)` times
    ///    the rest point, and the distance is 1-Lipschitz in it; its own evaluation adds `16u max(1, em_h)`
    ///    per side
    /// 4. the coverage `1 - smoothstep(-a, a, d)` has slope at most `0.75 / a`
    /// 5. the bytes: both sides round `255 c` to the nearest integer, and `|round(x) - round(y)| <=
    ///    floor(|x - y|) + 1`
    ///
    /// `||J^-1||` is taken at `regularity()`'s samples (8 per cell side), which is where the bound is
    /// approximate; the floor check in `main` makes sure the bound stays below what a misaddressed block
    /// moves
    fn derive(i: &BoundInputs) -> Self {
        let u = f64::powi(2.0, -24);
        let x_em = i.total_advance * u * (9.0 / i.sx + 1.0);
        let du0 = (x_em + 2.0 * u * i.advance) / i.advance + 10.0 * u;
        let dv0 = 0.5 * u * (16.0 / i.sy + 1.0 + 1.0 / i.sy);
        let dq = 2.0 * du0.hypot(dv0);
        let eta = 33.0 * u * (2.5625 * i.disp_max) + 2.0 * u * (1.0 + i.disp_max);
        let drest = i.inv_j * dq + 2.0 * i.inv_j * eta;
        let scale = i.em_h.max(1.0);
        let dd = scale * drest + 2.0 * 16.0 * u * scale;
        let dc = 0.75 / i.anti_alias_em * dd;
        #[allow(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "255 dc is a small non-negative number here; a bound of 255 or more refuses nothing"
        )]
        let levels = ((255.0 * dc).floor() as u32 + 1).min(255) as u8;
        Self {
            levels,
            parts: format!(
                "dq {dq:.3e} em, ||J^-1|| {:.3}, drest {drest:.3e} em, dd {dd:.3e} em, dc {dc:.3e}",
                i.inv_j
            ),
        }
    }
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
    // `probe`: also embed, per drawn pixel, the CPU's [u0, rest u, rest v, distance] of the triangle that
    // wins it, and read the GPU's values back from a float render target (diagnosis of a difference)
    let probe = args.get(4).is_some_and(|a| a == "probe");
    // `floor`: every glyph moved alike, so no misaddressed block can be told apart; the run must refuse
    let floor = args.get(4).is_some_and(|a| a == "floor");
    // `floor-tail`: only the glyphs from `P - 2` on moved alike (the ones a `uLatticePerRow` off by one
    // misreads); every other glyph differs from its neighbours, so a floor over the whole page would pass it
    let floor_tail = args.get(4).is_some_and(|a| a == "floor-tail");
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
    // the textures go out into their parts and back unchanged (the check accepts what the pack writes)
    let back = alice_font::outline::OutlineTextures::from_parts(tex.clone().into_parts())
        .expect("the pack's textures pass the check");
    assert_eq!(back, tex, "the textures round-trip through their parts");
    println!(
        "round-trip: {} glyphs, textures equal after into_parts / from_parts",
        tex.glyph_count()
    );
    let lattices: Vec<GlyphLattice> = (0..glyphs)
        .map(|g| {
            let l = GlyphLattice::new(
                n,
                K,
                &nodes(
                    n,
                    if floor {
                        0
                    } else if floor_tail {
                        g.min(per_row - 2)
                    } else {
                        g
                    },
                ),
            )
            .expect("the lattice is in range");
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
    // ink of all that draw a pixel. `owner(g)` names the lattice whose displacements glyph g's cells read
    // (g itself; another glyph to model a shader that reads the wrong block of the displacement texture)
    let render = |owner: &dyn Fn(usize) -> usize, probe: bool| {
        let mut cover: Vec<Option<f32>> = vec![None; w * h];
        let mut probes: Vec<[f32; 4]> = vec![[f32::NAN; 4]; if probe { w * h } else { 0 }];
        for (g, (at, own)) in payload.layout().iter().zip(&lattices).enumerate() {
            let l = &lattices[owner(g)];
            let advance = at.advance;
            let px = [
                total_advance / (wf.max(1.0) * sx * advance.max(1e-30)),
                1.0 / (hf.max(1.0) * sy),
            ];
            for tri in own.triangles() {
                let gr = [0, 1, 2].map(|i| {
                    [
                        tri.deformed[i][0] + tri.outward[i][0] * px[0],
                        tri.deformed[i][1] + tri.outward[i][1] * px[1],
                    ]
                });
                // the triangle's box in pixels (x from the glyph box's u, y from v; rows from the bottom)
                let to_col =
                    |u: f32| ((at.x_offset + u * advance) / total_advance * 2.0 - 1.0) * sx;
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
                        if advance <= 0.0 || !(0.0..1.0).contains(&ru) || !(0.0..1.0).contains(&rv)
                        {
                            continue;
                        }
                        let d =
                            texture_reference::signed_distance(&tex, g, [ru, rv * em_h - Y_PAD_EM]);
                        let c = 1.0 - smoothstep(-ANTI_ALIAS_EM, ANTI_ALIAS_EM, d);
                        let slot = &mut cover[row * w + col];
                        if probe && slot.is_none_or(|m| c > m) {
                            probes[row * w + col] = [q[0], ru, rv, d];
                        }
                        *slot = Some(slot.map_or(c, |m: f32| m.max(c)));
                    }
                }
            }
        }
        (cover, probes)
    };
    let bytes = |cover: &[Option<f32>]| -> Vec<u8> {
        cover
            .iter()
            .map(|c| (c.unwrap_or(0.0) * 255.0).round() as u8)
            .collect()
    };
    let (cover, probes) = render(&|g| g, probe);
    let expected = bytes(&cover);

    // the bound on |GPU byte - CPU byte| this scene allows, from its own parameters (see the module doc)
    let reg: Vec<_> = lattices.iter().map(GlyphLattice::regularity).collect();
    let inv_j = reg
        .iter()
        .map(|r| 1.0 / f64::from(r.min_stretch))
        .fold(0.0f64, f64::max);
    let disp_max = lattices
        .iter()
        .flat_map(|l| l.padded_displacements().iter().flatten())
        .map(|x| f64::from(x.abs()))
        .fold(0.0f64, f64::max);
    let bound = ByteBound::derive(&BoundInputs {
        total_advance: f64::from(total_advance),
        advance: 1.0,
        sx: f64::from(sx),
        sy: f64::from(sy),
        em_h: f64::from(em_h),
        anti_alias_em: f64::from(ANTI_ALIAS_EM),
        inv_j,
        disp_max,
    });
    // floor: every glyph a misaddressing moves must move some pixel of its own by more than the bound, or the
    // scene could not tell that glyph's wrong block from rounding. Measured per glyph (the pixels whose centre
    // falls in its advance box), and the floor is the smallest over the glyphs the mapping moves: a real
    // `uLatticePerRow` off by one misreads only the glyphs from `P - 1` on, which a maximum over the page
    // would hide behind the other glyphs. Mappings: the next block, the previous block, a row dropped, and the
    // addresses `uLatticePerRow = P - 1` / `P + 1` read (a block outside the written ones is left out)
    let glyph_of_col: Vec<Option<usize>> = (0..w)
        .map(|col| {
            let nx = (col as f32 + 0.5) / wf * 2.0 - 1.0;
            let x_em = (nx / sx + 1.0) * 0.5 * total_advance;
            payload
                .layout()
                .iter()
                .position(|at| (at.x_offset..at.x_offset + at.advance).contains(&x_em))
        })
        .collect();
    let floor_of = |owner: &dyn Fn(usize) -> Option<usize>| {
        let moved: Vec<usize> = (0..glyphs)
            .filter_map(|g| owner(g).map(|o| (g, o)))
            .filter(|(g, o)| g != o)
            .map(|(g, _)| g)
            .collect();
        let other = bytes(&render(&|g| owner(g).unwrap_or(g), false).0);
        let mut per_glyph = vec![0u8; glyphs];
        for (i, (a, b)) in expected.iter().zip(&other).enumerate() {
            if let Some(g) = glyph_of_col[i % w] {
                per_glyph[g] = per_glyph[g].max(a.abs_diff(*b));
            }
        }
        let floor = moved.iter().map(|&g| per_glyph[g]).min();
        (floor, moved.len())
    };
    let real = |p: usize| {
        move |g: usize| {
            let (col, row) = (g % p, g / p);
            (col < per_row)
                .then_some(row * per_row + col)
                .filter(|&b| b < glyphs)
        }
    };
    // which glyph's block each glyph reads (`None`: a block outside the written ones)
    type Owner<'a> = &'a dyn Fn(usize) -> Option<usize>;
    let mappings: [(&str, Owner); 5] = [
        ("next block", &|g| {
            Some(if g + 1 < glyphs { g + 1 } else { g - 1 })
        }),
        ("previous block", &|g| Some(if g > 0 { g - 1 } else { 1 })),
        ("row dropped", &|g| Some(g % per_row)),
        ("per row - 1", &real(per_row - 1)),
        ("per row + 1", &real(per_row + 1)),
    ];
    let mut weak = Vec::new();
    for (name, owner) in mappings {
        let (floor, moved) = floor_of(owner);
        let floor = floor.unwrap_or(0);
        println!(
            "floor {name}: {moved} glyphs moved, the least moved glyph changes {floor} levels"
        );
        if floor <= bound.levels {
            weak.push(format!("{name} ({floor})"));
        }
    }
    println!("bound {} levels ({})", bound.levels, bound.parts);
    if !weak.is_empty() {
        eprintln!(
            "scene too weak for its bound of {} levels: a glyph misaddressed by {} moves no pixel past it",
            bound.levels,
            weak.join(", ")
        );
        std::process::exit(2);
    }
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
        .replace("{{BOUND}}", &bound.levels.to_string())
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
        )
        .replace(
            "{{PROBE_JSON}}",
            &if probe {
                // NaN (not drawn) as null
                serde_json::to_string(
                    &probes
                        .iter()
                        .flatten()
                        .map(|v| v.is_finite().then_some(*v))
                        .collect::<Vec<_>>(),
                )
                .expect("json")
            } else {
                "null".into()
            },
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
