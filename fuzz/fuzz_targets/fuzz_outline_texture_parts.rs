//! Fuzz target: `OutlineTextures::from_parts` on arbitrary parts
//!
//! The parts start from the textures of an arbitrary small text (or from zeros) and get arbitrary edits:
//! rows, lengths, counts, the advance and single values. Whatever passes the check must be readable by
//! `texture_reference::signed_distance` for every glyph without reading past the data (a panic) and without
//! a NaN distance, and must go out into its parts and back unchanged.

#![no_main]

use alice_font::outline::{
    texture_reference, MultiOutlineGlyphPayload, OutlineGlyph, OutlineGlyphLayout,
    OutlineTextureParts, OutlineTextures, OUTLINE_TEXTURE_WIDTH,
};
use arbitrary::Arbitrary;
use libfuzzer_sys::fuzz_target;

#[derive(Arbitrary, Debug)]
enum Edit {
    PointsRows(u8),
    ContoursRows(u8),
    GlyphsRows(u8),
    GlyphCount(u16),
    TotalAdvance(f32),
    Point(u16, f32),
    Contour(u16, i32),
    Glyph(u16, f32),
    /// -0.0 in a glyph value (equal to 0.0, never written by the pack)
    NegativeZeroGlyph(u16),
    TruncatePoints(u16),
}

#[derive(Arbitrary, Debug)]
struct FuzzInput {
    /// glyphs of contours of points in 1/64 em
    glyphs: Vec<Vec<Vec<(i8, i8)>>>,
    edits: Vec<Edit>,
}

fn base(glyphs: &[Vec<Vec<(i8, i8)>>]) -> Option<OutlineTextureParts> {
    let mut out = Vec::new();
    let mut layout = Vec::new();
    for (g, contours) in glyphs.iter().take(8).enumerate() {
        let contours: Vec<Vec<[f32; 2]>> = contours
            .iter()
            .take(8)
            .map(|c| {
                c.iter()
                    .take(32)
                    .map(|&(x, y)| [f32::from(x) / 64.0, f32::from(y) / 64.0])
                    .collect()
            })
            .collect();
        out.push(OutlineGlyph {
            codepoint: 'a',
            contours,
            advance: 1.0,
        });
        #[allow(clippy::cast_precision_loss)]
        layout.push(OutlineGlyphLayout {
            x_offset: g as f32,
            advance: 1.0,
        });
    }
    #[allow(clippy::cast_precision_loss)]
    let total = out.len() as f32;
    let payload = MultiOutlineGlyphPayload::new(out, layout, total).ok()?;
    Some(payload.to_textures().into_parts())
}

fuzz_target!(|input: FuzzInput| {
    let mut p = base(&input.glyphs).unwrap_or(OutlineTextureParts {
        points: vec![0.0; OUTLINE_TEXTURE_WIDTH * 4],
        contours: vec![0; OUTLINE_TEXTURE_WIDTH * 2],
        glyphs: vec![0.0; OUTLINE_TEXTURE_WIDTH * 4],
        points_rows: 1,
        contours_rows: 1,
        glyphs_rows: 1,
        total_advance: 1.0,
        glyph_count: 1,
    });
    for e in input.edits.iter().take(16) {
        match *e {
            Edit::PointsRows(r) => p.points_rows = usize::from(r % 4),
            Edit::ContoursRows(r) => p.contours_rows = usize::from(r % 4),
            Edit::GlyphsRows(r) => p.glyphs_rows = usize::from(r % 4),
            Edit::GlyphCount(n) => p.glyph_count = usize::from(n),
            Edit::TotalAdvance(v) => p.total_advance = v,
            Edit::Point(i, v) => {
                if let Some(x) = p.points.get_mut(usize::from(i)) {
                    *x = v;
                }
            }
            Edit::Contour(i, v) => {
                if let Some(x) = p.contours.get_mut(usize::from(i)) {
                    *x = v;
                }
            }
            Edit::Glyph(i, v) => {
                if let Some(x) = p.glyphs.get_mut(usize::from(i)) {
                    *x = v;
                }
            }
            Edit::NegativeZeroGlyph(i) => {
                if let Some(x) = p.glyphs.get_mut(usize::from(i)) {
                    *x = -0.0;
                }
            }
            Edit::TruncatePoints(n) => p.points.truncate(usize::from(n)),
        }
    }
    // the pack writes no -0.0 in a glyph's contour fields: parts holding one are refused
    let negative_zero = (0..p.glyph_count.min(p.glyphs.len() / 4)).any(|g| {
        p.glyphs[g * 4 + 2..g * 4 + 4]
            .iter()
            .any(|v| v.to_bits() == (-0.0f32).to_bits())
    });
    let Ok(tex) = OutlineTextures::from_parts(p) else {
        return;
    };
    assert!(
        !negative_zero,
        "parts with -0.0 in a glyph's contour field were accepted"
    );
    for g in 0..tex.glyph_count() {
        for at in [[0.5f32, 0.5], [0.0, -0.2], [1.2, 0.9]] {
            let d = texture_reference::signed_distance(&tex, g, at);
            assert!(!d.is_nan(), "glyph {g} at {at:?}: NaN distance");
        }
    }
    let back =
        OutlineTextures::from_parts(tex.clone().into_parts()).expect("accepted parts round-trip");
    assert_eq!(back, tex);
});
