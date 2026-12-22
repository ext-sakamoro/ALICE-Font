//! The heavy face against the ratios it is written from, counted from the finished points
//!
//! Nothing here calls the construction's own functions: widths and heights are read off the polygons by cutting
//! them with lines, crossings are decided in integers (the points are multiples of 1/4096 em), and the arcs are
//! judged from their own turning. Each check prints how much it compared, fails when that is nothing, and is shown
//! to refuse an outline it must refuse.

use alice_font::outline::heavy::{outline, outline_with, Thickness, CHARS};
use alice_font::outline::OutlineGlyph;

type P = [f64; 2];
type Poly = Vec<P>;
type Letter = Vec<Poly>;
type IntPoly = Vec<[i64; 2]>;

const STEPS: f64 = 4096.0;

// ─── reading the points ───────────────────────────────────────────────────

/// The seven letters set side by side by their advances
#[derive(Clone)]
struct Word(Vec<Letter>);

const E: usize = 0;
const X: usize = 1;
const T: usize = 2;
const O: usize = 3;
const R: usize = 4;
const I: usize = 5;
const A: usize = 6;

fn letter(g: &OutlineGlyph, dx: f64) -> Letter {
    let point = |p: &[f32; 2]| [f64::from(p[0]) + dx, f64::from(p[1])];
    g.contours
        .iter()
        .map(|c| c.iter().map(point).collect())
        .collect()
}

fn word(t: &Thickness) -> Word {
    let mut pen = 0.0;
    let mut out = Vec::new();
    for ch in CHARS {
        let g = outline_with(ch, t).expect("drawn");
        out.push(letter(&g, pen));
        pen += f64::from(g.advance);
    }
    Word(out)
}

/// `[x0, y0, x1, y1]`
fn bounds(l: &[Poly]) -> [f64; 4] {
    let mut b = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
    for p in l.iter().flatten() {
        b = [
            b[0].min(p[0]),
            b[1].min(p[1]),
            b[2].max(p[0]),
            b[3].max(p[1]),
        ];
    }
    b
}

/// The inside pieces of the line `coordinate 1 - axis = at`, as intervals of coordinate `axis` (non-zero rule)
fn cut(l: &[Poly], axis: usize, at: f64) -> Vec<[f64; 2]> {
    let across = 1 - axis;
    let mut hits: Vec<(f64, i32)> = Vec::new();
    for c in l {
        for (k, p) in c.iter().enumerate() {
            let q = c[(k + 1) % c.len()];
            if (p[across] <= at) != (q[across] <= at) {
                let u = (at - p[across]) / (q[across] - p[across]);
                let dir = if p[across] <= at { 1 } else { -1 };
                hits.push((p[axis] + u * (q[axis] - p[axis]), dir));
            }
        }
    }
    hits.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut out = Vec::new();
    let (mut w, mut start) = (0, 0.0);
    for (x, d) in hits {
        if w == 0 {
            start = x;
        }
        w += d;
        if w == 0 && x > start {
            out.push([start, x]);
        }
    }
    out
}

/// The length of piece `k` of a cut that must have `n` pieces (NaN, which no tolerance accepts, otherwise)
fn piece(l: &[Poly], axis: usize, at: f64, n: usize, k: usize) -> f64 {
    let c = cut(l, axis, at);
    if c.len() == n {
        c[k][1] - c[k][0]
    } else {
        f64::NAN
    }
}

// ─── the ratios ───────────────────────────────────────────────────────────

/// Allowed error of a thickness, in cap heights
const THICK: f64 = 0.0045;
/// Allowed error of one end of a dimension, in cap heights
const END: f64 = 0.011;

struct Row {
    name: &'static str,
    want: f64,
    allowed: f64,
    got: f64,
}

impl Row {
    fn off(&self) -> bool {
        let err = (self.got - self.want).abs();
        // a NaN (a cut with the wrong number of pieces) is off as well
        !matches!(
            err.partial_cmp(&self.allowed),
            Some(std::cmp::Ordering::Less | std::cmp::Ordering::Equal)
        )
    }
}

/// Rows of the thickness table, and of the dimension table
const THICK_ROWS: usize = 21;
const DIMENSION_ROWS: usize = 19;

/// Shapes read from the same picture: the counters' width at 0.85 of their half height (a plain ellipse of the same
/// size gives 0.149 and 0.141), the drop of the lower edge of the arm of `r` 0.028 from the stem, `x` across its top
const O_SQUARE: f64 = 0.172;
const A_SQUARE: f64 = 0.162;
const R_DROP: f64 = 0.0623;
const X_TOP: f64 = 0.778;

fn cap_height(w: &Word) -> f64 {
    let b = bounds(&w.0[E]);
    b[3] - b[1]
}

/// The thickness across a band of `x`, from its width in two level cuts near `at`; the band is piece `k` of 2
fn band(l: &[Poly], c: f64, at: f64, k: usize) -> f64 {
    let (y0, y1) = ((at - 0.02) * c, (at + 0.02) * c);
    let (lo, hi) = (cut(l, 0, y0), cut(l, 0, y1));
    if lo.len() != 2 || hi.len() != 2 {
        return f64::NAN;
    }
    let slope = (hi[k][0] - lo[k][0]) / (y1 - y0);
    let width = f64::midpoint(hi[k][1] - hi[k][0], lo[k][1] - lo[k][0]);
    width / (1.0 + slope * slope).sqrt()
}

fn rows(w: &Word) -> Vec<Row> {
    let c = cap_height(w);
    let l = |k: usize| w.0[k].as_slice();
    let b: Vec<[f64; 4]> = w.0.iter().map(|l| bounds(l)).collect();
    let mid = |k: usize, lo: usize| f64::midpoint(b[k][lo], b[k][lo + 2]);
    let mut out = Vec::new();
    let mut thick = |name, want, got: f64| {
        out.push(Row {
            name,
            want,
            allowed: THICK,
            got: got / c,
        });
    };
    let bars = b[E][0] + 0.45 * c;
    thick("E stem", 0.291, piece(l(E), 0, 0.31 * c, 1, 0));
    thick("E bottom bar", 0.226, piece(l(E), 1, bars, 3, 0));
    thick("E middle bar", 0.209, piece(l(E), 1, bars, 3, 1));
    thick("E top bar", 0.226, piece(l(E), 1, bars, 3, 2));
    thick("t stem", 0.255, piece(l(T), 0, 0.42 * c, 1, 0));
    thick("r stem", 0.255, piece(l(R), 0, 0.20 * c, 1, 0));
    thick("i stem", 0.255, piece(l(I), 0, 0.40 * c, 1, 0));
    thick("a stem", 0.255, piece(l(A), 0, 0.715 * c, 2, 1));
    thick("o left", 0.261, piece(l(O), 0, mid(O, 1), 2, 0));
    thick("o right", 0.259, piece(l(O), 0, mid(O, 1), 2, 1));
    thick("a left", 0.260, piece(l(A), 0, mid(A, 1), 2, 0));
    thick("o top", 0.195, piece(l(O), 1, mid(O, 0), 2, 1));
    thick("o bottom", 0.191, piece(l(O), 1, mid(O, 0), 2, 0));
    let beside = b[T][2] - 0.02 * c;
    thick("t crossbar", 0.177, piece(l(T), 1, beside, 2, 1));
    thick("x falling, upper", 0.249, band(l(X), c, 0.65, 0));
    thick("x falling, lower", 0.249, band(l(X), c, 0.08, 1));
    thick("x rising, upper", 0.220, band(l(X), c, 0.65, 1));
    thick("x rising, lower", 0.220, band(l(X), c, 0.08, 0));
    // how square a curve is: the width of a counter at 0.85 of its half height, the drop of the arm next to the stem
    let square = |k: usize| {
        let hole = bounds(&l(k)[1..]);
        let (cy, half) = (f64::midpoint(hole[1], hole[3]), (hole[3] - hole[1]) / 2.0);
        let at = |y: f64| {
            cut(&l(k)[1..], 0, y)
                .iter()
                .map(|p| p[1] - p[0])
                .sum::<f64>()
        };
        f64::midpoint(at(cy - 0.85 * half), at(cy + 0.85 * half))
    };
    thick("o counter, squareness", O_SQUARE, square(O));
    thick("a counter, squareness", A_SQUARE, square(A));
    let under = |x: f64| cut(l(R), 1, x).first().map_or(f64::NAN, |p| p[0]);
    let near = b[R][0] + (0.255 + 0.028) * c;
    thick(
        "r arm, drop at the stem",
        R_DROP,
        under(b[R][2] - 0.01 * c) - under(near),
    );

    // a dimension with both ends in the letter moves by two ends, a height over the baseline by one
    let mut size = |name, want, ends: f64, got: f64| {
        out.push(Row {
            name,
            want,
            allowed: ends * END,
            got: got / c,
        });
    };
    size("E top arm", 0.694, 2.0, piece(l(E), 0, 0.90 * c, 1, 0));
    size("E middle arm", 0.610, 2.0, piece(l(E), 0, 0.50 * c, 1, 0));
    size("E bottom arm", 0.715, 2.0, piece(l(E), 0, 0.10 * c, 1, 0));
    size("x-height", 0.733, 1.0, b[X][3]);
    let tops = cut(l(X), 0, b[X][3] - 0.0005 * c);
    let across = tops.last().map_or(f64::NAN, |p| p[1]) - tops.first().map_or(f64::NAN, |p| p[0]);
    size("x across its top", X_TOP, 2.0, across);
    size("t height", 0.885, 1.0, b[T][3]);
    size(
        "t crossbar width",
        0.486,
        2.0,
        piece(l(T), 0, 0.65 * c, 1, 0),
    );
    size("o width", 0.802, 2.0, b[O][2] - b[O][0]);
    size("o over the x-height", 0.019, 1.0, b[O][3] - b[X][3]);
    size("o under the baseline", 0.014, 1.0, -b[O][1]);
    let dot = bounds(&l(I)[1..]);
    size("i dot width", 0.278, 2.0, dot[2] - dot[0]);
    size("i dot height", 0.262, 2.0, dot[3] - dot[1]);
    let gaps = [
        ("gap E x", 0.056),
        ("gap x t", 0.022),
        ("gap t o", 0.067),
        ("gap o r", 0.098),
        ("gap r i", 0.098),
        ("gap i a", 0.094),
    ];
    for (k, (name, want)) in gaps.into_iter().enumerate() {
        size(name, want, 2.0, b[k + 1][0] - b[k][2]);
    }
    size("word width", 4.806, 2.0, b[A][2] - b[E][0]);
    assert_eq!(out.len(), THICK_ROWS + DIMENSION_ROWS, "rows compared");
    out
}

fn off(w: &Word) -> Vec<&'static str> {
    rows(w).iter().filter(|r| r.off()).map(|r| r.name).collect()
}

fn face() -> Word {
    word(&Thickness::FACE)
}

#[test]
fn seven_chars_are_drawn_and_no_other() {
    let drawn: Vec<char> = ('\0'..='\u{ffff}')
        .filter(|&c| outline(c).is_some())
        .collect();
    let mut want = CHARS.to_vec();
    want.sort_unstable();
    assert_eq!(drawn, want);
    for ch in CHARS {
        assert_eq!(outline(ch), outline_with(ch, &Thickness::FACE));
        assert_eq!(outline(ch).expect("drawn").codepoint, ch);
    }
}

#[test]
fn thicknesses_that_close_a_letter_are_refused() {
    let base = Thickness::FACE;
    let refused = [
        Thickness {
            stem: f64::NAN,
            ..base
        },
        Thickness { stem: 0.0, ..base },
        Thickness {
            cap_stem: 0.62,
            ..base
        },
        Thickness {
            cap_bar: 0.40,
            ..base
        },
        Thickness {
            round_side: 0.41,
            ..base
        },
        Thickness {
            round_bar: 0.37,
            ..base
        },
        Thickness {
            crossbar: 0.60,
            ..base
        },
        Thickness {
            falling: 0.80,
            ..base
        },
        Thickness {
            rising: f64::INFINITY,
            ..base
        },
    ];
    for t in refused {
        assert!(
            CHARS.iter().all(|&c| outline_with(c, &t).is_none()),
            "{t:?}"
        );
    }
}

/// G1: the stem of `E` over its height, within what rounding both to the grid can move it
#[test]
fn the_cap_stem_is_the_target_share_of_the_cap_height() {
    let measure = |w: &Word| {
        let c = cap_height(w);
        let share = piece(&w.0[E], 0, 0.31 * c, 1, 0) / c;
        (share, 1.291 / (STEPS * c), c)
    };
    let (share, allowed, c) = measure(&face());
    println!("E stem / C = {share:.6}, C = {c} em, allowed 0.291 +- {allowed:.6}");
    assert!((share - 0.291).abs() <= allowed);
    // 25/89, one lost pixel, is refused; so are the stems of a regular and a bold face
    for wrong in [25.0 / 89.0, 0.112, 0.158] {
        let t = Thickness {
            cap_stem: wrong,
            ..Thickness::FACE
        };
        let (share, allowed, _) = measure(&word(&t));
        println!("refused: {share:.6}");
        assert!((share - 0.291).abs() > allowed);
    }
}

/// G2: every row of the two tables
#[test]
fn every_ratio_is_within_its_tolerance() {
    let w = face();
    let all = rows(&w);
    for r in &all {
        println!(
            "{:<22} want {:.4} got {:.4} error {:+.4} allowed {:.4}",
            r.name,
            r.want,
            r.got,
            r.got - r.want,
            r.allowed
        );
    }
    println!("rows compared: {}", all.len());
    assert_eq!(off(&w), Vec::<&str>::new());
}

#[test]
fn a_lighter_e_is_off_in_the_rows_it_changes() {
    let bars = ["E bottom bar", "E middle bar", "E top bar"];
    for (stem, bar) in [(0.112, 0.099), (0.158, 0.140)] {
        let t = Thickness {
            cap_stem: stem,
            cap_bar: bar,
            cap_middle: bar,
            ..Thickness::FACE
        };
        let o = off(&word(&t));
        println!("stem {stem}: off {o:?}");
        // the level cuts of the arms miss bars this thin, so rows of the second table follow
        assert_eq!(o[0], "E stem");
        assert_eq!(o[1..4], bars);
    }
    let t = Thickness {
        cap_stem: 25.0 / 89.0,
        ..Thickness::FACE
    };
    assert_eq!(off(&word(&t)), ["E stem"]);
}

/// Each thickness moved by 3 % both ways puts a row off
#[test]
fn every_thickness_moved_by_three_percent_is_seen() {
    let args: [(&str, fn(&mut Thickness) -> &mut f64); 9] = [
        ("cap_stem", |t| &mut t.cap_stem),
        ("cap_bar", |t| &mut t.cap_bar),
        ("cap_middle", |t| &mut t.cap_middle),
        ("stem", |t| &mut t.stem),
        ("round_side", |t| &mut t.round_side),
        ("round_bar", |t| &mut t.round_bar),
        ("crossbar", |t| &mut t.crossbar),
        ("falling", |t| &mut t.falling),
        ("rising", |t| &mut t.rising),
    ];
    let mut seen = 0;
    for (name, field) in args {
        for by in [0.97, 1.03] {
            let mut t = Thickness::FACE;
            *field(&mut t) *= by;
            let o = off(&word(&t));
            println!("{name} x {by}: off {o:?}");
            assert!(!o.is_empty(), "{name} x {by} is not seen");
            seen += 1;
        }
    }
    println!("changes refused: {seen}");
    assert_eq!(seen, 18);
}

// ─── evenness and the crossing of x ───────────────────────────────────────

/// Distance from `p` to the nearest edge
fn edge_distance(l: &[Poly], p: P) -> f64 {
    let mut best = f64::MAX;
    for c in l {
        for (k, a) in c.iter().enumerate() {
            let b = c[(k + 1) % c.len()];
            let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
            let u = ((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / (dx * dx + dy * dy);
            let u = u.clamp(0.0, 1.0);
            best = best.min((a[0] + u * dx - p[0]).hypot(a[1] + u * dy - p[1]));
        }
    }
    best
}

/// Diameter of the largest disc inside `x` around its middle, in cap heights, and the discs tried
fn crossing_disc(l: &[Poly], c: f64) -> (f64, usize) {
    let b = bounds(l);
    let mut at = [f64::midpoint(b[0], b[2]), f64::midpoint(b[1], b[3])];
    let (mut best, mut tried) = (0.0, 0);
    let mut reach = 0.08 * c;
    while reach > 1e-6 {
        let centre = at;
        for i in -20..=20 {
            for j in -20..=20 {
                let p = [
                    centre[0] + reach * f64::from(i) / 20.0,
                    centre[1] + reach * f64::from(j) / 20.0,
                ];
                let d = edge_distance(l, p);
                tried += 1;
                if d > best {
                    (best, at) = (d, p);
                }
            }
        }
        reach *= 0.15;
    }
    (2.0 * best / c, tried)
}

const DISC_LIMIT: f64 = 0.3275;

/// G3: the four stems agree to one step of the grid; the crossing of `x` is not clotted
#[test]
fn stems_agree_and_the_crossing_is_open() {
    let stems = |w: &Word| {
        let c = cap_height(w);
        [
            piece(&w.0[T], 0, 0.42 * c, 1, 0),
            piece(&w.0[R], 0, 0.20 * c, 1, 0),
            piece(&w.0[I], 0, 0.40 * c, 1, 0),
            piece(&w.0[A], 0, 0.715 * c, 2, 1),
        ]
        .map(|v| v * STEPS)
    };
    let spread = |s: [f64; 4]| {
        s.iter().copied().fold(f64::MIN, f64::max) - s.iter().copied().fold(f64::MAX, f64::min)
    };
    let w = face();
    let s = stems(&w);
    println!("stems of t r i a in steps: {s:?}");
    assert!(spread(s) <= 1.0);
    // one of the four made 3 % thicker
    let mut uneven = w.clone();
    let thick = Thickness {
        stem: 0.255 * 1.03,
        ..Thickness::FACE
    };
    uneven.0[R] = word(&thick).0.swap_remove(R);
    assert!(spread(stems(&uneven)) > 1.0);

    let c = cap_height(&w);
    let (disc, tried) = crossing_disc(&w.0[X], c);
    println!("disc in the crossing of x: {disc:.4} C of {DISC_LIMIT} ({tried} discs tried)");
    assert!(tried > 0 && disc > 0.249 && disc <= DISC_LIMIT);
    // the four inner corners filled: each moved outward along the line from the middle
    let mut filled = w.0[X].clone();
    let b = bounds(&filled);
    let m = [f64::midpoint(b[0], b[2]), f64::midpoint(b[1], b[3])];
    let mut corners = 0;
    let n = filled[0].len();
    let turn: Vec<f64> = (0..n)
        .map(|k| {
            let (p, q, r) = (
                w.0[X][0][(k + n - 1) % n],
                w.0[X][0][k],
                w.0[X][0][(k + 1) % n],
            );
            (q[0] - p[0]) * (r[1] - q[1]) - (q[1] - p[1]) * (r[0] - q[0])
        })
        .collect();
    for (q, turn) in filled[0].iter_mut().zip(turn) {
        // a clockwise contour turns left only at an inner corner
        if turn > 0.0 {
            let len = (q[0] - m[0]).hypot(q[1] - m[1]);
            q[0] += (q[0] - m[0]) / len * 0.03 * c;
            q[1] += (q[1] - m[1]) / len * 0.03 * c;
            corners += 1;
        }
    }
    assert_eq!(corners, 4);
    let (clotted, _) = crossing_disc(&filled, c);
    println!("inner corners filled: {clotted:.4} C");
    assert!(clotted > DISC_LIMIT);
}

/// G3, the other wrong sides: bands of one thickness, and an `E` whose bars are as thick as its stem
#[test]
fn even_bands_and_even_bars_are_refused() {
    let even = Thickness {
        rising: 0.249,
        ..Thickness::FACE
    };
    let o = off(&word(&even));
    println!("even x: off {o:?}");
    assert_eq!(o, ["x rising, upper", "x rising, lower"]);
    let slab = Thickness {
        cap_bar: 0.291,
        cap_middle: 0.291,
        ..Thickness::FACE
    };
    let o = off(&word(&slab));
    println!("even E: off {o:?}");
    assert_eq!(o, ["E bottom bar", "E middle bar", "E top bar"]);
}

// ─── the contours ─────────────────────────────────────────────────────────

fn integers(l: &[Poly]) -> Vec<IntPoly> {
    let step = |v: f64| {
        let s = v * STEPS;
        assert!(s == s.round() && s.abs() < 1e6, "{v} is not on the grid");
        s as i64
    };
    l.iter()
        .map(|c| c.iter().map(|p| [step(p[0]), step(p[1])]).collect())
        .collect()
}

fn orient(a: [i64; 2], b: [i64; 2], c: [i64; 2]) -> i64 {
    ((b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])).signum()
}

/// `p` on the segment `ab`, ends included
fn on(a: [i64; 2], b: [i64; 2], p: [i64; 2]) -> bool {
    orient(a, b, p) == 0 && (0..2).all(|k| a[k].min(b[k]) <= p[k] && p[k] <= a[k].max(b[k]))
}

/// The segments share a point
fn meet(a: [i64; 2], b: [i64; 2], c: [i64; 2], d: [i64; 2]) -> bool {
    on(a, b, c)
        || on(a, b, d)
        || on(c, d, a)
        || on(c, d, b)
        || (orient(a, b, c) * orient(a, b, d) < 0 && orient(c, d, a) * orient(c, d, b) < 0)
}

/// (pairs of edges that touch or cross without being neighbours, pairs compared); neighbours may share their
/// common end and nothing else
fn crossings(l: &[IntPoly]) -> (usize, usize) {
    let edges: Vec<(usize, usize, [i64; 2], [i64; 2])> = l
        .iter()
        .enumerate()
        .flat_map(|(c, p)| (0..p.len()).map(move |k| (c, k, p[k], p[(k + 1) % p.len()])))
        .collect();
    let (mut bad, mut compared) = (0, 0);
    for (n, &(c0, k0, a, b)) in edges.iter().enumerate() {
        bad += usize::from(a == b);
        for &(c1, k1, c, d) in &edges[n + 1..] {
            compared += 1;
            let len = l[c0].len();
            let hit = if c0 == c1 && (k0 + 1) % len == k1 {
                on(a, b, d) || on(c, d, a)
            } else if c0 == c1 && (k1 + 1) % len == k0 {
                on(c, d, b) || on(a, b, c)
            } else {
                meet(a, b, c, d)
            };
            bad += usize::from(hit);
        }
    }
    (bad, compared)
}

/// The winding number and the number of edges to the right of a point given in half steps with an odd `y`
/// (so no corner is level with it)
fn winding(l: &[IntPoly], p: [i64; 2]) -> (i64, usize) {
    let (mut w, mut n) = (0, 0);
    for c in l {
        for (k, a) in c.iter().enumerate() {
            let b = c[(k + 1) % c.len()];
            let (a, b) = ([2 * a[0], 2 * a[1]], [2 * b[0], 2 * b[1]]);
            if (a[1] < p[1]) != (b[1] < p[1]) {
                let side = orient(a, b, p);
                let up = a[1] < b[1];
                if (up && side > 0) || (!up && side < 0) {
                    w += if up { 1 } else { -1 };
                    n += 1;
                }
            }
        }
    }
    (w, n)
}

const GRID: i64 = 120;

/// What is wrong with the contours of one letter, and the samples and pairs of edges read
fn faults(l: &[IntPoly]) -> (Vec<String>, usize, usize) {
    let mut out = Vec::new();
    let (bad, pairs) = crossings(l);
    if bad > 0 {
        out.push(format!("{bad} crossings"));
    }
    let x = l.iter().flatten().map(|p| 2 * p[0]);
    let y = l.iter().flatten().map(|p| 2 * p[1]);
    let (x0, x1) = (
        x.clone().min().expect("points") - 40,
        x.max().expect("points") + 40,
    );
    let (y0, y1) = (
        y.clone().min().expect("points") - 40,
        y.max().expect("points") + 40,
    );
    let (mut samples, mut inside, mut unlike, mut outside_01) = (0, 0, 0, 0);
    // an outer contour is clockwise, so its inside counts -1 here: 0 or 1 clockwise turns
    for i in 0..GRID {
        for j in 0..GRID {
            let p = [
                (x0 + (x1 - x0) * i / (GRID - 1)) | 1,
                (y0 + (y1 - y0) * j / (GRID - 1)) | 1,
            ];
            let (w, n) = winding(l, p);
            samples += 1;
            inside += usize::from(w != 0);
            unlike += usize::from((w != 0) != (n % 2 == 1));
            outside_01 += usize::from(!(-1..=0).contains(&w));
        }
    }
    assert!(inside > 0, "no sample is inside");
    if unlike > 0 {
        out.push(format!("{unlike} samples where the two rules differ"));
    }
    if outside_01 > 0 {
        out.push(format!(
            "{outside_01} samples with a winding number other than 0 and 1"
        ));
    }
    let area = |c: &IntPoly| -> i64 {
        (0..c.len())
            .map(|k| {
                let (a, b) = (c[k], c[(k + 1) % c.len()]);
                a[0] * b[1] - a[1] * b[0]
            })
            .sum()
    };
    for (k, c) in l.iter().enumerate() {
        let others: Vec<IntPoly> = l
            .iter()
            .enumerate()
            .filter(|&(j, _)| j != k)
            .map(|(_, c)| c.clone())
            .collect();
        let hole = winding(&others, [2 * c[0][0], 2 * c[0][1] + 1]).1 % 2 == 1;
        if (area(c) > 0) != hole {
            out.push(format!("contour {k} runs the wrong way"));
        }
    }
    (out, samples, pairs)
}

fn ints(l: &[Poly]) -> Vec<IntPoly> {
    integers(l)
}

fn rect(x0: i64, y0: i64, x1: i64, y1: i64) -> IntPoly {
    vec![[x0, y0], [x0, y1], [x1, y1], [x1, y0]]
}

/// G4: no contour touches itself or another, holes run against their outside, both fill rules agree
#[test]
fn contours_are_simple_apart_and_wound_one_way() {
    let (mut samples, mut pairs, mut holes) = (0, 0, 0);
    for (ch, l) in CHARS.iter().zip(&face().0) {
        let (f, s, p) = faults(&ints(l));
        println!(
            "{ch}: contours {}, samples {s}, pairs of edges {p}, faults {f:?}",
            l.len()
        );
        assert!(s > 10_000 && p > 0);
        assert_eq!(f, Vec::<String>::new(), "{ch}");
        samples += s;
        pairs += p;
        holes += usize::from("oa".contains(*ch));
    }
    println!("samples {samples}, pairs of edges {pairs}, holes {holes}");
}

#[test]
fn overlaps_and_turned_holes_are_refused() {
    let overlapped = vec![
        rect(0, 0, 894, 3072),
        rect(0, 0, 2196, 694),
        rect(0, 1215, 1874, 1857),
        rect(0, 2378, 2132, 3072),
    ];
    let mut hole = rect(4000, 0, 5000, 1000);
    hole.reverse();
    let outside = vec![rect(0, 0, 3000, 3000), hole];
    let mut turned = ints(&face().0[O]);
    turned[1].reverse();
    let mut touching = vec![rect(0, 0, 1000, 1000), rect(1000, 0, 2000, 1000)];
    let bow = vec![vec![[0, 0], [1000, 1000], [1000, 0], [0, 1000]]];
    for (name, l) in [
        ("overlapped E", &overlapped),
        ("reversed hole outside", &outside),
        ("o with its hole turned", &turned),
        ("two boxes sharing a side", &touching),
        ("bow tie", &bow),
    ] {
        let (f, ..) = faults(l);
        println!("{name}: {f:?}");
        assert!(!f.is_empty(), "{name} passes");
    }
    touching[1] = rect(1001, 0, 2000, 1000);
    assert!(faults(&touching).0.is_empty());
}

/// (gaps that are not open, neighbours whose edges touch or cross, gaps, pairs of edges)
fn neighbours(w: &Word) -> (usize, usize, usize, usize) {
    let (mut closed, mut hit, mut gaps, mut pairs) = (0, 0, 0, 0);
    for p in w.0.windows(2) {
        gaps += 1;
        closed += usize::from(bounds(&p[1])[0] <= bounds(&p[0])[2]);
        let (l, r) = (ints(&p[0]), ints(&p[1]));
        let edges = |l: &[IntPoly]| -> Vec<[[i64; 2]; 2]> {
            l.iter()
                .flat_map(|c| (0..c.len()).map(|k| [c[k], c[(k + 1) % c.len()]]))
                .collect()
        };
        let mut any = false;
        for a in edges(&l) {
            for b in edges(&r) {
                pairs += 1;
                any |= meet(a[0], a[1], b[0], b[1]);
            }
        }
        hit += usize::from(any);
    }
    (closed, hit, gaps, pairs)
}

/// G4b: set as a word, the letters stay apart
#[test]
fn the_letters_of_the_word_stay_apart() {
    let w = face();
    let (closed, hit, gaps, pairs) = neighbours(&w);
    println!("gaps {gaps}, closed {closed}, neighbours touching {hit}, pairs of edges {pairs}");
    assert_eq!((closed, hit, gaps), (0, 0, 6));
    assert!(pairs > 0);
    let mut moved = w;
    // the widest point of `o` stands at a height where the stem of `r` is straight, so without the gap they touch
    let gap = bounds(&moved.0[R])[0] - bounds(&moved.0[O])[2];
    for p in moved.0[R].iter_mut().flatten() {
        p[0] -= gap;
    }
    let (closed, hit, ..) = neighbours(&moved);
    println!("r moved left by its gap: closed {closed}, neighbours touching {hit}");
    assert!(closed == 1 && hit == 1);
}

/// G4c: `o` is taller than `x` at both ends
#[test]
fn o_rises_over_x_and_falls_under_it() {
    let over = |o: &[Poly], x: &[Poly]| {
        let (o, x) = (bounds(o), bounds(x));
        [o[3] - x[3], x[1] - o[1]].map(|v| v * STEPS)
    };
    let w = face();
    let v = over(&w.0[O], &w.0[X]);
    println!("o over x: top {} steps, bottom {} steps", v[0], v[1]);
    assert!(v.iter().all(|&v| v > 0.0));
    let (b, x) = (bounds(&w.0[O]), bounds(&w.0[X]));
    let mut level = w.0[O].clone();
    for p in level.iter_mut().flatten() {
        p[1] = x[1] + (p[1] - b[1]) / (b[3] - b[1]) * (x[3] - x[1]);
    }
    let v = over(&level, &w.0[X]);
    println!("o as tall as x: top {} steps, bottom {} steps", v[0], v[1]);
    assert!(v.iter().any(|&v| v <= 0.0));
}

// ─── arithmetic, arcs and size ────────────────────────────────────────────

/// Calls the platform's math library or the standard float functions could answer differently
const BANNED: [&str; 19] = [
    "sin", "cos", "tan", "sin_cos", "asin", "acos", "atan", "atan2", "sinh", "cosh", "tanh",
    "sqrt", "cbrt", "hypot", "powf", "powi", "exp", "ln", "mul_add",
];

/// The banned calls (`.name(` or `::name(`) of the code of `src`, and the lines read
fn banned_calls(src: &str) -> (Vec<String>, usize) {
    let (mut out, mut lines) = (Vec::new(), 0);
    for line in src.lines() {
        let code = line.split("//").next().unwrap_or("");
        lines += usize::from(!code.trim().is_empty());
        for name in BANNED {
            for call in [format!(".{name}("), format!("::{name}(")] {
                if code.contains(&call) {
                    out.push(call);
                }
            }
        }
    }
    (out, lines)
}

/// G6, the static half: square roots come from `alice_det_math` and nothing else is called
#[test]
fn the_face_calls_no_platform_math() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/outline/heavy.rs");
    let src = std::fs::read_to_string(path).expect("src/outline/heavy.rs");
    let (found, lines) = banned_calls(&src);
    println!("lines of code read: {lines}, banned calls {found:?}");
    assert!(lines > 100);
    assert_eq!(found, Vec::<String>::new());
    for wrong in ["let a = x.sin();", "let a = f64::sqrt(x);", "x.powf(2.0)"] {
        assert_eq!(banned_calls(wrong).0.len(), 1, "{wrong}");
    }
}

/// SHA-256 of the seven letters' points and advances, and the points hashed
fn digest(t: &Thickness) -> (String, usize) {
    use sha2::{Digest, Sha256};
    use std::fmt::Write;
    let (mut h, mut points) = (Sha256::new(), 0);
    for ch in CHARS {
        let g = outline_with(ch, t).expect("drawn");
        h.update(u32::from(ch).to_le_bytes());
        for c in &g.contours {
            h.update(u32::try_from(c.len()).expect("fits").to_le_bytes());
            for v in c.iter().flatten() {
                h.update(v.to_le_bytes());
            }
            points += c.len();
        }
        h.update(g.advance.to_le_bytes());
    }
    let hex = h.finalize().iter().fold(String::new(), |mut s, b| {
        write!(s, "{b:02x}").expect("writes");
        s
    });
    (hex, points)
}

/// G6, the other half: the digest to compare between platforms, and that it sees a small change
#[test]
fn the_digest_of_the_points_sees_a_change() {
    let (face, points) = digest(&Thickness::FACE);
    println!("points hashed: {points}, sha256 {face}");
    assert_eq!(points, 417);
    let wider = Thickness {
        stem: 0.256,
        ..Thickness::FACE
    };
    assert_ne!(digest(&wider).0, face);
}

/// The largest gap between a chord and the arc it stands for, in cap heights, and the chords measured
///
/// An arc is a run of corners that turn by less than 15 degrees. The sagitta of a chord of length `s` between
/// tangents that differ by `d` is `s / 2 * tan(d / 4)`; a corner's turn is the mean of the two chords' `d`, so the
/// larger of the turns at a chord's ends stands for its `d`.
fn sagitta(l: &[Poly], c: f64) -> (f64, usize) {
    let (mut worst, mut chords): (f64, usize) = (0.0, 0);
    for p in l {
        let n = p.len();
        let turn: Vec<f64> = (0..n)
            .map(|k| {
                let (a, b, d) = (p[(k + n - 1) % n], p[k], p[(k + 1) % n]);
                let (u, v) = ([b[0] - a[0], b[1] - a[1]], [d[0] - b[0], d[1] - b[1]]);
                (u[0] * v[1] - u[1] * v[0])
                    .atan2(u[0] * v[0] + u[1] * v[1])
                    .abs()
            })
            .collect();
        for k in 0..n {
            let (a, b) = (p[k], p[(k + 1) % n]);
            let ends = [turn[k], turn[(k + 1) % n]];
            if ends.iter().all(|&t| t < 15f64.to_radians()) {
                let d = ends[0].max(ends[1]);
                chords += 1;
                worst = worst.max((b[0] - a[0]).hypot(b[1] - a[1]) / 2.0 * (d / 4.0).tan() / c);
            }
        }
    }
    (worst, chords)
}

/// 0.25 pixel at a cap height of 270 pixels
const ARC_LIMIT: f64 = 0.25 / 270.0;

/// G7: the arcs look round at the largest size, within the shader's block for one glyph
#[test]
fn arcs_are_round_at_the_largest_size() {
    let w = face();
    let c = cap_height(&w);
    let (mut total, mut chords) = (0, 0);
    for (ch, l) in CHARS.iter().zip(&w.0) {
        let points: usize = l.iter().map(Vec::len).sum();
        let (s, n) = sagitta(l, c);
        println!(
            "{ch}: points {points}, contours {}, chords of arcs {n}, sagitta {s:.6} C",
            l.len()
        );
        assert!(points <= 256 && l.len() <= 16);
        assert!(s <= ARC_LIMIT, "{ch}");
        assert_eq!(n > 0, !"Ex".contains(*ch), "{ch}");
        total += points;
        chords += n;
    }
    println!("points {total}, chords {chords}, limit {ARC_LIMIT:.6} C");
    // every other point of o: twice the chord, four times the sagitta
    let coarse: Letter = w.0[O]
        .iter()
        .map(|p| p.iter().copied().step_by(2).collect())
        .collect();
    let (s, _) = sagitta(&coarse, c);
    println!("o with half its points: {s:.6} C");
    assert!(s > ARC_LIMIT);
}
