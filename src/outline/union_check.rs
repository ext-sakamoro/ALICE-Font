//! The postcondition of [`super::union::union_nonzero`], checked on its output with integer arithmetic only.
//!
//! The union's rounding is proven not to create crossings for lines (snap rounding); for quadratics it is not, so
//! every output is checked here, by code that shares no function with the rounding:
//!
//! - **P1, interiors apart**: no two links meet except at an end both have (by their parameters 0 and 1, the same
//!   grid point), touching included. Two lines by an exact segment test. A pair with a quadratic is halved (de
//!   Casteljau at 1/2, the coordinates multiplied by 4 per level so they stay integers) until the control triangles
//!   are strictly separated by an edge's line (exact orientation signs); at an end both share, the two pieces'
//!   triangles both touch it, so there the cones the triangles span from that point must be strictly apart. The
//!   check is sound, not complete: a pair it cannot separate within [`MAX_DEPTH`] levels, a degenerate triangle, a
//!   quadratic that is not monotone, an overflow, all fail (a failing link is redrawn as lines, so a false failure
//!   costs output size, never correctness).
//! - **P2, right side empty**: with P1 holding, the winding of the output just right of each link is 0. A ray is
//!   cast from the link's middle along the axis that leaves it to its right, and the crossings of the other links
//!   with it are counted (half-open in the coordinate across the ray, so a ray through a vertex counts it once). A
//!   monotone quadratic crosses an axis line at most once; whether that crossing lies beyond the ray's start is
//!   decided inside its control triangle by the sign of its implicit form `b1^2 - 4 b0 b2` (the barycentric
//!   coordinates of the point, as integer areas) and outside it by the triangle's edges.
//!
//! Every pair test and every halving draws one unit from the caller's budget.
//!
//! Arithmetic: `i128`, every product checked; an overflow fails the link (fail closed).
//!
//! Author: Moroya Sakamoto

extern crate alloc;
use alloc::vec::Vec;

use super::curves::CurveSegment;

/// The deepest halving of a pair: coordinates start below 2^18 (grid steps doubled) and gain 2 bits a level, and
/// orientation products of two coordinates must stay below 2^127, so 18 + 2 * 22 = 62 bits leaves room
pub const MAX_DEPTH: u32 = 22;

type P = [i128; 2];

/// A link as three points (a line's middle point as its control), doubled so the middle is an integer
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Link {
    a: P,
    c: P,
    b: P,
    line: bool,
}

impl Link {
    fn of(s: &CurveSegment) -> Self {
        let d = |p: [i32; 2]| [2 * i128::from(p[0]), 2 * i128::from(p[1])];
        match *s {
            CurveSegment::Line(a, b) => Self {
                a: d(a),
                c: [
                    i128::from(a[0]) + i128::from(b[0]),
                    i128::from(a[1]) + i128::from(b[1]),
                ],
                b: d(b),
                line: true,
            },
            CurveSegment::Quad(a, c, b) => Self {
                a: d(a),
                c: d(c),
                b: d(b),
                line: false,
            },
        }
    }
}

/// `(u - o) x (v - o)`, `None` on overflow
fn orient(o: P, u: P, v: P) -> Option<i128> {
    let (ux, uy) = (u[0].checked_sub(o[0])?, u[1].checked_sub(o[1])?);
    let (vx, vy) = (v[0].checked_sub(o[0])?, v[1].checked_sub(o[1])?);
    ux.checked_mul(vy)?.checked_sub(uy.checked_mul(vx)?)
}

fn sign(v: i128) -> i128 {
    v.signum()
}

/// Whether a quadratic's control lies in the box of its ends (monotone in x and y)
fn monotone(l: &Link) -> bool {
    let within = |k: usize| l.c[k] >= l.a[k].min(l.b[k]) && l.c[k] <= l.a[k].max(l.b[k]);
    within(0) && within(1)
}

/// The two halves of a quadratic (de Casteljau at 1/2), coordinates multiplied by 4
fn halves(t: [P; 3]) -> Option<[[P; 3]; 2]> {
    let [a, c, b] = t;
    let m = |k: usize| -> Option<[i128; 5]> {
        // 4a, 2(a + c), a + 2c + b, 2(c + b), 4b
        Some([
            a[k].checked_mul(4)?,
            a[k].checked_add(c[k])?.checked_mul(2)?,
            a[k].checked_add(c[k].checked_mul(2)?)?.checked_add(b[k])?,
            c[k].checked_add(b[k])?.checked_mul(2)?,
            b[k].checked_mul(4)?,
        ])
    };
    let (x, y) = (m(0)?, m(1)?);
    let p = |i: usize| [x[i], y[i]];
    Some([[p(0), p(1), p(2)], [p(2), p(3), p(4)]])
}

/// Whether a triangle (possibly a segment) has three points not on one line
fn proper(t: [P; 3]) -> Option<bool> {
    Some(orient(t[0], t[1], t[2])? != 0)
}

/// Whether the convex hulls of two point sets are strictly apart along the normal of one of the edges of `t`:
/// every point of `u` strictly on the side of the edge away from `t`'s third point (or, for a segment `t`, every
/// point of `u` strictly on one side of its line)
fn apart_by_edges(t: [P; 3], u: [P; 3]) -> Option<bool> {
    for (i, j, k) in [(0, 1, 2), (1, 2, 0), (2, 0, 1)] {
        if t[i] == t[j] {
            continue;
        }
        let inner = sign(orient(t[i], t[j], t[k])?);
        let mut side = 0;
        let mut ok = true;
        for p in u {
            let s = sign(orient(t[i], t[j], p)?);
            if s == 0 || (inner != 0 && s == inner) {
                ok = false;
                break;
            }
            if side == 0 {
                side = s;
            } else if s != side {
                ok = false;
                break;
            }
        }
        if ok {
            return Some(true);
        }
    }
    Some(false)
}

/// Whether two triangles' hulls are strictly apart (separating axis over both triangles' edges)
fn apart(t: [P; 3], u: [P; 3]) -> Option<bool> {
    Some(apart_by_edges(t, u)? || apart_by_edges(u, t)?)
}

/// Whether the cones from the shared point `o` spanned by `t`'s and `u`'s other points are strictly apart (each
/// cone is the angle a triangle has at `o`; both triangles have `o` as a corner)
fn cones_apart(o: P, t: [P; 2], u: [P; 2]) -> Option<bool> {
    // a cone (angle below a half turn at o) lies in the closed half-plane of the line through o along either of its
    // rays, on the side of its other ray; the other cone is apart when each of its points is strictly on the far
    // side of that line, or on the line pointing the opposite way from the ray (the continuation of a smooth curve
    // through o)
    let dot = |a: P, b: P| -> Option<i128> {
        a[0].checked_sub(o[0])?
            .checked_mul(b[0].checked_sub(o[0])?)?
            .checked_add(
                a[1].checked_sub(o[1])?
                    .checked_mul(b[1].checked_sub(o[1])?)?,
            )
    };
    for (r, w) in [(t, u), (u, t)] {
        for (ray, other) in [(r[0], r[1]), (r[1], r[0])] {
            if ray == o {
                continue;
            }
            let inner = sign(orient(o, ray, other)?);
            let mut side = 0;
            let mut ok = true;
            for p in w {
                if p == o {
                    ok = false;
                    break;
                }
                let s = sign(orient(o, ray, p)?);
                if s == 0 {
                    if dot(ray, p)? >= 0 {
                        ok = false;
                        break;
                    }
                    continue;
                }
                if (inner != 0 && s == inner) || (side != 0 && s != side) {
                    ok = false;
                    break;
                }
                side = s;
            }
            if ok {
                return Some(true);
            }
        }
    }
    Some(false)
}

/// P1 for two quadratics (or a quadratic and a line): `Some(true)` when apart except at ends both have. `te` and
/// `ue` say which of each piece's two ends (index 0 and 2) is an end of the original link: a point both pieces have
/// is allowed only when it is an original end of both (judged by parameter, not by where halving puts a cut)
fn curves_apart(
    t: [P; 3],
    u: [P; 3],
    te: [bool; 2],
    ue: [bool; 2],
    depth: u32,
    budget: &mut u64,
) -> Option<bool> {
    if *budget == 0 {
        return None;
    }
    *budget -= 1;
    let mut shared = Vec::new();
    for (i, ti) in [(0, te[0]), (2, te[1])] {
        for (j, uj) in [(0, ue[0]), (2, ue[1])] {
            if t[i] == u[j] {
                if !(ti && uj) {
                    // a cut point of one lies on the other's end: the curves meet inside a link
                    return Some(false);
                }
                shared.push((i, j));
            }
        }
    }
    if shared.is_empty() {
        if apart(t, u)? {
            return Some(true);
        }
    } else if shared.len() == 1 {
        let (i, j) = shared[0];
        if cones_apart(t[i], [t[1], t[2 - i]], [u[1], u[2 - j]])? {
            return Some(true);
        }
    }
    if depth >= MAX_DEPTH {
        return Some(false);
    }
    // halve both: the first half keeps the start's flag, the second the end's, the cut is no original end
    let [t0, t1] = halves(t)?;
    let [u0, u1] = halves(u)?;
    for (tt, tf) in [(t0, [te[0], false]), (t1, [false, te[1]])] {
        for (uu, uf) in [(u0, [ue[0], false]), (u1, [false, ue[1]])] {
            if !curves_apart(tt, uu, tf, uf, depth + 1, budget)? {
                return Some(false);
            }
        }
    }
    Some(true)
}

/// Whether two lines meet only at an end both have (exact)
fn lines_apart(p: &Link, q: &Link) -> Option<bool> {
    let (a, b, c, d) = (p.a, p.b, q.a, q.b);
    let shared = |x: P| (x == a || x == b) && (x == c || x == d);
    let (o1, o2) = (sign(orient(a, b, c)?), sign(orient(a, b, d)?));
    let (o3, o4) = (sign(orient(c, d, a)?), sign(orient(c, d, b)?));
    if o1 == 0 && o2 == 0 {
        // on one line: apart unless their spans overlap beyond a single shared end
        let k = usize::from((b[0] - a[0]).abs() < (b[1] - a[1]).abs());
        let (lo, hi) = (a[k].min(b[k]), a[k].max(b[k]));
        let (lo2, hi2) = (c[k].min(d[k]), c[k].max(d[k]));
        if lo.max(lo2) < hi.min(hi2) {
            return Some(false);
        }
        if lo.max(lo2) == hi.min(hi2) {
            let touch = if hi == lo2 {
                [a, b].into_iter().find(|p| p[k] == hi)
            } else {
                [a, b].into_iter().find(|p| p[k] == lo)
            };
            return Some(touch.is_some_and(shared));
        }
        return Some(true);
    }
    if o1 * o2 > 0 || o3 * o4 > 0 {
        return Some(true);
    }
    // they meet at one point: allowed only when it is an end both have
    let at = if o1 == 0 {
        c
    } else if o2 == 0 {
        d
    } else if o3 == 0 {
        a
    } else if o4 == 0 {
        b
    } else {
        return Some(false);
    };
    Some(shared(at))
}

/// P1 for one pair of links: `true` when they meet only at ends both have
fn pair_apart(p: &Link, q: &Link, budget: &mut u64) -> Option<bool> {
    if p.line && q.line {
        if *budget == 0 {
            return None;
        }
        *budget -= 1;
        return lines_apart(p, q);
    }
    for l in [p, q] {
        if !l.line && (!monotone(l) || !proper([l.a, l.c, l.b])?) {
            return Some(false);
        }
    }
    curves_apart(
        [p.a, p.c, p.b],
        [q.a, q.c, q.b],
        [true; 2],
        [true; 2],
        0,
        budget,
    )
}

/// The points rotated a quarter turn `k` times (so the ray to check runs toward +x)
fn turn(p: P, k: u8) -> P {
    match k % 4 {
        0 => p,
        1 => [p[1], -p[0]],
        2 => [-p[0], -p[1]],
        _ => [-p[1], p[0]],
    }
}

/// The signed crossing of a monotone link with the ray from `o` toward +x: +1 rising, -1 falling, 0 none (the
/// link counts when `o`'s y is in its half-open y span, lower end included); `None` on overflow
fn ray_crossing(l: [P; 3], line: bool, o: P) -> Option<i128> {
    let [a, c, b] = l;
    let (lo, hi) = (a[1].min(b[1]), a[1].max(b[1]));
    if !(o[1] >= lo && o[1] < hi) {
        return Some(0);
    }
    let dir = if b[1] > a[1] { 1 } else { -1 };
    // whether the link's point at height o_y lies strictly right of o
    let right = if line {
        // the side of o against the directed line a -> b: for a rising line, o left of it means the line is right
        sign(orient(a, b, o)?) * dir > 0
    } else {
        quad_right_of(a, c, b, o)?
    };
    Some(if right { dir } else { 0 })
}

/// For a monotone quadratic a, c, b whose y span holds o_y: whether its point at height o_y is strictly right of
/// o (o is not on the curve when P1 holds and o is another link's middle)
fn quad_right_of(a: P, c: P, b: P, o: P) -> Option<bool> {
    let (xlo, xhi) = (a[0].min(b[0]), a[0].max(b[0]));
    if o[0] < xlo {
        return Some(true);
    }
    if o[0] >= xhi {
        return Some(false);
    }
    // inside the box: the control triangle decides. Barycentric areas of o against (a, c, b)
    let area = orient(a, c, b)?;
    if area == 0 {
        // a straight quadratic: the chord decides
        let dir = if b[1] > a[1] { 1 } else { -1 };
        return Some(sign(orient(a, b, o)?) * dir > 0);
    }
    let b0 = orient(o, c, b)?;
    let b1 = orient(a, o, b)?;
    let b2 = orient(a, c, o)?;
    // the chord a -> b and o: which side of the chord o lies on, against the control's side
    let s_chord = sign(b1) * sign(area);
    let inside = sign(b0) * sign(area) >= 0 && s_chord >= 0 && sign(b2) * sign(area) >= 0;
    // the curve bulges toward c; within the strip, the chord side is the side of the chord's point at this height
    let chord_side_right = {
        // the chord's point at o_y lies right of the curve's point exactly when c lies left of the chord a -> b for
        // a rising chord (the curve bends toward c)
        let dir = if b[1] > a[1] { 1 } else { -1 };
        sign(orient(a, b, c)?) * dir > 0
    };
    let on_chord_side = if inside {
        // f = b1^2 - 4 b0 b2 (scaled by area^2): negative on the chord side, positive on the control side
        let f = b1
            .checked_mul(b1)?
            .checked_sub(b0.checked_mul(b2)?.checked_mul(4)?)?;
        f < 0
    } else {
        // outside the triangle but inside the box: beyond the chord (away from c) is the chord side, beyond a leg
        // is the control side
        s_chord < 0
    };
    // the curve's point is right of o when o is on the left side of the curve within the strip
    Some(if on_chord_side {
        !chord_side_right
    } else {
        chord_side_right
    })
}

/// The links whose postcondition fails: P1 pairs (both links), and P2 (right winding not 0); `None` when the
/// budget runs out
pub(crate) fn failing_links(links: &[CurveSegment], budget: &mut u64) -> Option<Vec<usize>> {
    let ls: Vec<Link> = links.iter().map(Link::of).collect();
    let mut bad = alloc::vec![false; ls.len()];
    let bbox = |l: &Link| {
        let xs = [l.a[0], l.c[0], l.b[0]];
        let ys = [l.a[1], l.c[1], l.b[1]];
        [
            *xs.iter().min().unwrap_or(&0),
            *ys.iter().min().unwrap_or(&0),
            *xs.iter().max().unwrap_or(&0),
            *ys.iter().max().unwrap_or(&0),
        ]
    };
    let boxes: Vec<[i128; 4]> = ls.iter().map(bbox).collect();
    for i in 0..ls.len() {
        for j in i + 1..ls.len() {
            let (p, q) = (boxes[i], boxes[j]);
            if p[2] < q[0] || q[2] < p[0] || p[3] < q[1] || q[3] < p[1] {
                continue;
            }
            match pair_apart(&ls[i], &ls[j], budget) {
                Some(true) => {}
                Some(false) => {
                    bad[i] = true;
                    bad[j] = true;
                }
                None if *budget == 0 => return None,
                None => {
                    bad[i] = true;
                    bad[j] = true;
                }
            }
        }
    }
    // P2's precondition: the links close, every grid point with as many going out as coming in (a winding counted
    // along a ray is the winding of the point only for closed curves); a link at a point that does not balance fails
    let mut ends: Vec<(P, i32)> = ls.iter().flat_map(|l| [(l.a, 1), (l.b, -1)]).collect();
    ends.sort_unstable();
    let mut open: Vec<P> = Vec::new();
    for group in ends.chunk_by(|x, y| x.0 == y.0) {
        if group.iter().map(|e| e.1).sum::<i32>() != 0 {
            open.push(group[0].0);
        }
    }
    for (l, b) in ls.iter().zip(bad.iter_mut()) {
        if open.contains(&l.a) || open.contains(&l.b) {
            *b = true;
        }
    }
    // P2, on links that passed P1 and are monotone
    for (i, b) in bad.iter_mut().enumerate() {
        if *b {
            continue;
        }
        match right_winding(&ls, i, budget) {
            Some(0) => {}
            None if *budget == 0 => return None,
            Some(_) | None => *b = true,
        }
    }
    Some((0..ls.len()).filter(|&i| bad[i]).collect())
}

/// The winding just right of link `i`: a ray from its middle along the axis that leaves it to the right, counting
/// the other links' crossings; `None` on overflow or an empty budget
fn right_winding(ls: &[Link], i: usize, budget: &mut u64) -> Option<i128> {
    let l = ls[i];
    if !l.line && !monotone(&l) {
        return Some(1);
    }
    // the middle, coordinates multiplied by 4 (a + 2c + b), and the tangent there (b - a)
    let s4 = |p: P| -> Option<P> { Some([p[0].checked_mul(4)?, p[1].checked_mul(4)?]) };
    let m = [
        l.a[0]
            .checked_add(l.c[0].checked_mul(2)?)?
            .checked_add(l.b[0])?,
        l.a[1]
            .checked_add(l.c[1].checked_mul(2)?)?
            .checked_add(l.b[1])?,
    ];
    let t = [l.b[0] - l.a[0], l.b[1] - l.a[1]];
    // the right normal (t_y, -t_x); the axis with the larger part of it, signed to leave on the right
    let n = [t[1], -t[0]];
    let k: u8 = if n[0].abs() >= n[1].abs() {
        if n[0] > 0 {
            0
        } else {
            2
        }
    } else if n[1] > 0 {
        // (0, 1) turned by k = 1 ([y, -x]) is (1, 0)
        1
    } else {
        3
    };
    let o = turn(m, k);
    let mut w = 0i128;
    for (j, q) in ls.iter().enumerate() {
        if j == i {
            continue;
        }
        if *budget == 0 {
            return None;
        }
        *budget -= 1;
        let pts = [turn(s4(q.a)?, k), turn(s4(q.c)?, k), turn(s4(q.b)?, k)];
        if !q.line {
            let qq = Link {
                a: pts[0],
                c: pts[1],
                b: pts[2],
                line: false,
            };
            if !monotone(&qq) {
                return Some(1);
            }
        }
        w += ray_crossing(pts, q.line, o)?;
    }
    Some(w)
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;
    use CurveSegment::{Line, Quad};

    fn fails(links: &[CurveSegment]) -> Vec<usize> {
        failing_links(links, &mut 1_000_000).unwrap()
    }

    #[test]
    fn a_square_passes_and_a_doubled_square_fails() {
        let sq = [
            Line([0, 0], [4, 0]),
            Line([4, 0], [4, 4]),
            Line([4, 4], [0, 4]),
            Line([0, 4], [0, 0]),
        ];
        assert!(fails(&sq).is_empty());
        // the same square twice (on top of each other): P1 fails on every edge
        let twice: Vec<_> = sq.iter().chain(sq.iter()).copied().collect();
        assert_eq!(fails(&twice).len(), 8);
        // a smaller square inside, the same way round: winding 2 inside it, P2 fails on it
        let mut nested = sq.to_vec();
        nested.extend([
            Line([1, 1], [3, 1]),
            Line([3, 1], [3, 3]),
            Line([3, 3], [1, 3]),
            Line([1, 3], [1, 1]),
        ]);
        // (the outer square's right is outside, 0; the inner one's right is inside the outer, 1)
        assert_eq!(fails(&nested), vec![4, 5, 6, 7]);
        // a hole (the inner square the other way round) passes
        let mut hole = sq.to_vec();
        hole.extend([
            Line([1, 1], [1, 3]),
            Line([1, 3], [3, 3]),
            Line([3, 3], [3, 1]),
            Line([3, 1], [1, 1]),
        ]);
        assert!(fails(&hole).is_empty());
    }

    #[test]
    fn links_that_do_not_close_fail_at_the_open_points() {
        // a square with one side missing: the two links at the open corners fail (their ray windings would depend
        // on the ray), the middle one passes
        let open = [
            Line([0, 0], [4, 0]),
            Line([4, 0], [4, 4]),
            Line([4, 4], [0, 4]),
        ];
        assert_eq!(fails(&open), vec![0, 2]);
    }

    #[test]
    fn a_lens_of_two_quadratics_between_the_same_ends_fails() {
        // a lens: two links between (37, 25) and (40, 30), opposite ways, controls one step apart,
        // nested in a filled square around them: winding 2 inside the lens
        let mut links = vec![
            Quad([37, 25], [38, 27], [40, 30]),
            Quad([40, 30], [38, 28], [37, 25]),
        ];
        links.extend([
            Line([30, 20], [50, 20]),
            Line([50, 20], [50, 40]),
            Line([50, 40], [30, 40]),
            Line([30, 40], [30, 20]),
        ]);
        let f = fails(&links);
        assert!(f.contains(&0) || f.contains(&1), "{f:?}");
    }

    #[test]
    fn the_ray_from_the_middle_sees_a_curve_that_a_small_offset_would_step_over() {
        // A (0,0)->(0,2) and C (1,-197)->(0,3): C passes x = 0.01 at y = 1, right of A's middle, without touching
        // A. A point 1/64 to A's right is beyond C, so a test at that point counts C as not between; the ray from
        // A's middle meets C and counts it
        let a = Line([0, 0], [0, 2]);
        let c = Line([1, -197], [0, 3]);
        let ls = [Link::of(&a), Link::of(&c)];
        let mut budget = 100;
        // A runs up, so its right is +x; C crosses y = 1 at x = 0.01 > 0: one crossing, rising
        assert_eq!(right_winding(&ls, 0, &mut budget), Some(1));
        // the earlier proposal: the winding at a point 1/64 step right of A's middle, all links counted (grid
        // multiplied by 128 so the point is an integer): C is left of that point, so nothing is counted there
        let s = |p: [i32; 2]| [128 * i128::from(p[0]), 128 * i128::from(p[1])];
        let offset = [2, 128];
        let w: i128 = [(s([0, 0]), s([0, 2])), (s([1, -197]), s([0, 3]))]
            .iter()
            .map(|&(a, b)| {
                let mid = [(a[0] + b[0]) / 2, (a[1] + b[1]) / 2];
                ray_crossing([a, mid, b], true, offset).unwrap()
            })
            .sum();
        assert_eq!(w, 0);
    }

    #[test]
    fn a_cut_point_of_the_halving_is_not_a_shared_end() {
        // the quadratic's middle (12.25, 24.25) lies on the line: they share (12, 25) and meet again inside both.
        // Halving makes that point an end of a half of each; only original ends may be shared
        let q = Link::of(&Quad([13, 24], [12, 24], [12, 25]));
        let l = Link::of(&Line([12, 25], [13, 22]));
        assert_eq!(pair_apart(&q, &l, &mut 1_000_000), Some(false));
    }

    #[test]
    fn two_curves_crossing_near_their_shared_end_fail_by_parameter() {
        // A and B leave (0, 0) together and cross again at about (0.357, 0.0036)
        let a = Quad([0, 0], [100, 1], [200, 3]);
        let b = Quad([0, 0], [100, 0], [200, 1000]);
        let mut budget = 1_000_000;
        assert_eq!(
            pair_apart(&Link::of(&a), &Link::of(&b), &mut budget),
            Some(false)
        );
        // two quadratics from one point in different directions pass
        let c = Quad([0, 0], [0, 100], [3, 200]);
        assert_eq!(
            pair_apart(&Link::of(&a), &Link::of(&c), &mut budget),
            Some(true)
        );
    }

    #[test]
    fn a_curve_outside_its_triangle_is_judged_by_the_edges() {
        // a rising quadratic bulging right, doubled: (0,0) c (16,0) -> (16,16); (2,12) is left of it, beyond the
        // chord (outside the triangle), (14,2) right of it, inside the triangle
        let q = [[0, 0], [16, 0], [16, 16]];
        assert_eq!(quad_right_of(q[0], q[1], q[2], [2, 12]), Some(true));
        assert_eq!(quad_right_of(q[0], q[1], q[2], [14, 2]), Some(false));
        // inside the triangle on either side of the curve (at y = 4, t = 1/2, the curve is at x = 12)
        assert_eq!(quad_right_of(q[0], q[1], q[2], [6, 4]), Some(true));
        assert_eq!(quad_right_of(q[0], q[1], q[2], [14, 4]), Some(false));
    }
}
