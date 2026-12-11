//! The filled region of a [`CurveGlyph`] under the non-zero rule, as contours that do not overlap.
//!
//! Glyphs (CJK ones especially) draw strokes as separate overlapping contours. A drawing that sums each curve's
//! signed area counts an overlap twice; [`union_nonzero`] removes the overlaps once, when the glyph is built, so
//! the drawing can be the plain sum:
//!
//! 1. every quadratic is cut monotone ([`CurveGlyph::monotone`]);
//! 2. every pair of pieces is intersected (both monotone, so their boxes are their ends' boxes: the pair is cut
//!    in halves until both halves are shorter than [`CROSS_TOLERANCE_GRID`], and the crossing is the middle of
//!    the last pair of halves); each piece is cut at its crossings, the crossing point rounded to the grid once
//!    and shared by both pieces; two pieces that lie on one another along a stretch (two lines on one line, or the
//!    same quadratic twice) are cut exactly instead, each line at the other's ends inside it;
//! 3. a cut piece is on the boundary of the filled region when the winding number (of the monotone pieces,
//!    before any cut) is zero on exactly one side of the exact sub-curve it came from, [`SIDE_OFFSET_GRID`] off
//!    its middle; a boundary piece is
//!    turned so the filled side is on its left (the contour runs counter-clockwise around filled areas);
//!    a stretch kept twice the same way round is kept once;
//! 4. the boundary pieces are joined end to start into closed contours.
//!
//! What it may change, and what it refuses by name ([`UnionError`]): rounding a crossing to the grid moves it by
//! at most half a step in x and in y, so the region moves by at most half a step along every cut; when that
//! rounding makes two boundary pieces cross (the order of two nearly touching curves flips), the result is
//! refused ([`UnionError::RoundingCrossed`]) rather than mended. A boundary that does not close (which the steps
//! above cannot produce from closed contours unless a side test was ambiguous) is refused too.
//!
//! Arithmetic: `f64` `+ - * /` and [`alice_det_math::ops::sqrt64`], each correctly rounded, in a fixed order:
//! the same glyph gives the same contours on every platform.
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
fn crossings(p: &Piece, q: &Piece, out: &mut Vec<(f64, f64)>) {
    fn go(p: &Piece, q: &Piece, pt: [f64; 2], qt: [f64; 2], depth: u32, out: &mut Vec<(f64, f64)>) {
        let (sp, sq) = (p.sub(pt[0], pt[1]), q.sub(qt[0], qt[1]));
        if !overlaps(sp.bbox(), sq.bbox()) {
            return;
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
            return;
        }
        let (pm, qm) = ((pt[0] + pt[1]) / 2.0, (qt[0] + qt[1]) / 2.0);
        for a in [[pt[0], pm], [pm, pt[1]]] {
            for b in [[qt[0], qm], [qm, qt[1]]] {
                go(p, q, a, b, depth + 1, out);
            }
        }
    }
    let mut found = Vec::new();
    go(p, q, [0.0, 1.0], [0.0, 1.0], 0, &mut found);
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

/// Where two lines not on one line meet, exactly: the parameter along each and the meeting point rounded to the
/// grid (ties away from zero), from integer cross products; `None` when they do not meet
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
    // the nearest grid point to (a * den + r * tn) / den, ties away from zero
    let round = |n: i128, d: i128| {
        if n >= 0 {
            (2 * n + d) / (2 * d)
        } else {
            -((-2 * n + d) / (2 * d))
        }
    };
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
            ((e[0] * d[0] + e[1] * d[1]) / l2).clamp(0.0, 1.0)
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

/// The nearest grid point, ties away from zero
#[allow(
    clippy::cast_possible_truncation,
    reason = "points stay within MAX_GRID_COORD plus a step, far inside i32"
)]
fn snap(p: [f64; 2]) -> [i32; 2] {
    let r = |v: f64| {
        let i = v as i32;
        let frac = v - f64::from(i);
        if frac >= 0.5 {
            i + 1
        } else if frac <= -0.5 {
            i - 1
        } else {
            i
        }
    };
    [r(p[0]), r(p[1])]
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
    let segs: Vec<CurveSegment> = mono.contours().iter().flatten().copied().collect();
    let pieces: Vec<Piece> = segs.iter().map(Piece::of).collect();
    // 2. the parameters each piece is cut at, with the shared grid point of each cut
    let mut cuts: Vec<Vec<(f64, [i32; 2])>> = alloc::vec![Vec::new(); pieces.len()];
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
            // two lines meet at a rational point, found exactly and rounded once, so lines that lie on one another
            // are cut at the same grid point where they meet a third (a crossing found by subdivision on each could
            // round to neighbouring points)
            if let (CurveSegment::Line(a, b), CurveSegment::Line(c, d)) = (segs[i], segs[j]) {
                if let Some((ti, tj, pt)) = line_crossing(a, b, c, d) {
                    cuts[i].push((ti, pt));
                    cuts[j].push((tj, pt));
                }
                continue;
            }
            let mut found = Vec::new();
            crossings(&pieces[i], &pieces[j], &mut found);
            for (ti, tj) in found {
                // both pieces are cut at the crossing's own parameters, even where it rounds onto an end of one: the
                // side test below reads the exact sub-curve between cuts, so a crossing left uncut would make it judge
                // two stretches (maybe on different sides of a neighbour) as one; a cut that rounds onto the point
                // before it leaves an empty piece, which is dropped
                let pt = snap(pieces[i].at(ti));
                cuts[i].push((ti, pt));
                cuts[j].push((tj, pt));
            }
        }
    }
    // the cut pieces on the grid
    let mut cut: Vec<(CurveSegment, usize, f64, f64)> = Vec::new();
    for (k, s) in segs.iter().enumerate() {
        let mut c = core::mem::take(&mut cuts[k]);
        c.sort_by(|x, y| x.0.total_cmp(&y.0));
        let mut start = s.start();
        let mut t_prev = 0.0;
        for (t, pt) in c.into_iter().chain(core::iter::once((1.0, s.end()))) {
            if pt != start {
                let piece = match *s {
                    CurveSegment::Line(..) => CurveSegment::Line(start, pt),
                    CurveSegment::Quad(..) => {
                        let sub = pieces[k].sub(t_prev, t);
                        CurveSegment::Quad(start, clamp_control(snap(sub.c), start, pt), pt)
                    }
                };
                cut.push((piece, k, t_prev, t));
            }
            start = pt;
            t_prev = t;
        }
    }
    // 3. keep the boundary pieces, filled side on the left: the side test runs on the exact sub-curve the cut
    // piece came from (its middle and tangent before rounding), a hair off it, against the pieces before any cut,
    // so the rounding of the ends cannot put the test point on the wrong side of a neighbouring curve
    let mut boundary: Vec<(CurveSegment, usize)> = Vec::new();
    for &(s, k, t0, t1) in &cut {
        let tm = (t0 + t1) / 2.0;
        let m = pieces[k].at(tm);
        let g = pieces[k].tangent(tm);
        let len = alice_det_math::ops::sqrt64(g[0] * g[0] + g[1] * g[1]);
        if len == 0.0 {
            continue;
        }
        // a hair off: SIDE_OFFSET_GRID, or a quarter of the way to the nearest other piece where that is closer (a
        // sliver narrower than the hair near a vertex would otherwise read as outside on both sides)
        let off = SIDE_OFFSET_GRID.min(clearance(&pieces, &segs, k, m) / 4.0);
        let n = [-g[1] / len * off, g[0] / len * off];
        let left = winding(&pieces, [m[0] + n[0], m[1] + n[1]]) != 0;
        let right = winding(&pieces, [m[0] - n[0], m[1] - n[1]]) != 0;
        match (left, right) {
            (true, false) => boundary.push((s, k)),
            (false, true) => boundary.push((
                match s {
                    CurveSegment::Line(a, b) => CurveSegment::Line(b, a),
                    CurveSegment::Quad(a, c, b) => CurveSegment::Quad(b, c, a),
                },
                k,
            )),
            _ => {}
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
    // a grid piece kept once each way round bounds nothing (a sliver the rounding closed): both go
    let mut boundary: Vec<CurveSegment> = Vec::with_capacity(once.len());
    for (s, _) in once {
        let back = match s {
            CurveSegment::Line(a, b) => CurveSegment::Line(b, a),
            CurveSegment::Quad(a, c, b) => CurveSegment::Quad(b, c, a),
        };
        if let Some(at) = boundary.iter().position(|&o| o == back) {
            boundary.swap_remove(at);
        } else {
            boundary.push(s);
        }
    }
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
            crossings(&bp[i], &bp[j], &mut found);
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
