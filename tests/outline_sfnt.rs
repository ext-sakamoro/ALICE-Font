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

/// The font with the format field of every Unicode `cmap` subtable set to `format`, and its encoding record
/// moved to platform 0 / encoding 4 (Unicode, full repertoire) so the reader treats the subtable as a Unicode
/// map whatever the format (the subset's only record is 3 / 10, which the reader takes only in format 12 or 13
/// and would skip in any other); the table directory's checksums are not verified by the reader
fn with_cmap_format(format: u16) -> Vec<u8> {
    let mut b = FONT.to_vec();
    let be16 = |b: &[u8], at: usize| usize::from(u16::from_be_bytes([b[at], b[at + 1]]));
    let be32 =
        |b: &[u8], at: usize| u32::from_be_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]]) as usize;
    let tables = be16(&b, 4);
    let cmap = (0..tables)
        .map(|i| 12 + i * 16)
        .find(|&r| &b[r..r + 4] == b"cmap")
        .map(|r| be32(&b, r + 8))
        .expect("the subset has a cmap");
    let mut patched = 0;
    for i in 0..be16(&b, cmap + 2) {
        let rec = cmap + 4 + i * 8;
        let (platform, encoding) = (be16(&b, rec), be16(&b, rec + 2));
        if platform == 0 || (platform == 3 && (encoding == 1 || encoding == 10)) {
            let at = cmap + be32(&b, rec + 4);
            if be16(&b, at) != 14 {
                b[at..at + 2].copy_from_slice(&format.to_be_bytes());
                b[rec..rec + 4].copy_from_slice(&[0, 0, 0, 4]);
                patched += 1;
            }
        }
    }
    assert!(patched > 0, "no Unicode subtable patched");
    b
}

#[test]
fn a_cmap_format_the_reader_does_not_read_is_unsupported_not_a_parse_error() {
    // format 99 does not exist: the font is a font, its char map is in a format this reader refuses
    let bytes = with_cmap_format(99);
    assert!(
        matches!(
            SfntGlyphs::parse(&bytes),
            Err(SfntGlyphError::UnsupportedFormat { ch: None, .. })
        ),
        "{:?}",
        SfntGlyphs::parse(&bytes).err()
    );
}

#[test]
fn a_font_whose_only_char_maps_are_skipped_formats_is_unsupported_not_every_char_missing() {
    // format 8 (mixed 16/32-bit) is skipped by the reader: no char map is read, so no char can be looked up,
    // which is not the same as the font lacking the char
    let bytes = with_cmap_format(8);
    let f = SfntGlyphs::parse(&bytes).unwrap();
    let ch = PAGE.chars().find(|c| !c.is_whitespace()).unwrap();
    assert!(!f.has(ch));
    assert!(
        matches!(f.glyph(ch), Err(SfntGlyphError::UnsupportedFormat { ch: Some(c), .. }) if c == ch),
        "{:?}",
        f.glyph(ch).err()
    );
    // the unpatched font still answers NotInFont for a char it lacks
    let f = SfntGlyphs::parse(FONT).unwrap();
    assert!(matches!(f.glyph('Z'), Err(SfntGlyphError::NotInFont('Z'))));
}

/// the weight class passes through from the font: the fixture has no `OS/2` table (read apart from the crate, a
/// python walk of its table directory), so `None`; alice-sfnt's test font quad.ttf has 400
#[test]
fn weight_class_passes_through() {
    let font = SfntGlyphs::parse(FONT).unwrap();
    assert_eq!(font.weight_class().unwrap(), None);
    // alice-sfnt's quad.ttf has one, 400 (python read of its OS/2 at byte 300)
    let quad =
        SfntGlyphs::parse(include_bytes!("../crates/alice-sfnt/tests/fonts/quad.ttf")).unwrap();
    assert_eq!(quad.weight_class().unwrap(), Some(400));
}
