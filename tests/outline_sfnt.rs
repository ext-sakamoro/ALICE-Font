//! alice_font::outline::sfnt: a font's glyph becomes a field; a char the font lacks is an error, not a shape
//!
//! oracle: the committed letter subset (tools/real-font-join/fixtures, BIZ UDPGothic under the OFL)
//! holds exactly the distinct chars of the letter page; the page's checksum through this module is
//! pinned in the tool's own tests (LETTER_CHECKSUM), so here only the boundary is fixed
#![cfg(feature = "sfnt")]

use alice_font::outline::sfnt::{SfntGlyphError, SfntGlyphs};

const FONT: &[u8] = include_bytes!("../tools/real-font-join/fixtures/letter-subset.ttf");
const PAGE: &str = include_str!("../tools/real-font-join/fixtures/letter.txt");

#[test]
fn every_char_of_the_page_is_in_the_subset_and_builds_a_field_with_inside_and_outside() {
    let f = SfntGlyphs::parse(FONT).unwrap();
    let mut n = 0;
    for ch in PAGE.chars().filter(|c| !c.is_whitespace()) {
        assert!(f.has(ch), "{ch:?}");
        let g = f.glyph(ch).unwrap();
        assert!(g.data.iter().any(|&d| d < 0.0), "{ch:?}: no inside texel");
        assert!(g.data.iter().any(|&d| d > 0.0), "{ch:?}: no outside texel");
        assert!(
            g.advance > 0.0 && g.advance <= 1.5,
            "{ch:?}: advance {}",
            g.advance
        );
        n += 1;
    }
    assert!(n > 0, "compared 0 chars");
}

#[test]
fn a_char_the_subset_lacks_is_not_in_font_not_a_shape() {
    let f = SfntGlyphs::parse(FONT).unwrap();
    // 'Z' and '鬱' are not on the letter page, so the subset has no glyph for them
    for ch in ['Z', '鬱'] {
        assert!(!PAGE.contains(ch));
        assert!(!f.has(ch));
        assert!(matches!(f.glyph(ch), Err(SfntGlyphError::NotInFont(c)) if c == ch));
    }
}

#[test]
fn bytes_that_are_not_a_font_are_a_parse_error() {
    for bytes in [&b""[..], &b"not a font"[..], &FONT[..12]] {
        assert!(
            matches!(SfntGlyphs::parse(bytes), Err(SfntGlyphError::Parse(_))),
            "{} bytes",
            bytes.len()
        );
    }
}
