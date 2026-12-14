//! ALICE-Font — pixel parity of the outline-texture shaders against the CPU reading of the same textures
//!
//! ```sh
//! cargo run --example outline_texture_parity --features serde -- parity.html
//! ```
//!
//! Writes a page that draws a text whose outline spans several texture rows (6 grid glyphs of 400 contours and a
//! ring of 800 points: 10,400 points in 3 rows of `uOutlinePoints`, 2,402 contours in 2 rows of
//! `uOutlineContours`, the ring's first contour past 2,048 and its first point past 4,096) with
//! [`MULTI_OUTLINE_VERT_GLSL`] / [`MULTI_OUTLINE_FRAG_GLSL`], reads the pixels back and compares each with the
//! coverage the CPU computes from the same textures ([`texture_reference::signed_distance`]) at the same pixel
//! centre by the shader's expressions. The page logs one line, `parity: pixels P, edge E, off-by-1 A, worse W,
//! PASS|FAIL`, and passes when `W = 0` and `E > 0` (pixels with a coverage strictly between 0 and 1 were compared).
//! `run.mjs` loads the page as written (must PASS) and once per mutant the page carries (`?mutant=y0`, `w-1`,
//! `w+1`, `min-default`, `min-linear`: each must FAIL; `vert-lowp`: reported, red only where lowp is honoured).
//!
//! The tolerance, derived before the run: the page draws white on black without blending, so the red channel is
//! the coverage `c` quantized to 8 bits, `round(255 c)` on both sides. `c = 1 - smoothstep(-a, a, d)` with
//! `a = 0.004` em has slope at most `0.75 / a` = 187.5 per em. The GPU and the CPU compute `d` from the same f32
//! points by the same expressions; what may differ is rounding in the pixel's glyph point and in `length` /
//! `sqrt`. The largest term is the pixel's x in em, `x_em = (nx / sx + 1) * 0.5 * total_advance`: `nx` and the
//! sum carry a few f32 roundings of values at most 2 (GLSL ES allows 2.5 ulp for a divide), about 1.2e-6 in
//! normalised units, which the factor `0.5 * total_advance` (3.5 for the 7 em text) turns into about 4.2e-6 em
//! per side; `v` is smaller (the em box is 1.3 em high) and the distance adds a few ulp of values below 1 em
//! (below 1e-6 em). Both sides together: `|Δd| <= 2 * (4.2e-6 + 1e-6) = 1.04e-5` em, so
//! `|Δc| <= 187.5 * 1.04e-5 = 1.95e-3`, below one 8-bit step (1 / 255 = 3.9e-3). Two values whose real difference is
//! below one step round to levels at most 1 apart, so the allowed difference is 1 level and any pixel 2 or more
//! levels apart is a failure.
//!
//! SPDX-License-Identifier: LicenseRef-Proprietary; Sample outlines: synthetic, not from any copyrighted font.
//! Author: Moroya Sakamoto

use alice_font::outline::{
    pack_outline_string, texture_reference, OutlineGlyph, MULTI_OUTLINE_FRAG_GLSL,
    MULTI_OUTLINE_VERT_GLSL, OUTLINE_TEXTURE_WIDTH,
};
use std::io::Write;

const TEMPLATE_HTML: &str = include_str!("template.html");
const PX_PER_EM: f32 = 150.0;
const Y_PAD_EM: f32 = 0.15;
const ANTI_ALIAS_EM: f32 = 0.004;

/// a 20 x 20 grid of small squares (400 contours of 4 points), shifted by `s` so the six copies differ
#[allow(clippy::cast_precision_loss)]
fn grid(s: f32) -> OutlineGlyph {
    let mut contours = Vec::with_capacity(400);
    for j in 0..20 {
        for i in 0..20 {
            let (x, y) = (0.05 + 0.045 * i as f32 + s, 0.05 + 0.045 * j as f32);
            let e = 0.03;
            contours.push(vec![[x, y], [x + e, y], [x + e, y + e], [x, y + e]]);
        }
    }
    OutlineGlyph {
        codepoint: '▦',
        contours,
        advance: 1.0,
    }
}

/// a circle of 400 points around (0.5, 0.5), clockwise when `hole`
#[allow(clippy::cast_precision_loss)]
fn ring(r: f32, hole: bool) -> Vec<[f32; 2]> {
    (0..400)
        .map(|k| {
            let a = std::f32::consts::TAU * k as f32 / 400.0;
            let a = if hole { -a } else { a };
            [0.5 + r * a.cos(), 0.5 + r * a.sin()]
        })
        .collect()
}

/// the shader's smoothstep in f32
fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss
)]
fn main() {
    let out_path = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "outline_texture_parity.html".into());
    let shift = std::cell::Cell::new(0.0f32);
    let payload = pack_outline_string("▦▦▦▦▦▦◎", |ch| {
        if ch == '◎' {
            Some(OutlineGlyph {
                codepoint: '◎',
                contours: vec![ring(0.40, false), ring(0.30, true)],
                advance: 1.0,
            })
        } else {
            shift.set(shift.get() + 0.001);
            Some(grid(shift.get()))
        }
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
    assert!(
        tex.points_rows() >= 3 && tex.contours_rows() >= 2,
        "the text spans rows"
    );
    let total_advance = payload.total_advance();
    let em_h = 1.0 + 2.0 * Y_PAD_EM;
    let w = (total_advance * PX_PER_EM).round() as usize;
    let h = (em_h * PX_PER_EM).round() as usize;
    let layout = payload.layout();

    // expected red channel, rows from the bottom (as readPixels returns them), by the fragment shader's expressions
    let (wf, hf) = (w as f32, h as f32);
    let canvas_aspect = wf / hf.max(1.0);
    let glyph_aspect = total_advance / em_h;
    let (mut sx, mut sy) = (1.0f32, 1.0f32);
    if glyph_aspect >= canvas_aspect {
        sy = canvas_aspect / glyph_aspect;
    } else {
        sx = glyph_aspect / canvas_aspect;
    }
    let mut expected = vec![0u8; w * h];
    for row in 0..h {
        for col in 0..w {
            let (ax, ay) = (col as f32 + 0.5, row as f32 + 0.5);
            let nx = ax / wf * 2.0 - 1.0;
            let ny = 1.0 - (hf - ay) / hf * 2.0;
            let v = (ny / sy + 1.0) * 0.5;
            let x_em = (nx / sx + 1.0) * 0.5 * total_advance;
            let mut c = 0.0f32;
            for (g, at) in layout.iter().enumerate() {
                let u = (x_em - at.x_offset) / at.advance;
                if at.advance > 0.0 && (0.0..1.0).contains(&u) && (0.0..1.0).contains(&v) {
                    let d = texture_reference::signed_distance(&tex, g, [u, v * em_h - Y_PAD_EM]);
                    c = 1.0 - smoothstep(-ANTI_ALIAS_EM, ANTI_ALIAS_EM, d);
                }
            }
            expected[row * w + col] = (c * 255.0).round() as u8;
        }
    }

    let html = TEMPLATE_HTML
        .replace("{{W}}", &w.to_string())
        .replace("{{H}}", &h.to_string())
        .replace("{{OUTLINE_WIDTH}}", &OUTLINE_TEXTURE_WIDTH.to_string())
        .replace("{{POINTS_ROWS}}", &tex.points_rows().to_string())
        .replace("{{CONTOURS_ROWS}}", &tex.contours_rows().to_string())
        .replace("{{GLYPHS_ROWS}}", &tex.glyphs_rows().to_string())
        .replace("{{GLYPH_COUNT}}", &payload.glyph_count().to_string())
        .replace("{{TOTAL_ADVANCE}}", &format!("{total_advance:?}"))
        .replace("{{Y_PAD_EM}}", &format!("{Y_PAD_EM:?}"))
        .replace("{{ANTI_ALIAS_EM}}", &format!("{ANTI_ALIAS_EM:?}"))
        .replace("{{VERT_SHADER}}", MULTI_OUTLINE_VERT_GLSL)
        .replace("{{FRAG_SHADER}}", MULTI_OUTLINE_FRAG_GLSL)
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
            "{{EXPECTED_JSON}}",
            &serde_json::to_string(&expected).expect("json"),
        );
    std::fs::File::create(&out_path)
        .and_then(|mut f| f.write_all(html.as_bytes()))
        .unwrap_or_else(|e| panic!("failed to write {out_path}: {e}"));
    let edge = expected.iter().filter(|&&e| e > 0 && e < 255).count();
    println!(
        "wrote {out_path}: {w}x{h} px, {} glyphs, {} points in {} rows, {} contours in {} rows, {edge} edge pixels expected, outline data {} bytes, pixel textures 0 bytes",
        payload.glyph_count(),
        payload.total_points(),
        tex.points_rows(),
        payload.contour_count(),
        tex.contours_rows(),
        tex.byte_len()
    );
}
