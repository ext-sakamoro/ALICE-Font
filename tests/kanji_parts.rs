//! A kanji whose decomposition reaches a part without a skeleton is an error, not a drawn box
//!
//! Until 2026-12-09 such a part fell to a catch-all that drew a four-line rectangle, so 719 of the
//! 1052 registered kanji (and 愛, whose decomposition is itself) drew a box that every "renders
//! non-empty" test counted as ink. The count of joyo kanji that draw without any missing part is
//! pinned exactly: adding parts raises it (update the number), losing one fails

use alice_font::cjk::ids_db::KANJI_DB;
use alice_font::glyph::kanji::{try_build_skeleton, KanjiError};

/// joyo kanji (grade 1-6 in the DB) whose every part has a skeleton, as of this commit
const JOYO_DRAWN: usize = 0;

#[test]
fn a_missing_part_is_an_error_not_a_box() {
    // 愛 decomposes to itself and there is no skeleton for it
    assert_eq!(
        try_build_skeleton('愛').err(),
        Some(KanjiError::MissingPart { glyph: '愛', part: '愛' })
    );
    // not in the DB at all
    assert_eq!(try_build_skeleton('丈').err(), Some(KanjiError::NotRegistered('丈')));
    // every part present
    for ch in ['会', '好', '森', '心', '日', '木'] {
        assert!(try_build_skeleton(ch).is_ok(), "{ch} should draw");
    }
}

#[test]
fn joyo_drawn_without_a_missing_part_is_pinned() {
    let (mut compared, mut drawn) = (0usize, 0usize);
    for def in KANJI_DB.iter().filter(|d| matches!(d.joyo_grade, Some(1..=6))) {
        compared += 1;
        match try_build_skeleton(def.codepoint) {
            Ok(_) => drawn += 1,
            Err(KanjiError::MissingPart { glyph, .. }) => assert_eq!(glyph, def.codepoint),
            Err(e) => panic!("{}: {e:?} (a registered joyo kanji must parse)", def.codepoint),
        }
    }
    assert_eq!(compared, 1018, "joyo rows compared");
    assert_eq!(drawn, JOYO_DRAWN, "joyo kanji drawn without a missing part");
}
