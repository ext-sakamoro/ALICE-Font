//! Which kana this crate draws, over every code point of the two kana blocks, through the public entry: each of
//! those has a field with ink inside its box and a finite distance everywhere, every other is an error.
//!
//! Author: Moroya Sakamoto

use alice_font::glyph::GlyphError;
use alice_font::glyph_dispatcher::{generate, skeleton};
use alice_font::MetaFontParams;

const DRAWN: &str = "\
ぁあぃいぅうぇえぉおかがきぎくぐけげこごさざしじすずせぜそぞただちぢっつづてでとどなにぬねの\
はばぱひびぴふぶぷへべぺほぼぽまみむめもゃやゅゆょよらりるれろゎわをんゔ\
ァアィイゥウェエォオカガキギクグケゲコゴサザシジスズセゼソゾタダチヂッツヅテデトドナニヌネノ\
ハバパヒビピフブプヘベペホボポマミムメモャヤュユョヨラリルレロヮワヲンヴー";

#[test]
fn exactly_these_kana_are_drawn() {
    let params = MetaFontParams::sans_regular();
    let mut compared = 0;
    for ch in '\u{3040}'..='\u{30ff}' {
        let glyph = generate(ch, &params);
        assert_eq!(
            skeleton(ch, &params).is_some(),
            DRAWN.contains(ch),
            "{ch}: skeleton"
        );
        if !DRAWN.contains(ch) {
            assert_eq!(glyph.err(), Some(GlyphError::NoGlyph(ch)), "{ch}");
            continue;
        }
        let sdf = glyph.unwrap_or_else(|e| panic!("{ch}: {e:?}"));
        assert!(sdf.data.iter().all(|d| d.is_finite()), "{ch}: not finite");
        assert!(sdf.data.iter().any(|d| *d < 0.0), "{ch}: no ink");
        assert_eq!(sdf.advance, 1.0, "{ch}: advance");
        let (low, high) = (sdf.bbox_min, sdf.bbox_max);
        let inside = low.x > -0.5 && high.x < 1.5 && low.y > -0.5 && high.y < 1.5;
        assert!(
            inside && low.x < high.x && low.y < high.y,
            "{ch}: {low:?} {high:?}"
        );
        compared += 1;
    }
    assert_eq!(compared, DRAWN.chars().count());
    assert_eq!(compared, 82 + 83);
}
