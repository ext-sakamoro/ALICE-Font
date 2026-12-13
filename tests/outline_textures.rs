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
    OutlineGlyphLayout, OutlinePackError, TextureKind, OUTLINE_TEXTURE_MAX_CONTOURS,
    OUTLINE_TEXTURE_MAX_GLYPHS, OUTLINE_TEXTURE_MAX_POINTS, OUTLINE_TEXTURE_WIDTH, TILE_EM_BOTTOM,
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
