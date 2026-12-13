//! ALICE-Font — instanced multi-outline shader PoC (0.10.0: the outline in three data textures)
//!
//! ```sh
//! cargo run --example analytical_outline_multi_poc --features serde -- "三十囗田" out.html
//! cargo run --example analytical_outline_multi_poc --features serde -- "三十◎三十" ring.html
//! ```
//!
//! Synthetic outline provider で multi-glyph outline text rendering ◎ は 800 点 (旧 per-glyph 上限 384 を超える)
//! 1 text = 1 drawArraysInstanced、輪郭は texture 3 枚 (texelFetch のみ)
//! 実 BIZ UDPGothic outline は outline provider (L1) 経由で inject する design。
//!
//! SPDX-License-Identifier: LicenseRef-Proprietary; Sample outlines: synthetic, not from any copyrighted font.
//! Author: Moroya Sakamoto

use alice_font::outline::{pack_outline_string, OutlineGlyph, OUTLINE_TEXTURE_WIDTH};
use std::io::Write;

const TEMPLATE_HTML: &str = include_str!("template.html");
const VERT_SHADER: &str = include_str!("../../shaders/analytical_multi_outline.vert.glsl");
const FRAG_SHADER: &str = include_str!("../../shaders/analytical_multi_outline.frag.glsl");

fn synthetic_outline(ch: char) -> Option<OutlineGlyph> {
    match ch {
        '三' => Some(OutlineGlyph {
            codepoint: '三',
            contours: vec![
                vec![[0.15, 0.75], [0.85, 0.75], [0.85, 0.85], [0.15, 0.85]],
                vec![[0.20, 0.45], [0.80, 0.45], [0.80, 0.55], [0.20, 0.55]],
                vec![[0.10, 0.15], [0.90, 0.15], [0.90, 0.25], [0.10, 0.25]],
            ],
            advance: 1.0,
        }),
        '十' => Some(OutlineGlyph {
            codepoint: '十',
            contours: vec![
                vec![[0.10, 0.45], [0.90, 0.45], [0.90, 0.55], [0.10, 0.55]],
                vec![[0.45, 0.10], [0.55, 0.10], [0.55, 0.90], [0.45, 0.90]],
            ],
            advance: 1.0,
        }),
        '囗' => Some(OutlineGlyph {
            codepoint: '囗',
            contours: vec![
                vec![[0.10, 0.10], [0.90, 0.10], [0.90, 0.90], [0.10, 0.90]],
                vec![[0.20, 0.80], [0.80, 0.80], [0.80, 0.20], [0.20, 0.20]],
            ],
            advance: 1.0,
        }),
        '田' => Some(OutlineGlyph {
            codepoint: '田',
            contours: vec![
                vec![[0.10, 0.10], [0.90, 0.10], [0.90, 0.90], [0.10, 0.90]],
                vec![[0.15, 0.85], [0.48, 0.85], [0.48, 0.52], [0.15, 0.52]],
                vec![[0.52, 0.85], [0.85, 0.85], [0.85, 0.52], [0.52, 0.52]],
                vec![[0.15, 0.48], [0.48, 0.48], [0.48, 0.15], [0.15, 0.15]],
                vec![[0.52, 0.48], [0.85, 0.48], [0.85, 0.15], [0.52, 0.15]],
            ],
            advance: 1.0,
        }),
        '◎' => Some(OutlineGlyph {
            codepoint: '◎',
            contours: vec![ring(0.40, false), ring(0.30, true)],
            advance: 1.0,
        }),
        _ => None,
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

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 3 {
        eprintln!(
            "usage: cargo run --example analytical_outline_multi_poc --features serde -- <text> <output.html>"
        );
        eprintln!("supported chars: 三 十 囗 田 ◎");
        std::process::exit(1);
    }

    let text = &args[1];
    let out_path = &args[2];

    let payload = pack_outline_string(text, synthetic_outline).unwrap_or_else(|e| {
        eprintln!("error: {e} in text {text:?} (supported: 三 十 囗 田 ◎)");
        std::process::exit(2);
    });

    let glyph_count = payload.glyph_count();
    let total_advance = payload.total_advance();
    let tex = payload.to_textures();
    let texture_bytes = tex.byte_len();
    let points_json = serde_json::to_string(tex.points()).expect("serde_json");
    let contours_json = serde_json::to_string(tex.contours()).expect("serde_json");
    let glyphs_json = serde_json::to_string(tex.glyphs()).expect("serde_json");

    // v0.6.4: canvas は em box (幅 total_advance × 高さ 1 + 2 × Y_PAD_EM) の
    // aspect に合わせて sizing。descender / ascender 分の padding を確保。
    const PX_PER_EM: f32 = 200.0;
    const Y_PAD_EM: f32 = 0.15;
    let em_h = 1.0 + 2.0 * Y_PAD_EM;
    let canvas_w = (total_advance * PX_PER_EM).clamp(512.0, 2048.0) as u32;
    let canvas_h = (em_h * PX_PER_EM).ceil() as u32;

    let html = TEMPLATE_HTML
        .replace("{{TEXT}}", text)
        .replace("{{GLYPH_COUNT}}", &glyph_count.to_string())
        .replace("{{TEXTURE_BYTES}}", &texture_bytes.to_string())
        .replace("{{OUTLINE_WIDTH}}", &OUTLINE_TEXTURE_WIDTH.to_string())
        .replace("{{POINTS_ROWS}}", &tex.points_rows().to_string())
        .replace("{{CONTOURS_ROWS}}", &tex.contours_rows().to_string())
        .replace("{{GLYPHS_ROWS}}", &tex.glyphs_rows().to_string())
        .replace("{{TOTAL_ADVANCE}}", &format!("{total_advance:.2}"))
        .replace("{{TOTAL_ADVANCE_F32}}", &format!("{total_advance:?}"))
        .replace("{{CANVAS_W}}", &canvas_w.to_string())
        .replace("{{CANVAS_H}}", &canvas_h.to_string())
        .replace("{{Y_PAD_EM}}", &format!("{Y_PAD_EM}"))
        .replace("{{VERT_SHADER}}", VERT_SHADER)
        .replace("{{FRAG_SHADER}}", FRAG_SHADER)
        .replace("{{POINTS_JSON}}", &points_json)
        .replace("{{CONTOURS_JSON}}", &contours_json)
        .replace("{{GLYPHS_JSON}}", &glyphs_json);

    let mut f = std::fs::File::create(out_path)
        .unwrap_or_else(|e| panic!("failed to create {out_path}: {e}"));
    f.write_all(html.as_bytes())
        .unwrap_or_else(|e| panic!("failed to write {out_path}: {e}"));

    println!("✓ generated {out_path}");
    println!("  text: {text} ({} chars)", text.chars().count());
    println!("  glyphs packed: {glyph_count}");
    println!(
        "  points: {}, contours: {}",
        payload.total_points(),
        payload.contour_count()
    );
    println!("  total advance: {total_advance:.2} em");
    println!("  canvas: {canvas_w}×{canvas_h} px");
    println!("  draw calls: 1 (drawArraysInstanced, {glyph_count} instances)");
    println!(
        "  outline textures: {texture_bytes} byte (width {OUTLINE_TEXTURE_WIDTH}, rows {}/{}/{})",
        tex.points_rows(),
        tex.contours_rows(),
        tex.glyphs_rows()
    );
    println!("  html size: {} byte", html.len());
    println!();
    println!("Open {out_path} in a WebGL2-capable browser。");
}
