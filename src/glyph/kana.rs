//! From a kana's pen path to its skeleton: the curves, the marks and the small letters, for hiragana and katakana
//! alike
//!
//! SPDX-License-Identifier: LicenseRef-Proprietary
//! Author: Moroya Sakamoto

use crate::glyph::{GlyphSkeleton, MAX_GLYPH_STROKES};
use crate::stroke::{Point2, Stroke};

/// Points in hundredths of an em, y up, joined by a smooth curve; a run that begins where the one before ends goes
/// on without a lift (a corner)
type Run = [[u8; 2]];

/// A base letter and its runs in writing order
pub(crate) type Kana = (char, &'static [&'static Run]);

/// Every kana is as wide as the em, the small ones too
const ADVANCE: f32 = 1.0;

/// A marked letter is the base letter at this scale, the lower left corner kept, under its mark
const MARKED_SCALE: f32 = 0.8;
/// A small letter is the base letter at this scale, on the same baseline, in the middle of the em
const SMALL_SCALE: f32 = 0.82;

const DAKUTEN: &[&Run] = &[&[[72, 93], [79, 81]], &[[87, 97], [94, 85]]];
/// A ring
const HANDAKUTEN: &[&Run] = &[&[[85, 97], [76, 88], [85, 79], [94, 88], [85, 97]]];

/// (marked, base) in hiragana; katakana lies at a fixed distance
const WITH_DAKUTEN: &[(char, char)] = &[
    ('が', 'か'),
    ('ぎ', 'き'),
    ('ぐ', 'く'),
    ('げ', 'け'),
    ('ご', 'こ'),
    ('ざ', 'さ'),
    ('じ', 'し'),
    ('ず', 'す'),
    ('ぜ', 'せ'),
    ('ぞ', 'そ'),
    ('だ', 'た'),
    ('ぢ', 'ち'),
    ('づ', 'つ'),
    ('で', 'て'),
    ('ど', 'と'),
    ('ば', 'は'),
    ('び', 'ひ'),
    ('ぶ', 'ふ'),
    ('べ', 'へ'),
    ('ぼ', 'ほ'),
    ('ゔ', 'う'),
];
const WITH_HANDAKUTEN: &[(char, char)] = &[
    ('ぱ', 'は'),
    ('ぴ', 'ひ'),
    ('ぷ', 'ふ'),
    ('ぺ', 'へ'),
    ('ぽ', 'ほ'),
];
const SMALL: &[(char, char)] = &[
    ('ぁ', 'あ'),
    ('ぃ', 'い'),
    ('ぅ', 'う'),
    ('ぇ', 'え'),
    ('ぉ', 'お'),
    ('っ', 'つ'),
    ('ゃ', 'や'),
    ('ゅ', 'ゆ'),
    ('ょ', 'よ'),
    ('ゎ', 'わ'),
];

/// How many curves the runs give; `None` when a run has fewer than two points
const fn curves(runs: &[&Run]) -> Option<usize> {
    let (mut n, mut i) = (0, 0);
    while i < runs.len() {
        if runs[i].len() < 2 {
            return None;
        }
        n += runs[i].len() - 1;
        i += 1;
    }
    Some(n)
}

const fn runs_of(table: &[Kana], code: u32) -> Option<&'static [&'static Run]> {
    let mut i = 0;
    while i < table.len() {
        if table[i].0 as u32 == code {
            return Some(table[i].1);
        }
        i += 1;
    }
    None
}

const fn fits(runs: &[&Run], mark: &[&Run]) -> bool {
    match (curves(runs), curves(mark)) {
        (Some(a), Some(b)) => a + b <= MAX_GLYPH_STROKES,
        _ => false,
    }
}

/// Whether a skeleton holds every letter of the table, with its mark, and every marked or small letter has its base.
/// Each script's module asks while it is built, so a table that does not fit stops the build
pub(crate) const fn all_fit(table: &[Kana], offset: u32) -> bool {
    let mut i = 0;
    while i < table.len() {
        if !fits(table[i].1, &[]) {
            return false;
        }
        i += 1;
    }
    let groups = [
        (WITH_DAKUTEN, DAKUTEN),
        (WITH_HANDAKUTEN, HANDAKUTEN),
        (SMALL, &[]),
    ];
    let mut g = 0;
    while g < groups.len() {
        let (pairs, mark) = groups[g];
        let mut i = 0;
        while i < pairs.len() {
            match runs_of(table, pairs[i].1 as u32 + offset) {
                Some(base) if fits(base, mark) => {}
                _ => return false,
            }
            i += 1;
        }
        g += 1;
    }
    true
}

/// Adds the runs' curves: through every point, the tangent at an inner point half the step between its neighbours
/// and at an end a third of the way to the next control (two points give a straight line)
fn draw(skel: &mut GlyphSkeleton, runs: &[&Run], scale: f32, dx: f32) {
    for run in runs {
        let at = |i: usize| {
            let [x, y] = run[i].map(|v| f32::from(v) / 100.0 * scale);
            Point2::new(x + dx, y)
        };
        let last = run.len() - 1;
        let tangent = |i: usize| {
            let (a, b) = (at(i.saturating_sub(1)), at((i + 1).min(last)));
            let part = if i == 0 || i == last { 3.0 } else { 6.0 };
            Point2::new((b.x - a.x) / part, (b.y - a.y) / part)
        };
        for i in 0..last {
            let (a, b, s, e) = (at(i), at(i + 1), tangent(i), tangent(i + 1));
            skel.add_stroke(Stroke::new(
                a,
                Point2::new(a.x + s.x, a.y + s.y),
                Point2::new(b.x - e.x, b.y - e.y),
                b,
            ));
        }
    }
}

/// The skeleton of `ch` from the base letters in `table`; `offset` is the script's distance from hiragana
pub(crate) fn skeleton(table: &[Kana], offset: u32, ch: char) -> Option<GlyphSkeleton> {
    let base = |ch: char| table.iter().find(|k| k.0 == ch).map(|k| k.1);
    let from = |pairs: &[(char, char)]| {
        let shifted = |c: char| char::from_u32(c as u32 + offset);
        let pair = pairs.iter().find(|p| shifted(p.0) == Some(ch))?;
        base(shifted(pair.1)?)
    };
    let mut skel = GlyphSkeleton::whitespace(ADVANCE);
    if let Some(runs) = base(ch) {
        draw(&mut skel, runs, 1.0, 0.0);
    } else if let Some(runs) = from(WITH_DAKUTEN) {
        draw(&mut skel, runs, MARKED_SCALE, 0.0);
        draw(&mut skel, DAKUTEN, 1.0, 0.0);
    } else if let Some(runs) = from(WITH_HANDAKUTEN) {
        draw(&mut skel, runs, MARKED_SCALE, 0.0);
        draw(&mut skel, HANDAKUTEN, 1.0, 0.0);
    } else {
        draw(
            &mut skel,
            from(SMALL)?,
            SMALL_SCALE,
            (1.0 - SMALL_SCALE) / 2.0,
        );
    }
    Some(skel)
}
