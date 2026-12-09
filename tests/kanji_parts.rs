//! A kanji whose decomposition reaches a part without a skeleton is an error, not a drawn box
//!
//! Until 2026-12-09 such a part fell to a catch-all that drew a four-line rectangle, so 719 of the
//! 1052 registered kanji (and 愛, whose decomposition is itself) drew a box that every "renders
//! non-empty" test counted as ink. The count of joyo kanji that draw without any missing part is
//! pinned exactly: adding parts raises it (update the number), losing one fails

use alice_font::cjk::ids_db::KANJI_DB;
use alice_font::glyph::kanji::{try_build_skeleton, KanjiError};

/// joyo kanji (the 1021 grade 1-6 rows of the DB) whose every part has a skeleton, as of this commit
const JOYO_DRAWN: usize = 311;

#[test]
fn a_missing_part_is_an_error_not_a_box() {
    // 愛 decomposes to itself and there is no skeleton for it
    assert_eq!(
        try_build_skeleton('愛').err(),
        Some(KanjiError::MissingPart {
            glyph: '愛',
            part: '愛'
        })
    );
    // not in the DB at all
    assert_eq!(
        try_build_skeleton('丈').err(),
        Some(KanjiError::NotRegistered('丈'))
    );
    // every part present
    for ch in ['会', '好', '森', '心', '日', '木'] {
        assert!(try_build_skeleton(ch).is_ok(), "{ch} should draw");
    }
}

#[test]
fn joyo_drawn_without_a_missing_part_is_pinned() {
    let (mut compared, mut drawn) = (0usize, 0usize);
    for def in KANJI_DB
        .iter()
        .filter(|d| matches!(d.joyo_grade, Some(1..=6)))
    {
        compared += 1;
        match try_build_skeleton(def.codepoint) {
            Ok(_) => drawn += 1,
            Err(KanjiError::MissingPart { glyph, .. }) => assert_eq!(glyph, def.codepoint),
            Err(e) => panic!(
                "{}: {e:?} (a registered joyo kanji must parse)",
                def.codepoint
            ),
        }
    }
    assert_eq!(compared, 1021, "joyo rows compared");
    assert_eq!(drawn, JOYO_DRAWN, "joyo kanji drawn without a missing part");
}

#[test]
#[ignore = "known defect: 710 of the 1021 joyo kanji need a part without a skeleton; display text moves to outlines from a real font"]
fn every_joyo_kanji_draws() {
    let missing: Vec<char> = KANJI_DB
        .iter()
        .filter(|d| matches!(d.joyo_grade, Some(1..=6)))
        .filter(|d| try_build_skeleton(d.codepoint).is_err())
        .map(|d| d.codepoint)
        .collect();
    assert!(
        missing.is_empty(),
        "{} joyo kanji do not draw",
        missing.len()
    );
}

/// No public glyph function returns an empty field (or a box) in place of a glyph: over every
/// registered kanji and both kana blocks, each answer is a drawn glyph or an error naming why
#[test]
fn no_public_glyph_function_returns_an_empty_field_for_a_registered_char() {
    use alice_font::glyph::{kanji, GlyphError, GlyphSdf};
    use alice_font::{glyph_dispatcher, MetaFontParams, SdfAtlas, SdfAtlasMulti};
    let p = MetaFontParams::sans_regular();
    let drawn =
        |g: &GlyphSdf| g.data.iter().any(|d| *d < 0.0) && g.data.iter().all(|d| d.is_finite());
    let (mut ok, mut err) = (0usize, 0usize);
    let chars = KANJI_DB
        .iter()
        .map(|d| d.codepoint)
        .chain(('\u{3041}'..='\u{3096}').chain('\u{30A1}'..='\u{30FA}'));
    for ch in chars {
        let via_dispatcher = glyph_dispatcher::generate(ch, &p);
        match &via_dispatcher {
            Ok(g) => {
                assert!(
                    drawn(g),
                    "{ch:?}: generate returned a glyph that draws nothing"
                );
                ok += 1;
            }
            Err(GlyphError::Kanji(KanjiError::MissingPart { glyph, .. })) => {
                assert_eq!(*glyph, ch);
                err += 1;
            }
            Err(GlyphError::NoGlyph(c)) => {
                assert_eq!(*c, ch);
                assert!(
                    !('\u{4E00}'..='\u{9FFF}').contains(&ch),
                    "{ch:?}: a kanji as NoGlyph"
                );
                err += 1;
            }
            Err(e) => panic!("{ch:?}: {e}"),
        }
        if ('\u{4E00}'..='\u{9FFF}').contains(&ch) {
            // the per-script entry agrees with the dispatcher
            assert_eq!(
                kanji::generate(ch, &p).is_ok(),
                via_dispatcher.is_ok(),
                "{ch:?}"
            );
        }
        // the atlases cache a glyph or report the same error, never an empty tile
        let mut atlas = SdfAtlas::new(2, p);
        let mut multi = SdfAtlasMulti::new(1, 2, p);
        assert_eq!(
            atlas.get_or_insert(ch).is_ok(),
            via_dispatcher.is_ok(),
            "{ch:?}"
        );
        assert_eq!(
            multi.get_or_insert(ch).is_ok(),
            via_dispatcher.is_ok(),
            "{ch:?}"
        );
        assert_eq!(
            atlas.occupied(),
            usize::from(via_dispatcher.is_ok()),
            "{ch:?}"
        );
    }
    assert_eq!(ok + err, KANJI_DB.len() + 86 + 90, "characters compared");
    assert!(ok >= JOYO_DRAWN, "drawn {ok}");
}
