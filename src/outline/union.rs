//! The filled region of a [`CurveGlyph`] under the non-zero rule, as contours that do not overlap.
//!
//! Glyphs (CJK ones especially) draw strokes as separate overlapping contours. A drawing that sums each curve's
//! signed area counts an overlap twice; [`union_nonzero`] removes the overlaps once, when the glyph is built, so
//! the drawing can be the plain sum:
//!
//! 1. every quadratic is cut monotone ([`CurveGlyph::monotone`]);
//! 2. every pair of pieces is intersected: two lines exactly (the meeting point is a ratio of integer cross
//!    products), any pair with a quadratic by halving (both monotone, so their boxes are their ends' boxes: the pair
//!    is cut in halves until both halves are shorter than [`CROSS_TOLERANCE_GRID`], and the crossing is the middle
//!    of the last pair of halves; a quadratic whose control point is on the line of its ends is that line); two
//!    pieces that lie on one another along a stretch (two lines on one line, or the same quadratic twice) are cut
//!    exactly instead, each line at the other's ends inside it;
//! 3. snap rounding (Hobby 1999; Guibas and Marimont 1998): the pixel of grid point `i` is `[i - 1/2, i + 1/2)` on
//!    each axis, and the hot pixels are the pixels of every end and of every crossing (rounded once, by the point
//!    alone, `floor(v + 1/2)`); each piece becomes the chain through the centres of the hot pixels it meets, in the
//!    order it enters them (for a line found exactly in doubled integer coordinates; a crossing's pixel is put on
//!    both of its curves at the crossing's parameters). Every crossing lies in a hot pixel and every piece through a
//!    hot pixel goes through its centre, so two chains of lines meet only at a shared centre or lie on one another;
//!    no new crossing appears;
//! 4. each stretch of a piece between its crossings is on the boundary of the filled region when the winding
//!    number (of the monotone pieces, before any cut) is zero on exactly one side of the exact sub-curve,
//!    [`SIDE_OFFSET_GRID`] off its middle (or a quarter of the way to the nearest other piece, where that is
//!    closer); a link of the chain takes the side of the stretch it stands for (the stretch after the last crossing
//!    held by the pixels up to it), and is turned so the filled side is on its left (the contour runs
//!    counter-clockwise around filled areas);
//! 5. a stretch kept twice the same way round before rounding is kept once; links that rounding laid on one grid
//!    piece add up by direction (0 none, one way round one, two or more refused);
//! 6. the boundary pieces are joined end to start into closed contours.
//!
//! What it may change, and what it refuses by name ([`UnionError`]): every point moves at most half a step in x and
//! in y (to the centre of its pixel), so the region moves by at most half a diagonal step along every piece. The
//! no-crossing argument holds for lines; a quadratic link takes its control point from the exact sub-curve, rounded
//! and kept inside the box of its ends, and may still bend across a neighbour: after rounding, any two boundary
//! pieces that meet away from an end both have (lines in exact integers, quadratics by halving) are refused
//! ([`UnionError::RoundingCrossed`]) rather than mended. A boundary that does not close is refused
//! ([`UnionError::OpenBoundary`]), and so are two curves lying on one another along a stretch that is not one of the
//! exact cases ([`UnionError::CurvesOverlap`], the halving stops at [`MAX_CROSS_WORK`]).
//!
//! Arithmetic: coordinates are within [`super::curves::MAX_GRID_COORD`] = 2^15, so differences are below 2^17 (in
//! the doubled coordinates of the pixel test too) and lines meet in `i64` cross products below 2^35; the meeting
//! point is rounded and the pixels are ordered as `i128` fractions (numerators below 2^53, denominators below 2^36,
//! the products compared below 2^89, inside `i128`'s 2^127); quadratics use `f64` `+ - *`, halving and [`alice_det_math::ops::sqrt64`],
//! each correctly rounded and in a fixed order, with no fused multiply-add (Rust does not contract `a * b + c`):
//! the same glyph gives the same contours on every platform. The hot pixels are a sorted integer set (no hashing),
//! the pairs are visited in index order, and ties in a chain's order go by the grid point.
//!
//! Author: Moroya Sakamoto

extern crate alloc;
use alloc::vec::Vec;

use super::curves::{CurveGlyph, CurveSegment};

/// How close two crossing pieces' halves are cut before the crossing is taken as their middle, grid steps
pub const CROSS_TOLERANCE_GRID: f64 = 1.0 / 64.0;

/// The deepest the cutting of a pair goes (64 halvings of a span of at most 2^16 steps reach below the
/// tolerance long before)
pub const MAX_CROSS_DEPTH: u32 = 64;

/// The most pairs of halves the search for one pair's crossings visits (a pair that crosses at a few points visits
/// a few hundred; two curves lying on one another along a stretch would visit every halving along it)
pub const MAX_CROSS_WORK: u32 = 1 << 16;

/// How far off the middle of a cut piece's exact sub-curve the side test looks, grid steps
pub const SIDE_OFFSET_GRID: f64 = 1.0 / 1024.0;

/// Why [`union_nonzero`] gave no contours
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnionError {
    /// The glyph's contours could not be rebuilt as closed contours (a side test was ambiguous)
    OpenBoundary {
        /// the character
        ch: char,
    },
    /// Rounding the crossings to the grid made two boundary pieces cross
    RoundingCrossed {
        /// the character
        ch: char,
    },
    /// Two curves lie on one another along a stretch other than as the same quadratic (or two lines on one line),
    /// so their crossings are not a few points: the search stopped at [`MAX_CROSS_WORK`]
    CurvesOverlap {
        /// the character
        ch: char,
    },
}

impl core::fmt::Display for UnionError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::OpenBoundary { ch } => {
                write!(f, "{ch:?}: the overlap-free boundary does not close")
            }
            Self::RoundingCrossed { ch } => write!(
                f,
                "{ch:?}: rounding the crossings to the grid made two boundary curves cross"
            ),
            Self::CurvesOverlap { ch } => write!(
                f,
                "{ch:?}: two curves lie on one another along a stretch (their crossings are not points)"
            ),
        }
    }
}

/// A monotone piece in `f64`: start, control (equal to the middle of the ends for a line), end
#[derive(Debug, Clone, Copy, PartialEq)]
struct Piece {
    a: [f64; 2],
    c: [f64; 2],
    b: [f64; 2],
    line: bool,
}

fn to_f(p: [i32; 2]) -> [f64; 2] {
    [f64::from(p[0]), f64::from(p[1])]
}

impl Piece {
    fn of(s: &CurveSegment) -> Self {
        match *s {
            CurveSegment::Line(a, b) => {
                let (fa, fb) = (to_f(a), to_f(b));
                Self {
                    a: fa,
                    c: [(fa[0] + fb[0]) / 2.0, (fa[1] + fb[1]) / 2.0],
                    b: fb,
                    line: true,
                }
            }
            CurveSegment::Quad(a, c, b) => Self {
                a: to_f(a),
                c: to_f(c),
                b: to_f(b),
                line: false,
            },
        }
    }

    fn at(&self, t: f64) -> [f64; 2] {
        // a line as a + t (b - a): exact on a horizontal or vertical line (the quadratic form with the middle as
        // control leaves the point a rounding off it, and the side test looks only a hair off)
        if self.line {
            return [
                self.a[0] + t * (self.b[0] - self.a[0]),
                self.a[1] + t * (self.b[1] - self.a[1]),
            ];
        }
        let u = 1.0 - t;
        [
            u * u * self.a[0] + 2.0 * u * t * self.c[0] + t * t * self.b[0],
            u * u * self.a[1] + 2.0 * u * t * self.c[1] + t * t * self.b[1],
        ]
    }

    fn tangent(&self, t: f64) -> [f64; 2] {
        [
            2.0 * ((self.c[0] - self.a[0]) + (self.a[0] - 2.0 * self.c[0] + self.b[0]) * t),
            2.0 * ((self.c[1] - self.a[1]) + (self.a[1] - 2.0 * self.c[1] + self.b[1]) * t),
        ]
    }

    /// The part between `t0` and `t1` (de Casteljau: same curve, reparametrised)
    fn sub(&self, t0: f64, t1: f64) -> Self {
        let a = self.at(t0);
        let b = self.at(t1);
        let g = self.tangent(t0);
        let d = (t1 - t0) / 2.0;
        Self {
            a,
            c: [a[0] + g[0] * d, a[1] + g[1] * d],
            b,
            line: self.line,
        }
    }

    /// The box of a monotone piece is the box of its ends
    fn bbox(&self) -> [f64; 4] {
        [
            min(self.a[0], self.b[0]),
            min(self.a[1], self.b[1]),
            max(self.a[0], self.b[0]),
            max(self.a[1], self.b[1]),
        ]
    }

    /// Where a horizontal line at `y` meets the piece, if it does with `y` in the half-open span of the piece's
    /// y (lower end included, upper excluded), and the direction (+1 rising, -1 falling)
    fn cross_y(&self, y: f64) -> Option<(f64, i32)> {
        let (y0, y2) = (self.a[1], self.b[1]);
        let rising = y0 < y2;
        let (lo, hi) = if rising { (y0, y2) } else { (y2, y0) };
        if !(y >= lo && y < hi) {
            return None;
        }
        // y(t) = qa t^2 + qb t + qc with qc = y0 - y; the monotone piece has one root in [0, 1]
        let qa = y0 - 2.0 * self.c[1] + y2;
        let qb = 2.0 * (self.c[1] - y0);
        let qc = y0 - y;
        let t = if qa == 0.0 {
            -qc / qb
        } else {
            let disc = qb * qb - 4.0 * qa * qc;
            let r = alice_det_math::ops::sqrt64(if disc > 0.0 { disc } else { 0.0 });
            // the stable pair of roots, the one inside [0, 1]
            let q = -0.5 * (qb + if qb >= 0.0 { r } else { -r });
            let t1 = if qa == 0.0 { f64::NAN } else { q / qa };
            let t2 = if q == 0.0 { f64::NAN } else { qc / q };
            if (0.0..=1.0).contains(&t1) {
                t1
            } else {
                t2
            }
        };
        let t = min(max(t, 0.0), 1.0);
        Some((self.at(t)[0], if rising { 1 } else { -1 }))
    }
}

fn min(a: f64, b: f64) -> f64 {
    if b < a {
        b
    } else {
        a
    }
}

fn max(a: f64, b: f64) -> f64 {
    if b > a {
        b
    } else {
        a
    }
}

/// The non-zero winding number of the pieces at `p` (a ray toward +x)
fn winding(pieces: &[Piece], p: [f64; 2]) -> i32 {
    let mut w = 0;
    for s in pieces {
        if let Some((x, dir)) = s.cross_y(p[1]) {
            if p[0] < x {
                w += dir;
            }
        }
    }
    w
}

fn overlaps(a: [f64; 4], b: [f64; 4]) -> bool {
    a[0] <= b[2] && b[0] <= a[2] && a[1] <= b[3] && b[1] <= a[3]
}

/// The parameters where two monotone pieces cross (not at an end both share)
///
/// `Err` when the halving visits more than [`MAX_CROSS_WORK`] pairs of halves: two curves lying on one another
/// along a stretch (which only the exact cases of [`coincident`] handle) would otherwise be halved everywhere along it
fn crossings(p: &Piece, q: &Piece, out: &mut Vec<(f64, f64)>) -> Result<(), ()> {
    fn go(
        p: &Piece,
        q: &Piece,
        pt: [f64; 2],
        qt: [f64; 2],
        depth: u32,
        work: &mut u32,
        out: &mut Vec<(f64, f64)>,
    ) -> Result<(), ()> {
        *work += 1;
        if *work > MAX_CROSS_WORK {
            return Err(());
        }
        let (sp, sq) = (p.sub(pt[0], pt[1]), q.sub(qt[0], qt[1]));
        if !overlaps(sp.bbox(), sq.bbox()) {
            return Ok(());
        }
        let size = |b: [f64; 4]| max(b[2] - b[0], b[3] - b[1]);
        if depth >= MAX_CROSS_DEPTH
            || (size(sp.bbox()) < CROSS_TOLERANCE_GRID && size(sq.bbox()) < CROSS_TOLERANCE_GRID)
        {
            let (tp, tq) = ((pt[0] + pt[1]) / 2.0, (qt[0] + qt[1]) / 2.0);
            if !out
                .iter()
                .any(|&(a, b)| (a - tp).abs() < 1e-6 && (b - tq).abs() < 1e-6)
            {
                out.push((tp, tq));
            }
            return Ok(());
        }
        let (pm, qm) = ((pt[0] + pt[1]) / 2.0, (qt[0] + qt[1]) / 2.0);
        for a in [[pt[0], pm], [pm, pt[1]]] {
            for b in [[qt[0], qm], [qm, qt[1]]] {
                go(p, q, a, b, depth + 1, work, out)?;
            }
        }
        Ok(())
    }
    let mut found = Vec::new();
    go(p, q, [0.0, 1.0], [0.0, 1.0], 0, &mut 0, &mut found)?;
    // one crossing shows up as several neighbouring leaf pairs: keep one per point (within a grid step), so both
    // pieces are cut at the same crossings
    for (tp, tq) in found {
        let a = p.at(tp);
        if !out.iter().any(|&(t, _)| {
            let b = p.at(t);
            (a[0] - b[0]).abs() < 1.0 && (a[1] - b[1]).abs() < 1.0
        }) {
            out.push((tp, tq));
        }
    }
    Ok(())
}

/// The cuts of one piece: the parameter along it and the grid point there
type Cuts = Vec<(f64, [i32; 2])>;

/// Two pieces that lie on one another along a stretch (rather than crossing at points): two lines on one line, or
/// two quadratics with the same three points (either way round). For such a pair the subdivision of
/// [`crossings`] would report every point of the shared stretch; instead the cuts are exact: each line is cut at
/// the other's ends that lie strictly inside it (`t` along it, the end itself as the grid point), and a shared
/// quadratic is not cut at all. `None` when the pair is not of this kind
fn coincident(p: &CurveSegment, q: &CurveSegment) -> Option<[Cuts; 2]> {
    match (*p, *q) {
        (CurveSegment::Line(a, b), CurveSegment::Line(c, d)) => {
            let cr = |o: [i32; 2], u: [i32; 2], v: [i32; 2]| {
                i64::from(u[0] - o[0]) * i64::from(v[1] - o[1])
                    - i64::from(u[1] - o[1]) * i64::from(v[0] - o[0])
            };
            if cr(a, b, c) != 0 || cr(a, b, d) != 0 {
                return None;
            }
            // the ends of one strictly inside the other, as t along it (exact on the integer grid: the line's
            // longer axis)
            let inside = |a: [i32; 2], b: [i32; 2], pts: [[i32; 2]; 2]| {
                let ax = usize::from((b[0] - a[0]).abs() < (b[1] - a[1]).abs());
                let len = f64::from(b[ax] - a[ax]);
                let mut out = Vec::new();
                if len == 0.0 {
                    return out;
                }
                for p in pts {
                    let t = f64::from(p[ax] - a[ax]) / len;
                    if t > 0.0 && t < 1.0 {
                        out.push((t, p));
                    }
                }
                out
            };
            Some([inside(a, b, [c, d]), inside(c, d, [a, b])])
        }
        (CurveSegment::Quad(a, c, b), CurveSegment::Quad(d, e, f))
            if c == e && ((a, b) == (d, f) || (a, b) == (f, d)) =>
        {
            Some([Vec::new(), Vec::new()])
        }
        _ => None,
    }
}

/// Whether two boundary pieces lie on one another along a stretch of positive length
fn share_a_stretch(p: &CurveSegment, q: &CurveSegment) -> bool {
    match (*p, *q) {
        (CurveSegment::Line(a, b), CurveSegment::Line(c, d)) => {
            if coincident(p, q).is_none() {
                return false;
            }
            let ax = usize::from((b[0] - a[0]).abs() < (b[1] - a[1]).abs());
            let (lo, hi) = (a[ax].min(b[ax]), a[ax].max(b[ax]));
            let (lo2, hi2) = (c[ax].min(d[ax]), c[ax].max(d[ax]));
            lo.max(lo2) < hi.min(hi2)
        }
        _ => coincident(p, q).is_some(),
    }
}

/// Where two lines not on one line meet, exactly: the parameter along each and the grid point whose pixel holds
/// the meeting point, from integer cross products; `None` when they do not meet
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    reason = "the rounded point lies on both lines, within the grid's i32 range; t is a ratio of two products of \
              grid differences, both far inside f64's exact integers"
)]
fn line_crossing(
    a: [i32; 2],
    b: [i32; 2],
    c: [i32; 2],
    d: [i32; 2],
) -> Option<(f64, f64, [i32; 2])> {
    let cr = |u: [i64; 2], v: [i64; 2]| u[0] * v[1] - u[1] * v[0];
    let sub = |u: [i32; 2], v: [i32; 2]| [i64::from(u[0] - v[0]), i64::from(u[1] - v[1])];
    let (r, q, w) = (sub(b, a), sub(d, c), sub(c, a));
    let mut den = cr(r, q);
    if den == 0 {
        return None;
    }
    // a + t r = c + u q: t = (w x q) / (r x q), u = (w x r) / (r x q)
    let (mut tn, mut un) = (cr(w, q), cr(w, r));
    if den < 0 {
        (den, tn, un) = (-den, -tn, -un);
    }
    if tn < 0 || tn > den || un < 0 || un > den {
        return None;
    }
    // the grid point whose pixel holds (a * den + r * tn) / den: floor(v + 1/2), as snap
    let round = |n: i128, d: i128| (2 * n + d).div_euclid(2 * d);
    let (den128, tn128) = (i128::from(den), i128::from(tn));
    let at = |k: usize| round(i128::from(a[k]) * den128 + i128::from(r[k]) * tn128, den128) as i32;
    Some((
        tn as f64 / den as f64,
        un as f64 / den as f64,
        [at(0), at(1)],
    ))
}

/// A lower bound of the distance from `m` (a point on piece `k`) to every piece not on the same line or curve as
/// `k`, up to [`SIDE_OFFSET_GRID`] (farther pieces cannot reach the side test)
fn clearance(pieces: &[Piece], segs: &[CurveSegment], k: usize, m: [f64; 2]) -> f64 {
    fn to_box(b: [f64; 4], m: [f64; 2]) -> f64 {
        let dx = max(max(b[0] - m[0], m[0] - b[2]), 0.0);
        let dy = max(max(b[1] - m[1], m[1] - b[3]), 0.0);
        alice_det_math::ops::sqrt64(dx * dx + dy * dy)
    }
    fn to_line(p: &Piece, m: [f64; 2]) -> f64 {
        let (d, e) = (
            [p.b[0] - p.a[0], p.b[1] - p.a[1]],
            [m[0] - p.a[0], m[1] - p.a[1]],
        );
        let l2 = d[0] * d[0] + d[1] * d[1];
        let t = if l2 == 0.0 {
            0.0
        } else {
            min(max((e[0] * d[0] + e[1] * d[1]) / l2, 0.0), 1.0)
        };
        let (x, y) = (e[0] - t * d[0], e[1] - t * d[1]);
        alice_det_math::ops::sqrt64(x * x + y * y)
    }
    // a monotone quadratic lies in the box of its ends: halve it while `m` is inside the box
    fn to_quad(p: &Piece, m: [f64; 2], depth: u32) -> f64 {
        let d = to_box(p.bbox(), m);
        if d > 0.0 || depth >= MAX_CROSS_DEPTH {
            return d;
        }
        min(
            to_quad(&p.sub(0.0, 0.5), m, depth + 1),
            to_quad(&p.sub(0.5, 1.0), m, depth + 1),
        )
    }
    let mut near = SIDE_OFFSET_GRID;
    for (j, p) in pieces.iter().enumerate() {
        if j == k || to_box(p.bbox(), m) >= near || coincident(&segs[k], &segs[j]).is_some() {
            continue;
        }
        near = min(
            near,
            if p.line {
                to_line(p, m)
            } else {
                to_quad(p, m, 0)
            },
        );
    }
    near
}

/// Where two grid lines that are not on one line meet, exactly (integer orientation signs): `None` when they do
/// not meet, `Some(Some(p))` when they meet at an end `p` of one of them, `Some(None)` when they cross inside both
fn lines_meet(a: [i32; 2], b: [i32; 2], c: [i32; 2], d: [i32; 2]) -> Option<Option<[i32; 2]>> {
    let orient = |o: [i32; 2], u: [i32; 2], v: [i32; 2]| {
        (i64::from(u[0] - o[0]) * i64::from(v[1] - o[1])
            - i64::from(u[1] - o[1]) * i64::from(v[0] - o[0]))
        .signum()
    };
    let (o1, o2) = (orient(a, b, c), orient(a, b, d));
    let (o3, o4) = (orient(c, d, a), orient(c, d, b));
    if o1 * o2 > 0 || o3 * o4 > 0 {
        return None;
    }
    Some(if o1 == 0 {
        Some(c)
    } else if o2 == 0 {
        Some(d)
    } else if o3 == 0 {
        Some(a)
    } else if o4 == 0 {
        Some(b)
    } else {
        None
    })
}

/// Pieces that the rounding laid on one grid piece (distinct stretches before rounding) add up by direction: a
/// net of 0 bounds nothing (a gap the rounding closed), a net of one way round is one boundary piece, a net of two
/// or more is a region counted twice (`None`). Three pieces around a thin gap (out, in, out) net one
fn net_by_direction(pieces: &[CurveSegment]) -> Option<Vec<CurveSegment>> {
    let mut out: Vec<CurveSegment> = Vec::with_capacity(pieces.len());
    let mut done = alloc::vec![false; pieces.len()];
    for i in 0..pieces.len() {
        if done[i] {
            continue;
        }
        let s = pieces[i];
        let back = reversed(s);
        let mut net = 0i32;
        for (j, &o) in pieces.iter().enumerate().skip(i) {
            if o == s {
                net += 1;
                done[j] = true;
            } else if o == back {
                net -= 1;
                done[j] = true;
            }
        }
        match net {
            0 => {}
            1 => out.push(s),
            -1 => out.push(back),
            _ => return None,
        }
    }
    Some(out)
}

/// The same piece run the other way
fn reversed(s: CurveSegment) -> CurveSegment {
    match s {
        CurveSegment::Line(a, b) => CurveSegment::Line(b, a),
        CurveSegment::Quad(a, c, b) => CurveSegment::Quad(b, c, a),
    }
}

/// The grid point whose pixel `[i - 1/2, i + 1/2)` holds the point: `floor(v + 1/2)` on each axis
#[allow(
    clippy::cast_possible_truncation,
    reason = "points stay within MAX_GRID_COORD plus a step, far inside i32"
)]
fn snap(p: [f64; 2]) -> [i32; 2] {
    let r = |v: f64| {
        let x = v + 0.5;
        let i = x as i32;
        if f64::from(i) > x {
            i - 1
        } else {
            i
        }
    };
    [r(p[0]), r(p[1])]
}

/// A non-negative-denominator fraction, compared exactly
#[derive(Debug, Clone, Copy)]
struct Ratio {
    n: i128,
    d: i128,
}

impl Ratio {
    fn new(n: i128, d: i128) -> Self {
        if d < 0 {
            Self { n: -n, d: -d }
        } else {
            Self { n, d }
        }
    }

    fn cmp(self, o: Self) -> core::cmp::Ordering {
        (self.n * o.d).cmp(&(o.n * self.d))
    }

    #[allow(
        clippy::cast_precision_loss,
        reason = "a parameter for ordering against f64 cuts only; the order of hot pixels uses cmp"
    )]
    fn f(self) -> f64 {
        self.n as f64 / self.d as f64
    }
}

/// The span of a line's parameter inside the half-open pixel of `h`, exactly (doubled integer coordinates, so
/// the pixel's sides are odd integers): the lower end, whether it is open, and the upper end; `None` when it does
/// not meet the pixel
fn line_in_pixel(a: [i32; 2], b: [i32; 2], h: [i32; 2]) -> Option<(Ratio, bool, Ratio)> {
    use core::cmp::Ordering;
    // (value, open) for the lower end and the upper end; the parameter runs over [0, 1]
    let mut lower = (Ratio::new(0, 1), false);
    let mut upper = (Ratio::new(1, 1), false);
    let raise = |r: Ratio, open: bool, lower: &mut (Ratio, bool)| match r.cmp(lower.0) {
        Ordering::Greater => *lower = (r, open),
        Ordering::Equal => lower.1 |= open,
        Ordering::Less => {}
    };
    let cut = |r: Ratio, open: bool, upper: &mut (Ratio, bool)| match r.cmp(upper.0) {
        Ordering::Less => *upper = (r, open),
        Ordering::Equal => upper.1 |= open,
        Ordering::Greater => {}
    };
    for k in 0..2 {
        let (a0, r) = (2 * i128::from(a[k]), 2 * i128::from(b[k] - a[k]));
        let (lo, hi) = (2 * i128::from(h[k]) - 1, 2 * i128::from(h[k]) + 1);
        match r.cmp(&0) {
            Ordering::Equal => {
                if !(lo <= a0 && a0 < hi) {
                    return None;
                }
            }
            // a0 + r t >= lo and < hi
            Ordering::Greater => {
                raise(Ratio::new(lo - a0, r), false, &mut lower);
                cut(Ratio::new(hi - a0, r), true, &mut upper);
            }
            Ordering::Less => {
                cut(Ratio::new(a0 - lo, -r), false, &mut upper);
                raise(Ratio::new(a0 - hi, -r), true, &mut lower);
            }
        }
    }
    match lower.0.cmp(upper.0) {
        Ordering::Less => Some((lower.0, lower.1, upper.0)),
        Ordering::Equal if !lower.1 && !upper.1 => Some((lower.0, false, upper.0)),
        _ => None,
    }
}

/// The span of a monotone piece's parameter inside the half-open pixel of `h` (each coordinate is monotone in
/// the parameter, so each axis gives one span, found by halving), `None` when it does not meet the pixel
fn quad_in_pixel(p: &Piece, h: [i32; 2]) -> Option<(f64, f64)> {
    // the first parameter where a monotone condition holds (false before it, true from it on)
    let first = |pred: &dyn Fn(f64) -> bool| -> Option<f64> {
        if pred(0.0) {
            return Some(0.0);
        }
        if !pred(1.0) {
            return None;
        }
        let (mut lo, mut hi) = (0.0, 1.0);
        for _ in 0..MAX_CROSS_DEPTH {
            let m = (lo + hi) / 2.0;
            if pred(m) {
                hi = m;
            } else {
                lo = m;
            }
        }
        Some(hi)
    };
    let (mut t0, mut t1) = (0.0_f64, 1.0_f64);
    for (k, &hk) in h.iter().enumerate() {
        let (lo, hi) = (f64::from(hk) - 0.5, f64::from(hk) + 0.5);
        let f = |t: f64| p.at(t)[k];
        let (enter, leave) = if p.a[k] <= p.b[k] {
            (
                first(&|t| f(t) >= lo)?,
                first(&|t| f(t) >= hi).unwrap_or(1.0),
            )
        } else {
            (first(&|t| f(t) < hi)?, first(&|t| f(t) < lo).unwrap_or(1.0))
        };
        t0 = max(t0, enter);
        t1 = min(t1, leave);
    }
    let inside = |t: f64| snap(p.at(t)) == h;
    (t0 < t1 || (t0 == t1 && inside(t0))).then_some((t0, t1))
}

/// A hot pixel along a piece: its centre, and the span of the piece's parameter inside it (`mid` is where a
/// link's sub-curve starts or ends: 0 and 1 at the piece's own ends)
struct Hit {
    at: [i32; 2],
    entry: f64,
    exit: f64,
    mid: f64,
}

/// The hot pixels a piece meets, in the order it enters them (exact for a line; a tie, which half-open pixels
/// leave only to a quadratic's halving, goes by the grid point); empty when the chain does not run from the
/// piece's start to its end
fn pixels_met(
    s: &CurveSegment,
    p: &Piece,
    hot: &[[i32; 2]],
    forced: &[(f64, [i32; 2])],
) -> Vec<Hit> {
    let b = p.bbox();
    let near = |h: &[i32; 2]| {
        let (x, y) = (f64::from(h[0]), f64::from(h[1]));
        x + 0.5 >= b[0] && x - 0.5 <= b[2] && y + 0.5 >= b[1] && y - 0.5 <= b[3]
    };
    let mut hits: Vec<Hit> = match *s {
        CurveSegment::Line(a, e) => {
            let mut keyed: Vec<((Ratio, bool), Hit)> = hot
                .iter()
                .filter(|h| near(h))
                .filter_map(|&h| {
                    let (lo, open, hi) = line_in_pixel(a, e, h)?;
                    Some((
                        (lo, open),
                        Hit {
                            at: h,
                            entry: lo.f(),
                            exit: hi.f(),
                            mid: (lo.f() + hi.f()) / 2.0,
                        },
                    ))
                })
                .collect();
            // at an equal lower end, the pixel that holds that point (closed there) comes before the one entered just
            // after it (open there): a line through a pixel's corner point touches that pixel first
            keyed.sort_by(|x, y| {
                x.0 .0
                    .cmp(y.0 .0)
                    .then(x.0 .1.cmp(&y.0 .1))
                    .then(x.1.at.cmp(&y.1.at))
            });
            keyed.into_iter().map(|(_, h)| h).collect()
        }
        CurveSegment::Quad(..) => {
            let mut v: Vec<Hit> = hot
                .iter()
                .filter(|h| near(h))
                .filter_map(|&h| {
                    let (lo, hi) = quad_in_pixel(p, h)?;
                    Some(Hit {
                        at: h,
                        entry: lo,
                        exit: hi,
                        mid: (lo + hi) / 2.0,
                    })
                })
                .collect();
            for &(t, h) in forced {
                if !v.iter().any(|x| x.at == h) {
                    v.push(Hit {
                        at: h,
                        entry: t,
                        exit: t,
                        mid: t,
                    });
                }
            }
            v.sort_by(|x, y| x.entry.total_cmp(&y.entry).then(x.at.cmp(&y.at)));
            v
        }
    };
    if hits.first().map(|h| h.at) != Some(s.start()) || hits.last().map(|h| h.at) != Some(s.end()) {
        return Vec::new();
    }
    if let Some(h) = hits.first_mut() {
        h.mid = 0.0;
    }
    if let Some(h) = hits.last_mut() {
        h.mid = 1.0;
    }
    hits
}

fn clamp_control(c: [i32; 2], a: [i32; 2], b: [i32; 2]) -> [i32; 2] {
    let k = |v: i32, p: i32, q: i32| v.clamp(p.min(q), p.max(q));
    [k(c[0], a[0], b[0]), k(c[1], a[1], b[1])]
}

/// The glyph's filled region (non-zero) as contours that do not overlap, filled on their left
///
/// # Errors
/// [`UnionError`] as named; nothing is mended silently
pub fn union_nonzero(glyph: &CurveGlyph) -> Result<CurveGlyph, UnionError> {
    let ch = glyph.codepoint();
    let mono = glyph.monotone();
    // a monotone quadratic whose control point is on the line of its ends is that line (the same points): drawn as
    // a line it meets other lines exactly
    let segs: Vec<CurveSegment> = mono
        .contours()
        .iter()
        .flatten()
        .map(|&s| match s {
            CurveSegment::Quad(a, c, b)
                if i64::from(c[0] - a[0]) * i64::from(b[1] - a[1])
                    == i64::from(c[1] - a[1]) * i64::from(b[0] - a[0]) =>
            {
                CurveSegment::Line(a, b)
            }
            s => s,
        })
        .collect();
    let pieces: Vec<Piece> = segs.iter().map(Piece::of).collect();
    // 2. the crossings: the parameters each piece is cut at for the side test (exact for two lines, by halving
    // otherwise), and the hot pixels (every end, and every crossing rounded once by the point alone)
    let mut cuts: Vec<Cuts> = alloc::vec![Vec::new(); pieces.len()];
    // each crossing's pixel, put on both pieces at the crossing's parameters (not left to each piece's own test of
    // which pixels it passes: a crossing found by halving can sit a hair off one of them)
    let mut forced: Vec<Vec<(f64, [i32; 2])>> = alloc::vec![Vec::new(); pieces.len()];
    let mut hot: Vec<[i32; 2]> = segs.iter().flat_map(|s| [s.start(), s.end()]).collect();
    for i in 0..pieces.len() {
        for j in i + 1..pieces.len() {
            if !overlaps(pieces[i].bbox(), pieces[j].bbox()) {
                continue;
            }
            if let Some([ci, cj]) = coincident(&segs[i], &segs[j]) {
                cuts[i].extend(ci);
                cuts[j].extend(cj);
                continue;
            }
            if let (CurveSegment::Line(a, b), CurveSegment::Line(c, d)) = (segs[i], segs[j]) {
                if let Some((ti, tj, pt)) = line_crossing(a, b, c, d) {
                    cuts[i].push((ti, pt));
                    cuts[j].push((tj, pt));
                    hot.push(pt);
                }
                continue;
            }
            let mut found = Vec::new();
            crossings(&pieces[i], &pieces[j], &mut found)
                .map_err(|()| UnionError::CurvesOverlap { ch })?;
            for (ti, tj) in found {
                let h = snap(pieces[i].at(ti));
                cuts[i].push((ti, h));
                cuts[j].push((tj, h));
                forced[i].push((ti, h));
                forced[j].push((tj, h));
                hot.push(h);
            }
        }
    }
    hot.sort_unstable();
    hot.dedup();
    // 3. the side of every stretch between crossings, read on the exact sub-curve (its middle and tangent before
    // rounding) a hair off it, against the pieces before any cut: +1 filled on the left only, -1 on the right
    // only, 0 on both or neither
    let side_of = |k: usize, t0: f64, t1: f64| -> i32 {
        let tm = (t0 + t1) / 2.0;
        let m = pieces[k].at(tm);
        let g = pieces[k].tangent(tm);
        let len = alice_det_math::ops::sqrt64(g[0] * g[0] + g[1] * g[1]);
        if len == 0.0 {
            return 0;
        }
        // a hair off: SIDE_OFFSET_GRID, or a quarter of the way to the nearest other piece where that is closer (a
        // sliver narrower than the hair near a vertex would otherwise read as outside on both sides)
        let off = min(SIDE_OFFSET_GRID, clearance(&pieces, &segs, k, m) / 4.0);
        let n = [-g[1] / len * off, g[0] / len * off];
        let left = winding(&pieces, [m[0] + n[0], m[1] + n[1]]) != 0;
        let right = winding(&pieces, [m[0] - n[0], m[1] - n[1]]) != 0;
        i32::from(left) - i32::from(right)
    };
    // 4. each piece becomes the chain through the centres of the hot pixels it meets, in the order it enters them
    // (snap rounding); a link between two hot pixels takes the side of the stretch between them, which holds no
    // crossing (every crossing lies in its own hot pixel)
    let mut boundary: Vec<(CurveSegment, usize)> = Vec::new();
    for (k, s) in segs.iter().enumerate() {
        let mut inner = core::mem::take(&mut cuts[k]);
        inner.retain(|c| c.0 > 0.0 && c.0 < 1.0);
        inner.sort_by(|x, y| x.0.total_cmp(&y.0));
        inner.dedup_by(|x, y| x.0 == y.0);
        let bounds: Vec<f64> = core::iter::once(0.0)
            .chain(inner.iter().map(|c| c.0))
            .chain(core::iter::once(1.0))
            .collect();
        let sides: Vec<i32> = bounds.windows(2).map(|w| side_of(k, w[0], w[1])).collect();
        let chain = pixels_met(s, &pieces[k], &hot, &forced[k]);
        if chain.is_empty() {
            return Err(UnionError::OpenBoundary { ch });
        }
        // each crossing sits in a hot pixel of the chain: the link after pixel m takes the side of the stretch after
        // the last crossing held by pixels up to m (by the pixel, not by comparing parameters, so a crossing on a
        // pixel's corner point goes with the pixel that holds that point)
        let held: Vec<usize> = inner
            .iter()
            .map(|&(t, h)| {
                chain
                    .iter()
                    .position(|x| x.at == h)
                    .or_else(|| chain.iter().position(|x| x.exit >= t))
                    .unwrap_or(chain.len())
            })
            .collect();
        for (m, w) in chain.windows(2).enumerate() {
            let (h0, h1) = (&w[0], &w[1]);
            let side = sides[held
                .iter()
                .filter(|&&x| x <= m)
                .count()
                .min(sides.len() - 1)];
            if side == 0 {
                continue;
            }
            let piece = match *s {
                CurveSegment::Line(..) => CurveSegment::Line(h0.at, h1.at),
                CurveSegment::Quad(..) => {
                    let sub = pieces[k].sub(h0.mid, h1.mid);
                    CurveSegment::Quad(h0.at, clamp_control(snap(sub.c), h0.at, h1.at), h1.at)
                }
            };
            boundary.push((if side > 0 { piece } else { reversed(piece) }, k));
        }
    }
    // a stretch drawn twice the same way round (two contours sharing an edge, both filled on the same side: two
    // pieces that lie on one another before rounding) is one boundary piece; two pieces that only round onto the same
    // grid piece both stay, so every grid point keeps as many pieces going out as coming in
    let mut once: Vec<(CurveSegment, usize)> = Vec::with_capacity(boundary.len());
    for (s, k) in boundary {
        if !once
            .iter()
            .any(|&(o, m)| o == s && coincident(&segs[m], &segs[k]).is_some())
        {
            once.push((s, k));
        }
    }
    let once: Vec<CurveSegment> = once.into_iter().map(|(s, _)| s).collect();
    let boundary = net_by_direction(&once).ok_or(UnionError::RoundingCrossed { ch })?;
    // the rounding check: no two boundary pieces may cross away from their shared ends
    let bp: Vec<Piece> = boundary.iter().map(Piece::of).collect();
    for i in 0..bp.len() {
        for j in i + 1..bp.len() {
            if !overlaps(bp[i].bbox(), bp[j].bbox()) {
                continue;
            }
            if coincident(&boundary[i], &boundary[j]).is_some() {
                if share_a_stretch(&boundary[i], &boundary[j]) {
                    return Err(UnionError::RoundingCrossed { ch });
                }
                continue;
            }
            // the only meeting allowed is at an end both pieces have: a vertex that moved in the rounding can land
            // on (or across) a neighbour, which then meets it next to one piece's end only
            let (si, sj) = (&boundary[i], &boundary[j]);
            let shared = |p: [i32; 2]| {
                (p == si.start() || p == si.end()) && (p == sj.start() || p == sj.end())
            };
            if let (CurveSegment::Line(a, b), CurveSegment::Line(c, d)) = (*si, *sj) {
                if let Some(meet) = lines_meet(a, b, c, d) {
                    if meet.is_none_or(|p| !shared(p)) {
                        return Err(UnionError::RoundingCrossed { ch });
                    }
                }
                continue;
            }
            let mut found = Vec::new();
            crossings(&bp[i], &bp[j], &mut found).map_err(|()| UnionError::CurvesOverlap { ch })?;
            for (ti, _) in found {
                if !shared(snap(bp[i].at(ti))) {
                    return Err(UnionError::RoundingCrossed { ch });
                }
            }
        }
    }
    // 4. join end to start (the piece whose start is the current end; the first such in order)
    let mut used = alloc::vec![false; boundary.len()];
    let mut contours: Vec<Vec<CurveSegment>> = Vec::new();
    for first in 0..boundary.len() {
        if used[first] {
            continue;
        }
        used[first] = true;
        let mut contour = alloc::vec![boundary[first]];
        let start = boundary[first].start();
        let mut end = boundary[first].end();
        while end != start {
            let Some(next) = (0..boundary.len()).find(|&k| !used[k] && boundary[k].start() == end)
            else {
                return Err(UnionError::OpenBoundary { ch });
            };
            used[next] = true;
            contour.push(boundary[next]);
            end = boundary[next].end();
        }
        contours.push(contour);
    }
    CurveGlyph::new(ch, contours, glyph.advance()).map_err(|_| UnionError::OpenBoundary { ch })
}

#[cfg(test)]
mod tests {
    use super::*;
    use CurveSegment::Line;

    #[test]
    fn collapsed_pieces_add_up_by_direction() {
        let (a, b) = ([0, 0], [10, 3]);
        // out, in, out around a thin gap: one piece stays, the way of the two
        assert_eq!(
            net_by_direction(&[Line(a, b), Line(b, a), Line(a, b)]),
            Some(alloc::vec![Line(a, b)])
        );
        assert_eq!(
            net_by_direction(&[Line(b, a), Line(a, b)]),
            Some(Vec::new())
        );
        assert_eq!(net_by_direction(&[Line(a, b), Line(a, b)]), None);
        assert_eq!(
            net_by_direction(&[Line(a, b), Line(b, [0, 7])]),
            Some(alloc::vec![Line(a, b), Line(b, [0, 7])])
        );
    }

    #[test]
    fn a_point_goes_to_the_pixel_that_holds_it() {
        // floor(v + 1/2), negative coordinates included: -0.5 is in the pixel of 0, 0.5 in the pixel of 1
        assert_eq!(snap([-0.5, 0.5]), [0, 1]);
        assert_eq!(snap([-1.5, -0.49]), [-1, 0]);
        assert_eq!(snap([-0.51, 2.5]), [-1, 3]);
        // two lines crossing exactly at (0.5, 0.5) and at (-0.5, -0.5): the same rule, in integers
        assert_eq!(
            line_crossing([-1, -1], [2, 2], [-1, 2], [2, -1]).map(|c| c.2),
            Some([1, 1])
        );
        assert_eq!(
            line_crossing([-2, -2], [1, 1], [-2, 1], [1, -2]).map(|c| c.2),
            Some([0, 0])
        );
        // the pixel of every crossing holds the crossing: the line meets that pixel
        let (a, b) = ([-2, -2], [1, 1]);
        assert!(line_in_pixel(a, b, [0, 0]).is_some());
        assert!(line_in_pixel(a, b, [-1, 0]).is_none());
        // a line through a pixel's corner point (1.5, 2.5 belongs to pixel (2, 3)) touches that pixel at one point
        assert!(line_in_pixel([0, 4], [3, 1], [2, 3]).is_some());
        assert!(line_in_pixel([0, 4], [3, 1], [1, 3]).is_some());
    }
}
