//! The sign and unit of `GlyphSdf::data` and the map a coverage-style renderer uses
//!
//! A renderer that read the raw distance as coverage (contour at 0.5, larger inside) drew the far
//! outside of a glyph and nothing of its strokes: the field is negative inside and its interior is
//! under 0.1 em deep, so no texel of most glyphs ever exceeds 0.5

use alice_font::{
    coverage_edge_value, glyph_dispatcher, GlyphGenerator, GlyphSdf, MetaFontParams, SdfRowOrder,
    SdfSign, SdfUnit, GLYPH_SDF_ROW0, GLYPH_SDF_SIGN, GLYPH_SDF_SPREAD_EM, GLYPH_SDF_UNIT,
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

/// inside texels in the bottom quarter of the rows and in the top quarter, row 0 taken as the bottom
fn bottom_and_top_ink(g: &GlyphSdf) -> (usize, usize) {
    let n = alice_font::glyph::GLYPH_SDF_SIZE;
    let q = n / 4;
    let count = |rows: core::ops::Range<usize>| {
        rows.flat_map(|r| g.data[r * n..(r + 1) * n].iter())
            .filter(|&&d| d < 0.0)
            .count()
    };
    (count(0..q), count(n - q..n))
}

/// Rows run bottom-up (row 0 = bbox_min.y): checked on glyphs whose top differs from their bottom
/// on purpose, so a renderer or producer that flips the rows fails here
#[test]
fn rows_run_from_the_bottom_of_the_glyph_up() {
    assert_eq!(GLYPH_SDF_ROW0, SdfRowOrder::BottomUp);
    let mut compared = 0usize;
    for (name, params) in presets() {
        // 上: the long horizontal stroke at the bottom; 了: the horizontal stroke at the top
        // (下 has no skeleton yet)
        let up =
            glyph_dispatcher::generate('上', &params).unwrap_or_else(|e| panic!("{name} 上: {e}"));
        let down =
            glyph_dispatcher::generate('了', &params).unwrap_or_else(|e| panic!("{name} 了: {e}"));
        let (ub, ut) = bottom_and_top_ink(&up);
        let (db, dt) = bottom_and_top_ink(&down);
        assert!(
            ub > ut,
            "{name} 上: bottom rows {ub} inside texels, top rows {ut}"
        );
        assert!(
            dt > db,
            "{name} 了: top rows {dt} inside texels, bottom rows {db}"
        );
        compared += 2;
    }
    // the outline rasteriser: ink only in the lower half of the em
    let square = alice_font::outline::OutlineGlyph {
        codepoint: 'x',
        contours: vec![vec![[0.1, 0.0], [0.9, 0.0], [0.9, 0.3], [0.1, 0.3]]],
        advance: 1.0,
    };
    let g = alice_font::outline::rasterize(&square).expect("rasterises");
    let (b, t) = bottom_and_top_ink(&g);
    assert!(b > 0 && t == 0, "outline: bottom rows {b}, top rows {t}");
    compared += 1;
    assert_eq!(
        compared,
        2 * presets().len() + 1,
        "compared {compared} glyphs"
    );
}
