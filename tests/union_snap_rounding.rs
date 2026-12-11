//! outline::union on random line glyphs: snap rounding keeps the output a set of pieces that meet only at the ends
//! they share, every grid point with as many pieces going out as coming in, and every point away from the edges
//! inside exactly when it was inside before.
//!
//! oracle: checks written here, independent of the union's own code: exact integer segment intersection (proper
//! crossings, touches and overlaps), in/out degree per vertex, the non-zero winding of half-integer sample points by
//! integer orientation, and the filled area of the input by the coverage reference (`outline::coverage_ref`).
//! The random glyphs (xorshift, fixed seed) are the ones an earlier version of the union failed on: 70 outputs
//! with crossings among 12895 and 157 boundaries that did not close among 20000.
#![cfg(feature = "coverage-reference")]

use alice_font::outline::coverage_ref::{coverage_image, RefSegment};
use alice_font::outline::curves::{CurveGlyph, CurveSegment};
use alice_font::outline::union::{union_nonzero, UnionError};

type Seg = ([i32; 2], [i32; 2]);

fn orient(o: [i32; 2], a: [i32; 2], b: [i32; 2]) -> i64 {
    i64::from(a[0] - o[0]) * i64::from(b[1] - o[1])
        - i64::from(a[1] - o[1]) * i64::from(b[0] - o[0])
}

fn on_segment(p: [i32; 2], (a, b): Seg) -> bool {
    orient(a, b, p) == 0
        && p[0] >= a[0].min(b[0])
        && p[0] <= a[0].max(b[0])
        && p[1] >= a[1].min(b[1])
        && p[1] <= a[1].max(b[1])
}

/// Whether two segments meet anywhere other than at an end both have (a proper crossing, an end of one on the other
/// away from a shared end, or a stretch in common)
fn meet_off_shared_end(p: Seg, q: Seg) -> bool {
    let (a, b) = p;
    let (c, d) = q;
    let (o1, o2) = (orient(a, b, c).signum(), orient(a, b, d).signum());
    let (o3, o4) = (orient(c, d, a).signum(), orient(c, d, b).signum());
    if o1 * o2 < 0 && o3 * o4 < 0 {
        return true;
    }
    let shared = |x: [i32; 2]| (x == a || x == b) && (x == c || x == d);
    if o1 == 0 && o2 == 0 {
        // on one line: a stretch in common unless they touch at one shared end only
        let ax = usize::from((b[0] - a[0]).abs() < (b[1] - a[1]).abs());
        let (lo, hi) = (a[ax].min(b[ax]), a[ax].max(b[ax]));
        let (lo2, hi2) = (c[ax].min(d[ax]), c[ax].max(d[ax]));
        if lo.max(lo2) < hi.min(hi2) {
            return true;
        }
    }
    [c, d].into_iter().any(|x| on_segment(x, p) && !shared(x))
        || [a, b].into_iter().any(|x| on_segment(x, q) && !shared(x))
}

fn segs_of(g: &CurveGlyph) -> Vec<Seg> {
    g.contours()
        .iter()
        .flatten()
        .map(|s| match *s {
            CurveSegment::Line(a, b) => (a, b),
            CurveSegment::Quad(a, _, b) => (a, b),
        })
        .collect()
}

/// The non-zero winding at the half-integer point `(px + 1/2, py + 1/2)`, in doubled integer coordinates (the
/// point's are odd, every vertex's even, so the ray toward +x never meets a vertex)
fn winding_half(segs: &[Seg], px: i32, py: i32) -> i32 {
    let p = [2 * px + 1, 2 * py + 1];
    let mut w = 0;
    for &(a, b) in segs {
        let (a, b) = ([2 * a[0], 2 * a[1]], [2 * b[0], 2 * b[1]]);
        if (a[1] < p[1]) != (b[1] < p[1]) {
            let o = orient(a, b, p);
            if a[1] < b[1] && o > 0 {
                w += 1;
            } else if a[1] > b[1] && o < 0 {
                w -= 1;
            }
        }
    }
    w
}

/// Whether the half-integer point is farther than one grid step from the segment (exact: doubled coordinates,
/// squared distances)
fn far_from(px: i32, py: i32, (a, b): Seg) -> bool {
    let p = [i64::from(2 * px + 1), i64::from(2 * py + 1)];
    let (a, b) = (
        [i64::from(2 * a[0]), i64::from(2 * a[1])],
        [i64::from(2 * b[0]), i64::from(2 * b[1])],
    );
    let d = [b[0] - a[0], b[1] - a[1]];
    let e = [p[0] - a[0], p[1] - a[1]];
    let l2 = d[0] * d[0] + d[1] * d[1];
    let dot = e[0] * d[0] + e[1] * d[1];
    // one step is 2 in doubled units: farther than 2 means a squared distance above 4
    if dot <= 0 || dot >= l2 {
        let q = if dot <= 0 { a } else { b };
        let (x, y) = (p[0] - q[0], p[1] - q[1]);
        return x * x + y * y > 4;
    }
    let cr = i128::from(e[0] * d[1] - e[1] * d[0]);
    cr * cr > 4 * i128::from(l2)
}

/// The random glyphs: 2 to 4 triangles with integer corners in a square of side 6 to 65
fn random_glyphs(n: usize) -> Vec<Vec<Vec<CurveSegment>>> {
    let mut st: u64 = 0x9e37_79b9_7f4a_7c15;
    let mut rnd = |n: i32| {
        st ^= st << 13;
        st ^= st >> 7;
        st ^= st << 17;
        i32::try_from(st % u64::try_from(n).unwrap()).unwrap()
    };
    let mut out = Vec::new();
    for _ in 0..n {
        let range = 6 + rnd(60);
        let mut contours = Vec::new();
        for _ in 0..(2 + rnd(3)) {
            let p: Vec<[i32; 2]> = (0..3).map(|_| [rnd(range), rnd(range)]).collect();
            if orient(p[0], p[1], p[2]) == 0 {
                continue;
            }
            contours.push(vec![
                CurveSegment::Line(p[0], p[1]),
                CurveSegment::Line(p[1], p[2]),
                CurveSegment::Line(p[2], p[0]),
            ]);
        }
        if !contours.is_empty() {
            out.push(contours);
        }
    }
    out
}

#[test]
fn random_line_glyphs_meet_only_at_shared_ends_and_close() {
    let (mut ok, mut crossed, mut unbalanced) = (0usize, 0usize, 0usize);
    let (mut refused_crossed, mut refused_open) = (0usize, 0usize);
    let mut first = String::new();
    let glyphs = random_glyphs(20000);
    for contours in &glyphs {
        let g = CurveGlyph::new('x', contours.clone(), 10).unwrap();
        let u = match union_nonzero(&g) {
            Ok(u) => u,
            Err(UnionError::RoundingCrossed { .. }) => {
                refused_crossed += 1;
                continue;
            }
            Err(UnionError::OpenBoundary { .. }) => {
                refused_open += 1;
                continue;
            }
            Err(e @ (UnionError::CurvesOverlap { .. } | UnionError::TooComplex { .. })) => {
                unreachable!("line glyphs are cut exactly: {e}")
            }
        };
        ok += 1;
        let s = segs_of(&u);
        let bad = (0..s.len()).any(|i| (i + 1..s.len()).any(|j| meet_off_shared_end(s[i], s[j])));
        if bad {
            crossed += 1;
            if first.is_empty() {
                first = format!("input {contours:?}\noutput {:?}", u.contours());
            }
        }
        let mut pts: Vec<[i32; 2]> = s.iter().flat_map(|&(a, b)| [a, b]).collect();
        pts.sort_unstable();
        pts.dedup();
        if pts.iter().any(|&p| {
            s.iter().filter(|x| x.0 == p).count() != s.iter().filter(|x| x.1 == p).count()
        }) {
            unbalanced += 1;
        }
    }
    println!(
        "random line glyphs {}: ok {ok}, crossed {crossed}/{ok}, unbalanced {unbalanced}/{ok}, refused (crossed \
         {refused_crossed}, open {refused_open})",
        glyphs.len()
    );
    assert!(glyphs.len() >= 19900, "{} glyphs", glyphs.len());
    assert_eq!(crossed, 0, "{first}");
    assert_eq!(unbalanced, 0);
    // lines are snap rounded exactly: no refusal at all
    assert_eq!((refused_crossed, refused_open), (0, 0));
    assert_eq!(ok, glyphs.len());
}

#[test]
fn random_line_glyphs_keep_inside_and_outside_and_their_area() {
    // every 10th random glyph: each half-integer point of the box farther than a step from every input and output
    // edge has the same inside/outside (non-zero) before and after; the output's area is the input's filled area
    // (by the coverage reference, one pixel per grid step) within half a diagonal step times the input's perimeter
    let (mut samples, mut mismatches, mut compared) = (0usize, 0usize, 0usize);
    for contours in random_glyphs(20000).iter().step_by(10) {
        let g = CurveGlyph::new('x', contours.clone(), 10).unwrap();
        let u = union_nonzero(&g).unwrap();
        let (si, so) = (segs_of(&g), segs_of(&u));
        let hi = si
            .iter()
            .flat_map(|&(a, b)| [a[0], a[1], b[0], b[1]])
            .max()
            .unwrap();
        for px in -1..=hi {
            for py in -1..=hi {
                if !si.iter().chain(&so).all(|&e| far_from(px, py, e)) {
                    continue;
                }
                samples += 1;
                if (winding_half(&si, px, py) != 0) != (winding_half(&so, px, py) != 0) {
                    mismatches += 1;
                }
            }
        }
        let size = u32::try_from(hi + 2).unwrap();
        let reference: Vec<Vec<RefSegment>> = g
            .contours()
            .iter()
            .map(|c| {
                c.iter()
                    .map(|s| match *s {
                        CurveSegment::Line(a, b) => RefSegment::Line(
                            [f64::from(a[0]), f64::from(a[1])],
                            [f64::from(b[0]), f64::from(b[1])],
                        ),
                        CurveSegment::Quad(..) => unreachable!("line glyphs"),
                    })
                    .collect()
            })
            .collect();
        let filled: f64 = coverage_image(&reference, size, size, 1).iter().sum();
        let twice: i64 = so
            .iter()
            .map(|&(a, b)| i64::from(a[0]) * i64::from(b[1]) - i64::from(b[0]) * i64::from(a[1]))
            .sum();
        #[allow(
            clippy::cast_precision_loss,
            reason = "areas of glyphs of side < 66, exact in f64"
        )]
        let area = twice as f64 / 2.0;
        let perimeter: f64 = si
            .iter()
            .map(|&(a, b)| f64::from(a[0] - b[0]).hypot(f64::from(a[1] - b[1])))
            .sum();
        let bound = core::f64::consts::FRAC_1_SQRT_2 * perimeter + 1e-6;
        assert!(
            (filled - area).abs() <= bound,
            "{contours:?}: filled {filled}, output {area}, bound {bound}"
        );
        compared += 1;
    }
    println!("inside/outside: {mismatches}/{samples} samples differ over {compared} glyphs");
    assert!(
        samples > 10_000 && compared >= 1990,
        "{samples} samples, {compared} glyphs"
    );
    assert_eq!(mismatches, 0);
}
