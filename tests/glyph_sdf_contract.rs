//! The sign and unit of `GlyphSdf::data` and the map a coverage-style renderer uses
//!
//! A renderer that read the raw distance as coverage (contour at 0.5, larger inside) drew the far
//! outside of a glyph and nothing of its strokes: the field is negative inside and its interior is
//! under 0.1 em deep, so no texel of most glyphs ever exceeds 0.5

use alice_font::{
    coverage_edge_value, glyph_dispatcher, GlyphGenerator, GlyphSdf, MetaFontParams, SdfSign,
    SdfUnit, GLYPH_SDF_SIGN, GLYPH_SDF_SPREAD_EM, GLYPH_SDF_UNIT,
};

const N: usize = alice_font::glyph::GLYPH_SDF_SIZE;

fn presets() -> [(&'static str, MetaFontParams); 7] {
    [
        ("sans_regular", MetaFontParams::sans_regular()),
        ("sans_hairline", MetaFontParams::sans_hairline()),
        ("sans_bold", MetaFontParams::sans_bold()),
        ("serif_regular", MetaFontParams::serif_regular()),
        ("serif_italic", MetaFontParams::serif_italic()),
        ("mono_regular", MetaFontParams::mono_regular()),
        ("display_heavy", MetaFontParams::display_heavy()),
    ]
}

// latin, kana and kanji: the three generator paths of the dispatcher
// 愛 and 語 have no glyph from the procedural skeletons (a missing part, tests/kanji_parts.rs)
const CHARS: &str = "IOHWmo森してる日本目アイ";

#[test]
fn the_contract_is_negative_inside_in_em() {
    assert_eq!(GLYPH_SDF_SIGN, SdfSign::NegativeInside);
    assert_eq!(GLYPH_SDF_UNIT, SdfUnit::Em);
}

#[test]
fn a_stroke_centre_is_negative_and_the_empty_field_positive() {
    let sdf = GlyphGenerator::new(&MetaFontParams::sans_bold())
        .generate(b'I')
        .unwrap();
    // the I is one vertical stroke through the middle of its tile: the most negative texel of the
    // middle row is inside, and the tile corners are outside
    let row = N / 2;
    let centre = (0..N)
        .map(|x| sdf.data[row * N + x])
        .fold(f32::INFINITY, f32::min);
    assert!(
        centre < 0.0,
        "middle row of I has no negative texel (min {centre})"
    );
    for i in [0, N - 1, (N - 1) * N, N * N - 1] {
        assert!(
            sdf.data[i] > 0.0,
            "corner texel {i} of I is {}",
            sdf.data[i]
        );
    }
    assert!(GlyphSdf::empty().data.iter().all(|&d| d > 0.0));
    assert!(
        glyph_dispatcher::generate(' ', &MetaFontParams::sans_bold())
            .unwrap()
            .data
            .iter()
            .all(|&d| d > 0.0)
    );
}

#[test]
fn the_coverage_map_puts_the_contour_at_half_and_the_spread_at_the_ends() {
    assert_eq!(coverage_edge_value(0.0), 0.5);
    assert!((coverage_edge_value(-GLYPH_SDF_SPREAD_EM) - 1.0).abs() < 1e-6);
    assert!(coverage_edge_value(GLYPH_SDF_SPREAD_EM).abs() < 1e-6);
    // larger inside
    assert!(coverage_edge_value(-0.01) > coverage_edge_value(0.01));
}

#[test]
fn every_preset_interior_maps_inside_without_saturating() {
    let mut compared = 0usize;
    for (name, params) in presets() {
        for ch in CHARS.chars() {
            let g = glyph_dispatcher::generate(ch, &params)
                .unwrap_or_else(|e| panic!("{name} {ch}: {e}"));
            let min = g.data.iter().copied().fold(f32::INFINITY, f32::min);
            assert!(min < 0.0, "{name} {ch}: no texel inside (min {min})");
            // deepest interior stays within the band, so coverage stays below 1
            assert!(
                min > -GLYPH_SDF_SPREAD_EM,
                "{name} {ch}: interior {min} em deeper than the spread"
            );
            let inside = g
                .data
                .iter()
                .filter(|&&d| coverage_edge_value(d) > 0.5)
                .count();
            let below = g.data.iter().filter(|&&d| d < 0.0).count();
            assert_eq!(
                inside, below,
                "{name} {ch}: coverage > 0.5 must be exactly the negative texels"
            );
            compared += 1;
        }
    }
    assert!(compared >= 7 * 10, "compared {compared} glyphs");
}
