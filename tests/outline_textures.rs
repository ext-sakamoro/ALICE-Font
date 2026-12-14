//! The multi-outline payload laid out in data textures: a glyph of any number of points and contours is
//! packed whole, and every glyph of a text reads back as the pack-independent rasteriser computes it
//!
//! oracle: [`rasterize`] takes the outline before any packing (f64, nonzero winding, distance to the
//! boundary). [`texture_reference::signed_distance`] reads the packed textures with the shader's index
//! arithmetic. A wrong offset, a dropped point or a dropped contour moves the read distance away from the
//! raster, so the comparison sees the pack and the read together, never the pack against itself.
//!
//! Tolerance, derived before any run: both sides evaluate the distance from the sample point to the
//! nearest segment of the same closed polygons (the synthetic glyphs below are disjoint convex polygons,
//! so the nearest segment of all contours is the nearest piece of the boundary, and the winding is the
//! same). The reference does it in f32 on coordinates of magnitude at most 1.5 em: `b - a`, `p - a`, two
//! dot products, a divide, a clamp, `pa - ba t` and a square root are at most 10 roundings of a value at
//! most 1.5 em, 10 x 2^-24 x 1.5 = 8.9e-7 em; the sample point itself is the raster's f64 point rounded to
//! f32, at most 2^-24 x 1.0 = 6.0e-8 em away; the raster's own f64 result is stored as f32, at most
//! 2^-24 x 1.5 = 8.9e-8 em. Sum 1.04e-6 em; the tolerance is 1e-5 em (about 10 x). Signs are compared
//! only where the raster's distance is above the tolerance.
//!
//! Every comparison prints how many samples it compared and fails on 0.
//!
//! Author: Moroya Sakamoto

use alice_font::glyph::GLYPH_SDF_SIZE;
use alice_font::outline::{
    pack_outline_string, rasterize, texture_reference, MultiOutlineGlyphPayload, OutlineGlyph,
    OutlineGlyphLayout, OutlinePackError, OutlineTextureError, OutlineTextureParts,
    OutlineTextures, TextureKind, OUTLINE_TEXTURE_MAX_CONTOURS, OUTLINE_TEXTURE_MAX_GLYPHS,
    OUTLINE_TEXTURE_MAX_POINTS, OUTLINE_TEXTURE_MAX_ROWS, OUTLINE_TEXTURE_WIDTH, TILE_EM_BOTTOM,
    TILE_EM_LEFT, TILE_EM_RIGHT, TILE_EM_TOP,
};

/// 1e-5 em, see the module doc for the derivation
const TOL: f32 = 1e-5;

/// A glyph of exactly `points` points in `contours` disjoint convex polygons, laid out on a grid inside
/// the raster tile (each polygon a regular polygon in its own cell, the points shared out as evenly as
/// they go); `points >= 3 contours`
#[allow(clippy::cast_precision_loss)]
fn synthetic(ch: char, points: usize, contours: usize) -> OutlineGlyph {
    assert!(
        contours >= 1 && points >= 3 * contours,
        "{points} points in {contours} contours"
    );
    let cols = (contours as f64).sqrt().ceil() as usize;
    let rows = contours.div_ceil(cols);
    let (x0, x1) = (0.05f64, 0.95f64);
    let (y0, y1) = (-0.15f64, 0.85f64);
    let cw = (x1 - x0) / cols as f64;
    let ch_ = (y1 - y0) / rows as f64;
    let r = 0.4 * cw.min(ch_);
    let mut out = Vec::with_capacity(contours);
    for c in 0..contours {
        let n = points / contours + usize::from(c < points % contours);
        let cx = x0 + (c % cols) as f64 * cw + cw / 2.0;
        let cy = y0 + (c / cols) as f64 * ch_ + ch_ / 2.0;
        let poly: Vec<[f32; 2]> = (0..n)
            .map(|k| {
                let a = core::f64::consts::TAU * k as f64 / n as f64;
                [(cx + r * a.cos()) as f32, (cy + r * a.sin()) as f32]
            })
            .collect();
        out.push(poly);
    }
    let g = OutlineGlyph {
        codepoint: ch,
        contours: out,
        advance: 1.0,
    };
    assert_eq!(g.total_points(), points);
    assert_eq!(g.contour_count(), contours);
    g
}

/// Compare glyph `index` of the payload's textures with the raster of `glyph`; returns the samples compared
#[allow(clippy::cast_precision_loss)]
fn compare_with_raster(
    payload: &MultiOutlineGlyphPayload,
    index: usize,
    glyph: &OutlineGlyph,
) -> usize {
    let tex = payload.to_textures();
    let sdf = rasterize(glyph).expect("the synthetic glyph rasterises");
    let n = GLYPH_SDF_SIZE as f64;
    let left = f64::from(TILE_EM_LEFT);
    let bottom = f64::from(TILE_EM_BOTTOM);
    let w = f64::from(TILE_EM_RIGHT) - left;
    let h = f64::from(TILE_EM_TOP) - bottom;
    let mut compared = 0usize;
    let mut worst = 0f32;
    for py in 0..GLYPH_SDF_SIZE {
        let y = bottom + (py as f64 + 0.5) / n * h;
        for px in 0..GLYPH_SDF_SIZE {
            let x = left + (px as f64 + 0.5) / n * w;
            let want = sdf.data[py * GLYPH_SDF_SIZE + px];
            let got = texture_reference::signed_distance(&tex, index, [x as f32, y as f32]);
            let diff = (got.abs() - want.abs()).abs();
            worst = worst.max(diff);
            assert!(
                diff <= TOL,
                "glyph {index} {:?} at ({x}, {y}): read {got}, raster {want}",
                glyph.codepoint
            );
            if want.abs() > TOL {
                assert_eq!(
                    got < 0.0,
                    want < 0.0,
                    "glyph {index} {:?} at ({x}, {y}): read {got}, raster {want} (inside differs)",
                    glyph.codepoint
                );
            }
            compared += 1;
        }
    }
    println!(
        "glyph {index} {:?}: {compared} samples compared with the raster, worst |d| difference {worst:e} em",
        glyph.codepoint
    );
    assert!(compared > 0, "nothing compared");
    compared
}

fn text_of(glyphs: &[OutlineGlyph]) -> MultiOutlineGlyphPayload {
    let mut layout = Vec::new();
    let mut x = 0.0f32;
    for g in glyphs {
        layout.push(OutlineGlyphLayout {
            x_offset: x,
            advance: g.advance,
        });
        x += g.advance;
    }
    MultiOutlineGlyphPayload::new(glyphs.to_vec(), layout, x).expect("packs")
}

/// 鰯 has 410 points in BIZ UDPGothic (the old block held 384); ☃ has 1510 points in 26 contours and 䯂 25
/// contours (the old block held 24). Each sits after another glyph, so a read that ignores the glyph's
/// offset reads the wrong glyph (a one-glyph text would read glyph 0 whatever the offset arithmetic)
#[test]
fn glyphs_past_the_old_per_glyph_block_pack_whole_and_read_as_the_raster() {
    let small = synthetic('a', 40, 2);
    let iwashi = synthetic('鰯', 410, 9);
    let snowman = synthetic('☃', 1510, 26);
    let kanji = synthetic('䯂', 564, 25);
    let glyphs = [
        small.clone(),
        iwashi.clone(),
        snowman.clone(),
        kanji.clone(),
    ];
    let payload = text_of(&glyphs);
    let mut total = 0;
    for (i, g) in glyphs.iter().enumerate() {
        total += compare_with_raster(&payload, i, g);
    }
    println!("{total} samples compared over {} glyphs", glyphs.len());
    assert_eq!(total, glyphs.len() * GLYPH_SDF_SIZE * GLYPH_SDF_SIZE);
}

/// A text past one texture row of points (4096 points a row: ☃ x 3 + 鰯 = 4940) and one past a row of
/// contours (2048 a row: 90 glyphs of 25 contours = 2250): the second row is read at its own y, so a read
/// that drops y, or wraps at a width off by one, reads another glyph's points
#[test]
fn a_text_past_one_texture_row_reads_every_glyph() {
    let snowman = synthetic('☃', 1510, 26);
    let iwashi = synthetic('鰯', 410, 9);
    let glyphs = [snowman.clone(), snowman.clone(), snowman.clone(), iwashi];
    let payload = text_of(&glyphs);
    let tex = payload.to_textures();
    let points: usize = 3 * 1510 + 410;
    assert_eq!(
        tex.points_rows(),
        points.div_ceil(2 * OUTLINE_TEXTURE_WIDTH)
    );
    assert_eq!(tex.points_rows(), 2, "the text must reach the second row");
    let mut total = 0;
    for (i, g) in glyphs.iter().enumerate() {
        total += compare_with_raster(&payload, i, g);
    }
    println!(
        "points across {} rows: {total} samples compared",
        tex.points_rows()
    );

    let many: Vec<OutlineGlyph> = (0..90).map(|_| synthetic('䯂', 100, 25)).collect();
    let payload = text_of(&many);
    let tex = payload.to_textures();
    assert_eq!(
        tex.contours_rows(),
        2,
        "the text must reach the second row of contours"
    );
    let mut total = 0;
    // the glyphs that straddle and follow the row break (contour 2048 is in glyph 81)
    for i in [0, 80, 81, 82, 89] {
        total += compare_with_raster(&payload, i, &many[i]);
    }
    println!(
        "contours across {} rows: {total} samples compared",
        tex.contours_rows()
    );
}

/// Only the rows a text needs are made: ceil(points / 4096), ceil(contours / 2048), ceil(glyphs / 2048)
#[test]
fn the_textures_hold_only_the_rows_the_text_needs() {
    for (points, contours) in [
        (3usize, 1usize),
        (4096, 4),
        (4097, 4),
        (8192, 30),
        (8193, 30),
    ] {
        let payload = text_of(&[synthetic('x', points, contours)]);
        let tex = payload.to_textures();
        assert_eq!(
            tex.points_rows(),
            points.div_ceil(2 * OUTLINE_TEXTURE_WIDTH),
            "{points} points"
        );
        assert_eq!(
            tex.contours_rows(),
            contours.div_ceil(OUTLINE_TEXTURE_WIDTH)
        );
        assert_eq!(tex.glyphs_rows(), 1);
        assert_eq!(
            tex.points().len(),
            tex.points_rows() * OUTLINE_TEXTURE_WIDTH * 4
        );
        assert_eq!(
            tex.contours().len(),
            tex.contours_rows() * OUTLINE_TEXTURE_WIDTH * 2
        );
        assert_eq!(
            tex.glyphs().len(),
            tex.glyphs_rows() * OUTLINE_TEXTURE_WIDTH * 4
        );
        assert_eq!(
            tex.byte_len(),
            4 * (tex.points().len() + tex.contours().len() + tex.glyphs().len())
        );
    }
}

/// The three limits of one texture (2048 x 2048 texels): a text one past each is refused by name, nothing
/// is cut; a text exactly at the points limit packs
#[test]
fn one_past_each_texture_limit_is_refused_by_name() {
    assert_eq!(OUTLINE_TEXTURE_MAX_POINTS, 2048 * 2048 * 2);
    assert_eq!(OUTLINE_TEXTURE_MAX_CONTOURS, 2048 * 2048);
    assert_eq!(OUTLINE_TEXTURE_MAX_GLYPHS, 2048 * 2048);

    let at = OutlineGlyph {
        codepoint: 'p',
        contours: vec![vec![[0.5, 0.5]; OUTLINE_TEXTURE_MAX_POINTS]],
        advance: 1.0,
    };
    assert!(MultiOutlineGlyphPayload::new(
        vec![at],
        vec![OutlineGlyphLayout {
            x_offset: 0.0,
            advance: 1.0
        }],
        1.0
    )
    .is_ok());

    let points = OutlineGlyph {
        codepoint: 'p',
        contours: vec![vec![[0.5, 0.5]; OUTLINE_TEXTURE_MAX_POINTS + 1]],
        advance: 1.0,
    };
    assert_eq!(
        MultiOutlineGlyphPayload::new(
            vec![points],
            vec![OutlineGlyphLayout {
                x_offset: 0.0,
                advance: 1.0
            }],
            1.0
        ),
        Err(OutlinePackError::TextureFull {
            which: TextureKind::Points,
            needed: OUTLINE_TEXTURE_MAX_POINTS + 1,
            max: OUTLINE_TEXTURE_MAX_POINTS,
        })
    );

    // one point a contour: the points stay within their limit, the contours do not
    let contours = OutlineGlyph {
        codepoint: 'c',
        contours: vec![vec![[0.5, 0.5]]; OUTLINE_TEXTURE_MAX_CONTOURS + 1],
        advance: 1.0,
    };
    assert_eq!(
        MultiOutlineGlyphPayload::new(
            vec![contours],
            vec![OutlineGlyphLayout {
                x_offset: 0.0,
                advance: 1.0
            }],
            1.0
        ),
        Err(OutlinePackError::TextureFull {
            which: TextureKind::Contours,
            needed: OUTLINE_TEXTURE_MAX_CONTOURS + 1,
            max: OUTLINE_TEXTURE_MAX_CONTOURS,
        })
    );

    // spaces (no contour): only the glyph count grows
    let n = OUTLINE_TEXTURE_MAX_GLYPHS + 1;
    let space = OutlineGlyph {
        codepoint: ' ',
        contours: Vec::new(),
        advance: 0.25,
    };
    assert_eq!(
        MultiOutlineGlyphPayload::new(
            vec![space; n],
            vec![
                OutlineGlyphLayout {
                    x_offset: 0.0,
                    advance: 0.25
                };
                n
            ],
            1.0
        ),
        Err(OutlinePackError::TextureFull {
            which: TextureKind::Glyphs,
            needed: n,
            max: OUTLINE_TEXTURE_MAX_GLYPHS,
        })
    );
}

/// A text the provider gives no outline for is still `NoGlyph`; a char without an outline is left out
#[test]
fn no_glyph_is_still_named() {
    assert_eq!(
        pack_outline_string("abc", |_| None).map(|p| p.glyph_count()),
        Err(OutlinePackError::NoGlyph)
    );
}

/// The textures of `payload` moved out into their parts and back in: the check accepts what the pack writes
/// and gives the same textures (nothing copied, nothing changed)
fn round_trips(payload: &MultiOutlineGlyphPayload) {
    let tex = payload.to_textures();
    let parts = tex.clone().into_parts();
    let back = OutlineTextures::from_parts(parts).expect("the pack's textures pass the check");
    assert_eq!(back, tex);
}

/// Every text of this suite (and the golden text of `semantics_golden`) goes out into its parts and back
/// unchanged: the check and the pack agree on every layout the parity tests draw
#[test]
fn every_parity_text_round_trips_through_its_parts() {
    let mut sets: Vec<Vec<OutlineGlyph>> = vec![
        vec![
            synthetic('a', 40, 2),
            synthetic('鰯', 410, 9),
            synthetic('☃', 1510, 26),
            synthetic('䯂', 564, 25),
        ],
        vec![
            synthetic('☃', 1510, 26),
            synthetic('☃', 1510, 26),
            synthetic('☃', 1510, 26),
            synthetic('鰯', 410, 9),
        ],
        (0..90).map(|_| synthetic('䯂', 100, 25)).collect(),
    ];
    for (points, contours) in [
        (3usize, 1usize),
        (4096, 4),
        (4097, 4),
        (8192, 30),
        (8193, 30),
    ] {
        sets.push(vec![synthetic('x', points, contours)]);
    }
    let mut compared = 0;
    for set in &sets {
        round_trips(&text_of(set));
        compared += 1;
    }
    println!("{compared} texts round-tripped through their parts");
    assert_eq!(compared, 8, "a text set was dropped");
}

/// `into_parts` and `from_parts` move the three arrays, they do not copy them
#[test]
fn parts_move_without_a_copy() {
    let tex = text_of(&[synthetic('a', 40, 2)]).to_textures();
    let at = (
        tex.points().as_ptr(),
        tex.contours().as_ptr(),
        tex.glyphs().as_ptr(),
    );
    let parts = tex.into_parts();
    assert_eq!(
        (
            parts.points.as_ptr(),
            parts.contours.as_ptr(),
            parts.glyphs.as_ptr()
        ),
        at
    );
    let back = OutlineTextures::from_parts(parts).expect("valid");
    assert_eq!(
        (
            back.points().as_ptr(),
            back.contours().as_ptr(),
            back.glyphs().as_ptr()
        ),
        at
    );
}

/// The parts of a two-glyph text: glyph 0 has contours 0..2 (points 0..40), glyph 1 contours 2..5
/// (points 40..52)
fn two_glyph_parts() -> OutlineTextureParts {
    text_of(&[synthetic('a', 40, 2), synthetic('b', 12, 3)])
        .to_textures()
        .into_parts()
}

/// `edit` applied to the two-glyph parts is refused with `want`
fn refused(edit: impl FnOnce(&mut OutlineTextureParts), want: OutlineTextureError) {
    let mut p = two_glyph_parts();
    edit(&mut p);
    let got = OutlineTextures::from_parts(p).map(|_| ());
    assert_eq!(got, Err(want));
}

const W: usize = OUTLINE_TEXTURE_WIDTH;

#[test]
fn a_texture_of_the_wrong_length_is_refused() {
    refused(
        |p| {
            p.points.pop();
        },
        OutlineTextureError::Length {
            which: TextureKind::Points,
            len: W * 4 - 1,
            want: W * 4,
        },
    );
    refused(
        |p| p.contours.push(0),
        OutlineTextureError::Length {
            which: TextureKind::Contours,
            len: W * 2 + 1,
            want: W * 2,
        },
    );
    refused(
        |p| {
            p.glyphs.pop();
        },
        OutlineTextureError::Length {
            which: TextureKind::Glyphs,
            len: W * 4 - 1,
            want: W * 4,
        },
    );
}

#[test]
fn rows_out_of_range_are_refused_before_their_size_is_computed() {
    for rows in [
        0,
        OUTLINE_TEXTURE_MAX_ROWS + 1,
        usize::MAX / W + 1,
        usize::MAX,
    ] {
        refused(
            |p| p.points_rows = rows,
            OutlineTextureError::Rows {
                which: TextureKind::Points,
                rows,
            },
        );
    }
}

#[test]
fn rows_past_the_fewest_are_refused() {
    refused(
        |p| {
            p.contours_rows = 2;
            p.contours.resize(2 * W * 2, 0);
        },
        OutlineTextureError::RowsNotFewest {
            which: TextureKind::Contours,
            rows: 2,
            want: 1,
        },
    );
}

#[test]
fn a_glyph_count_of_0_or_past_the_texture_is_refused() {
    for count in [0, W + 1] {
        refused(
            |p| p.glyph_count = count,
            OutlineTextureError::GlyphCount { count, capacity: W },
        );
    }
}

#[test]
fn a_text_advance_not_finite_and_above_0_is_refused() {
    for v in [0.0f32, -1.0, f32::INFINITY] {
        refused(
            |p| p.total_advance = v,
            OutlineTextureError::TotalAdvance(v),
        );
    }
    let mut p = two_glyph_parts();
    p.total_advance = f32::NAN;
    assert!(matches!(
        OutlineTextures::from_parts(p),
        Err(OutlineTextureError::TotalAdvance(v)) if v.is_nan()
    ));
}

/// A glyph's contour count of 2^23 or more (not exact in f32), negative or fractional is refused
#[test]
fn a_glyph_count_field_not_a_whole_number_below_2_pow_23_is_refused() {
    for value in [8_388_608.0f32, 1.0e9, -1.0, 1.5] {
        refused(
            |p| p.glyphs[4 + 3] = value,
            OutlineTextureError::GlyphField { glyph: 1, value },
        );
    }
}

/// Glyph 1 must start where glyph 0 ends (contour 2): overlap, reverse and gap are refused
#[test]
fn a_glyph_not_starting_where_the_one_before_ends_is_refused() {
    for first in [1.0f32, 0.0, 3.0] {
        refused(
            |p| p.glyphs[4 + 2] = first,
            OutlineTextureError::GlyphLayout {
                glyph: 1,
                first,
                want: 2,
            },
        );
    }
}

#[test]
fn a_glyph_past_the_contours_texture_is_refused() {
    refused(
        |p| p.glyphs[4 + 3] = W as f32,
        OutlineTextureError::GlyphOutOfContours {
            glyph: 1,
            end: 2 + W as u64,
            capacity: W,
        },
    );
}

/// Contour 3 must start where contour 2 ends (point 44): overlap, reverse, gap, i32::MAX and a negative
/// count are refused
#[test]
fn a_contour_not_starting_where_the_one_before_ends_is_refused() {
    for (first, count) in [(43, 4), (0, 4), (45, 4), (i32::MAX, 1), (44, -1)] {
        refused(
            |p| {
                p.contours[3 * 2] = first;
                p.contours[3 * 2 + 1] = count;
            },
            OutlineTextureError::ContourLayout {
                contour: 3,
                first,
                count,
                want: 44,
            },
        );
    }
}

#[test]
fn a_contour_past_the_points_texture_is_refused() {
    refused(
        |p| p.contours[4 * 2 + 1] = i32::MAX,
        OutlineTextureError::ContourOutOfPoints {
            contour: 4,
            end: 48 + i32::MAX as u64,
            capacity: W * 2,
        },
    );
}

#[test]
fn a_value_the_text_uses_not_finite_is_refused() {
    for (which, index) in [
        (TextureKind::Points, 0usize),
        (TextureKind::Points, 51 * 2 + 1),
        (TextureKind::Glyphs, 0),
        (TextureKind::Glyphs, 4 + 1),
    ] {
        for v in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            refused(
                |p| match which {
                    TextureKind::Points => p.points[index] = v,
                    _ => p.glyphs[index] = v,
                },
                OutlineTextureError::NonFinite { which, index },
            );
        }
    }
}

#[test]
fn a_value_past_the_text_not_0_is_refused() {
    refused(
        |p| p.points[52 * 2] = 1.0,
        OutlineTextureError::Padding {
            which: TextureKind::Points,
            index: 52 * 2,
        },
    );
    refused(
        |p| p.contours[5 * 2 + 1] = 1,
        OutlineTextureError::Padding {
            which: TextureKind::Contours,
            index: 5 * 2 + 1,
        },
    );
    refused(
        |p| p.glyphs[2 * 4] = -0.0,
        OutlineTextureError::Padding {
            which: TextureKind::Glyphs,
            index: 2 * 4,
        },
    );
}

/// What `from_parts` refuses as a value, `new` refuses too (by the same checks), so every payload it accepts
/// makes textures that round-trip
#[test]
fn new_refuses_the_values_the_textures_cannot_hold() {
    let a = synthetic('a', 40, 2);
    let at = |advance: f32, x_offset: f32| OutlineGlyphLayout { x_offset, advance };
    let new = |glyphs: Vec<OutlineGlyph>, layout, total| {
        MultiOutlineGlyphPayload::new(glyphs, layout, total).map(|_| ())
    };
    let t = |e| Err(OutlinePackError::Textures(e));
    for v in [0.0f32, -1.0, f32::INFINITY] {
        assert_eq!(
            new(vec![a.clone()], vec![at(1.0, 0.0)], v),
            t(OutlineTextureError::TotalAdvance(v))
        );
    }
    assert_eq!(
        new(vec![a.clone()], vec![at(f32::INFINITY, 0.0)], 1.0),
        t(OutlineTextureError::NonFinite {
            which: TextureKind::Glyphs,
            index: 0
        })
    );
    assert_eq!(
        new(
            vec![a.clone(), a.clone()],
            vec![at(1.0, 0.0), at(1.0, f32::NAN)],
            2.0
        ),
        t(OutlineTextureError::NonFinite {
            which: TextureKind::Glyphs,
            index: 5
        })
    );
    let mut bad = a.clone();
    bad.contours[1][3][1] = f32::NAN;
    let index = (bad.contours[0].len() + 3) * 2 + 1;
    assert_eq!(
        new(vec![bad], vec![at(1.0, 0.0)], 1.0),
        t(OutlineTextureError::NonFinite {
            which: TextureKind::Points,
            index
        })
    );
    assert!(new(vec![a], vec![at(1.0, 0.0)], 1.0).is_ok());
}

/// `-0.0` equals `0.0` but is not what the pack writes: refused in a glyph's first contour and in its count
#[test]
fn a_negative_zero_in_a_glyph_field_is_refused() {
    let mut compared = 0;
    for (glyph, field) in [(0usize, 2usize), (1, 3)] {
        let mut p = two_glyph_parts();
        if field == 3 {
            // glyph 1 the last, with no contours: its count 0 written as -0.0
            p.glyphs[4 + 3] = 0.0;
            p.contours[2 * 2..5 * 2].fill(0);
            p.points[40 * 2..52 * 2].fill(0.0);
        }
        assert!(
            OutlineTextures::from_parts(p.clone()).is_ok(),
            "the +0.0 form is accepted"
        );
        p.glyphs[glyph * 4 + field] = -0.0;
        match OutlineTextures::from_parts(p) {
            Err(OutlineTextureError::GlyphField { glyph: g, value }) => {
                assert_eq!(g, glyph);
                assert_eq!(value.to_bits(), (-0.0f32).to_bits());
            }
            other => panic!("glyph {glyph} field {field}: {other:?}"),
        }
        compared += 1;
    }
    assert_eq!(compared, 2);
}
