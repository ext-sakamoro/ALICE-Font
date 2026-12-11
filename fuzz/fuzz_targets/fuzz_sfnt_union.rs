//! Fuzz the overlap removal on glyphs from arbitrary font bytes: parse, curves, union.
//!
//! Input: the layout of fuzz_sfnt_font (4 bytes of little-endian code point, then the font; its seeds in
//! fuzz/seeds/fuzz_sfnt_font/). The code point's glyph is read as curves and its union taken twice: as it is, and
//! laid over a copy of itself moved by an offset from the code point's upper bytes (so the crossings, the rounding
//! and the splitting run on real font curves). Every outcome is `Ok` or a named `UnionError`; nothing may panic.
//! Time and memory are bounded by the union's own caps (MAX_UNION_PIECES, MAX_UNION_WORK, MAX_SPLIT_ROUNDS) and
//! checked by the job's -timeout and -rss_limit_mb.

#![no_main]

use alice_font::outline::curves::{CurveGlyph, CurveSegment};
use alice_font::outline::sfnt::SfntGlyphs;
use alice_font::outline::union::union_nonzero;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    if data.len() < 4 {
        return;
    }
    let raw = u32::from_le_bytes([data[0], data[1], data[2], data[3]]);
    let Ok(font) = SfntGlyphs::parse(&data[4..]) else {
        return;
    };
    let Some(ch) = char::from_u32(raw & 0x1F_FFFF) else {
        return;
    };
    let Ok(glyph) = font.curves(ch) else {
        return;
    };
    let _ = union_nonzero(&glyph);
    // the offset from the code point's top byte: -64..=63 grid steps in x, the same bits turned in y
    let top = i32::from(data[3] & 0x7F) - 64;
    let shift = |p: [i32; 2]| [p[0] + top, p[1] - top / 2];
    let mut contours = glyph.contours().to_vec();
    contours.extend(glyph.contours().iter().map(|c| {
        c.iter()
            .map(|s| match *s {
                CurveSegment::Line(a, b) => CurveSegment::Line(shift(a), shift(b)),
                CurveSegment::Quad(a, c, b) => CurveSegment::Quad(shift(a), shift(c), shift(b)),
            })
            .collect::<Vec<_>>()
    }));
    if let Ok(laid) = CurveGlyph::new(ch, contours, glyph.advance()) {
        let _ = union_nonzero(&laid);
    }
});
