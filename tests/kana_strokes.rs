//! How each base kana is written: the number of strokes, their order and direction, and where one touches another,
//! against tables written from the stroke order taught in school.
//!
//! A stroke is the curves drawn without a lift: a curve that begins exactly where the one before ended goes on with
//! the same stroke. A table entry is `<start cell>><end cell>` per stroke, in writing order; the cells are columns
//! a, b, c from the left and rows 1, 2, 3 from the top, the em split in thirds, each grown by `MARGIN`.
//!
//! What it sees: a missing or an extra stroke, two strokes run together or one cut in two, another order, a stroke
//! drawn backwards or in the wrong part of the letter, and strokes that have to touch but do not. What it can not
//! see: curvature and proportion; those are the legibility check's (`examples/kana_legibility.rs`).
//!
//! Author: Moroya Sakamoto

use alice_font::glyph::GlyphSkeleton;
use alice_font::{glyph_dispatcher, MetaFontParams};

const MARGIN: f32 = 0.06;

const HIRAGANA: &[(char, &str)] = &[
    ('あ', "a1>c1 b1>b3 c2>b3"),
    ('い', "a1>b3 c1>c2"),
    ('う', "b1>b1 a2>b3"),
    ('え', "b1>b1 a2>c3"),
    ('お', "a1>b1 b1>b3 c1>c2"),
    ('か', "a1>b3 b1>a3 c1>c2"),
    ('き', "a1>c1 a2>c2 b1>c2 a3>c3"),
    ('く', "c1>c3"),
    ('け', "a1>a3 b2>c2 c1>b3"),
    ('こ', "a1>c1 a3>c3"),
    ('さ', "a1>c1 b1>c2 a3>c3"),
    ('し', "a1>c3"),
    ('す', "a1>c1 b1>b3"),
    ('せ', "a2>c2 c1>b3 a1>c3"),
    ('そ', "a1>c3"),
    ('た', "a1>b1 b1>a3 b2>c2 b3>c3"),
    ('ち', "a1>c1 b1>a3"),
    ('つ', "a2>a3"),
    ('て', "a1>c3"),
    ('と', "a1>b2 c2>c3"),
    ('な', "a1>b1 b1>a2 c1>c2 b2>c3"),
    ('に', "a1>a3 b1>c1 b2>c3"),
    ('ぬ', "a1>b3 b1>c3"),
    ('ね', "a1>a3 a1>c3"),
    ('の', "b1>b3"),
    ('は', "a1>a3 b1>c1 c1>c3"),
    ('ひ', "a1>c2"),
    ('ふ', "b1>b1 b2>a3 a2>a3 c2>c3"),
    ('へ', "a2>c3"),
    ('ほ', "a1>a3 b1>c1 b2>c2 c1>c3"),
    ('ま', "a1>c1 a2>c2 b1>c3"),
    ('み', "a1>c3 c2>b3"),
    ('む', "a1>b1 b1>c2 c1>c2"),
    ('め', "a1>b3 b1>b3"),
    ('も', "b1>c2 a1>c1 a2>c2"),
    ('や', "a2>b2 b1>b1 a1>b3"),
    ('ゆ', "a1>b3 b1>a3"),
    ('よ', "b1>c1 b1>c3"),
    ('ら', "a1>b1 a1>a3"),
    ('り', "a1>b2 c1>b3"),
    ('る', "a1>b3"),
    ('れ', "a1>a3 a1>c3"),
    ('ろ', "a1>a3"),
    ('わ', "a1>a3 a1>b3"),
    ('を', "a1>c1 b1>b3 c2>c3"),
    ('ん', "b1>c2"),
];

const KATAKANA: &[(char, &str)] = &[
    ('ア', "a1>b2 b2>a3"),
    ('イ', "c1>a2 b2>b3"),
    ('ウ', "b1>b1 a1>a2 a1>b3"),
    ('エ', "a1>c1 b1>b3 a3>c3"),
    ('オ', "a1>c1 b1>b3 b1>a3"),
    ('カ', "a1>b3 b1>a3"),
    ('キ', "a1>c1 a2>c2 b1>b3"),
    ('ク', "b1>a2 b1>a3"),
    ('ケ', "a1>a2 a1>c1 b1>a3"),
    ('コ', "a1>c3 a3>c3"),
    ('サ', "a1>c1 a1>a2 c1>b3"),
    ('シ', "a1>b1 a2>a2 a3>c1"),
    ('ス', "a1>a3 b2>c3"),
    ('セ', "a2>c2 b1>c3"),
    ('ソ', "a1>a2 c1>a3"),
    ('タ', "b1>a2 b1>a3 b2>c3"),
    ('チ', "c1>a1 a2>c2 b1>a3"),
    ('ツ', "a1>a2 b1>b2 c1>a3"),
    ('テ', "a1>c1 a2>c2 b2>a3"),
    ('ト', "a1>a3 a2>c2"),
    ('ナ', "a2>c2 b1>a3"),
    ('ニ', "a1>c1 a3>c3"),
    ('ヌ', "a1>a3 a2>c3"),
    ('ネ', "b1>b1 a1>a3 b2>b3 b2>c3"),
    ('ノ', "c1>a3"),
    ('ハ', "a1>a3 c1>c3"),
    ('ヒ', "a2>c2 a1>c3"),
    ('フ', "a1>a3"),
    ('ヘ', "a2>c3"),
    ('ホ', "a1>c1 b1>b3 a2>a3 c2>c3"),
    ('マ', "a1>b3 b2>c3"),
    ('ミ', "a1>c1 a2>c2 a3>c3"),
    ('ム', "b1>c3 c2>c3"),
    ('メ', "c1>a3 a2>c3"),
    ('モ', "a1>c1 a2>c2 b1>c3"),
    ('ヤ', "a2>c2 a1>b3"),
    ('ユ', "a1>c3 a3>c3"),
    ('ヨ', "a1>c3 a2>c2 a3>c3"),
    ('ラ', "a1>c1 a2>a3"),
    ('リ', "a1>a2 c1>b3"),
    ('ル', "a1>a3 b1>c2"),
    ('レ', "a1>c2"),
    ('ロ', "a1>a3 a1>c3 a3>c3"),
    ('ワ', "a1>a2 a1>a3"),
    ('ヲ', "a1>c1 a2>c2 c1>a3"),
    ('ン', "a1>b2 a3>c2"),
    ('ー', "a2>c2"),
];

/// (letter, a stroke, the stroke one of its ends has to touch): the closed corners and the branches. Strokes are
/// counted from 1.
const TOUCH: &[(char, usize, usize)] = &[
    ('ウ', 1, 3),
    ('エ', 2, 1),
    ('エ', 2, 3),
    ('コ', 2, 1),
    ('ヨ', 2, 1),
    ('ヨ', 3, 1),
    ('ロ', 1, 2),
    ('ロ', 3, 1),
    ('ロ', 3, 2),
    ('ワ', 1, 2),
    ('ユ', 1, 2),
    ('モ', 3, 1),
    ('ほ', 4, 2),
    ('よ', 1, 2),
];

type At = [f32; 2];

/// The skeleton's curves joined into strokes: each a list of points along the pen's path
fn strokes(sk: &GlyphSkeleton) -> Vec<Vec<At>> {
    let mut out: Vec<Vec<At>> = Vec::new();
    for s in &sk.strokes[..sk.stroke_count] {
        let p = [s.p0, s.p1, s.p2, s.p3].map(|p| [p.x, p.y]);
        if out.last().and_then(|s| s.last()) != Some(&p[0]) {
            out.push(vec![p[0]]);
        }
        let path = out.last_mut().expect("a stroke was begun");
        for i in 1..=32 {
            let (t, u) = (i as f32 / 32.0, 1.0 - i as f32 / 32.0);
            let w = [u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t];
            let at = |k: usize| (0..4).map(|j| w[j] * p[j][k]).sum();
            path.push(if i == 32 { p[3] } else { [at(0), at(1)] });
        }
    }
    out
}

fn in_cell(cell: &str, [x, y]: At) -> bool {
    let b = cell.as_bytes();
    let (col, row) = (f32::from(b[0] - b'a'), f32::from(b[1] - b'1'));
    let inside = |v: f32, low: f32| v >= low / 3.0 - MARGIN && v <= (low + 1.0) / 3.0 + MARGIN;
    inside(x, col) && inside(y, 2.0 - row)
}

fn of(ch: char) -> Vec<Vec<At>> {
    let sk = glyph_dispatcher::skeleton(ch, &MetaFontParams::sans_regular());
    strokes(&sk.unwrap_or_else(|| panic!("{ch}: no skeleton")))
}

fn faults(table: &[(char, &str)], draw: &dyn Fn(char) -> Vec<Vec<At>>) -> (usize, Vec<String>) {
    let (mut compared, mut out) = (0, Vec::new());
    for &(ch, row) in table {
        let (drawn, want) = (draw(ch), row.split_whitespace().collect::<Vec<_>>());
        if drawn.len() != want.len() {
            out.push(format!("{ch}: {} strokes for {}", drawn.len(), want.len()));
            continue;
        }
        for (i, (path, w)) in drawn.iter().zip(&want).enumerate() {
            let (a, b) = w.split_once('>').expect("<cell>><cell>");
            let (start, end) = (path[0], path[path.len() - 1]);
            compared += 1;
            if !in_cell(a, start) || !in_cell(b, end) {
                out.push(format!(
                    "{ch} stroke {}: {start:.2?} > {end:.2?}, not {w}",
                    i + 1
                ));
            }
        }
    }
    (compared, out)
}

/// The least distance from either end of `path` to `other`
fn reach(path: &[At], other: &[At]) -> f32 {
    let ends = [path[0], path[path.len() - 1]];
    let far = |a: At, b: At| (a[0] - b[0]).hypot(a[1] - b[1]);
    let each = ends
        .iter()
        .flat_map(|e| other.iter().map(move |o| far(*e, *o)));
    each.fold(f32::MAX, f32::min)
}

/// `strokes` puts points at most this far apart (the longest curve is under one em)
const TOUCHING: f32 = 1.0 / 32.0;

#[test]
fn every_base_kana_is_written_as_taught() {
    for (table, kana, count) in [(HIRAGANA, 46, 104), (KATAKANA, 47, 109)] {
        assert_eq!(table.len(), kana);
        let (compared, out) = faults(table, &of);
        assert!(out.is_empty(), "{}", out.join("\n"));
        assert_eq!(compared, count);
    }
}

#[test]
fn the_tables_cover_every_base_kana() {
    let names = |t: &[(char, &str)]| t.iter().map(|r| r.0).collect::<String>();
    assert_eq!(
        names(HIRAGANA),
        "あいうえおかきくけこさしすせそたちつてとなにぬねのはひふへほまみむめもやゆよらりるれろわをん"
    );
    assert_eq!(
        names(KATAKANA),
        "アイウエオカキクケコサシスセソタチツテトナニヌネノハヒフヘホマミムメモヤユヨラリルレロワヲンー"
    );
}

#[test]
fn strokes_that_meet_touch() {
    for &(ch, a, b) in TOUCH {
        let s = of(ch);
        let gap = reach(&s[a - 1], &s[b - 1]).min(reach(&s[b - 1], &s[a - 1]));
        assert!(
            gap <= TOUCHING,
            "{ch}: strokes {a} and {b} are {gap:.3} apart"
        );
    }
}

/// コ ヨ ロ: the last level stroke ends on the upright, it does not stop short of it or cross it
#[test]
fn the_last_level_stroke_ends_on_the_upright() {
    for ch in ['コ', 'ヨ', 'ロ'] {
        let s = of(ch);
        let (last, upright) = (&s[s.len() - 1], &s[if ch == 'ロ' { 1 } else { 0 }]);
        let (end, foot) = (last[last.len() - 1], upright[upright.len() - 1]);
        let gap = (end[0] - foot[0]).hypot(end[1] - foot[1]);
        assert!(gap <= TOUCHING, "{ch}: {end:.2?} and {foot:.2?}");
    }
}

#[test]
fn a_changed_letter_is_seen() {
    type Change = fn(&mut Vec<Vec<At>>);
    let cases: [(&str, char, Change); 5] = [
        ("a stroke dropped", 'ク', |s| drop(s.remove(0))),
        ("a stroke backwards", 'リ', |s| s[1].reverse()),
        ("two strokes swapped", 'も', |s| s.swap(0, 1)),
        ("two strokes run together", 'き', |s| {
            let last = s.pop().expect("four strokes");
            s[2].extend(last);
        }),
        ("a letter upside down", 'う', |s| {
            s.iter_mut().flatten().for_each(|p| p[1] = 1.0 - p[1]);
        }),
    ];
    for (name, ch, change) in cases {
        let table = if HIRAGANA.iter().any(|r| r.0 == ch) {
            HIRAGANA
        } else {
            KATAKANA
        };
        let draw = |c: char| {
            let mut s = of(c);
            if c == ch {
                change(&mut s);
            }
            s
        };
        let out = faults(table, &draw).1;
        assert!(
            !out.is_empty() && out.iter().all(|f| f.starts_with(ch)),
            "{name}: {out:?}"
        );
    }
}
