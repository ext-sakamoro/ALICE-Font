//! Outline → [`GlyphSdf`]: the exact signed distance to the filled region of an [`OutlineGlyph`].
//!
//! The filled region follows the **non-zero winding** rule (OpenType). The distance is measured to
//! the boundary of that region, not to every contour edge: where contours overlap (CJK glyphs
//! often draw strokes as separate overlapping contours), the edges that lie inside the region are
//! not part of its boundary and do not take part.
//!
//! # How
//!
//! 1. Every contour edge is cut at every point where another edge meets it, so no piece is crossed
//!    in its interior.
//! 2. A piece is on the boundary when the winding number is zero on exactly one of its two sides
//!    (tested just beside its midpoint, closer than any other edge).
//! 3. Each sample ([`signed_distances`]; [`rasterize`] takes its samples at the texel centres of
//!    the tile) is the distance to the nearest boundary piece, negative where the winding number
//!    is non-zero.
//!
//! All arithmetic is `f64` `+ - * /` and [`alice_det_math::ops::sqrt64`], each correctly rounded,
//! so the output is bit-identical on every platform. Values are in em units; [`rasterize`] casts
//! them to `f32` once.
//!
//! Author: Moroya Sakamoto

extern crate alloc;
use alloc::vec::Vec;

use super::OutlineGlyph;
use crate::glyph::{GlyphSdf, GLYPH_SDF_SIZE};
use crate::law_float::{law_max_f64, law_min_f64};
use crate::stroke::Point2;

/// Left edge of the tile, em
pub const TILE_EM_LEFT: f32 = 0.0;
/// Right edge of the tile, em
pub const TILE_EM_RIGHT: f32 = 1.0;
/// Bottom edge of the tile, em (the baseline is em y = 0)
pub const TILE_EM_BOTTOM: f32 = -0.2;
/// Top edge of the tile, em
pub const TILE_EM_TOP: f32 = 0.9;

/// Most points (over all contours) [`rasterize`] accepts
///
/// Finding where the edges meet is O(E²) in the number of edges E.
pub const RASTER_MAX_POINTS: usize = 4096;

/// Most edge pieces (the edges cut at every point where they meet another) [`rasterize`] accepts
///
/// Each piece is classified in O(E) and each sample measures O(pieces), so the pieces bound the
/// cost of an outline whose edges cross many times; an outline with fewer crossings has about one
/// piece per edge.
pub const RASTER_MAX_PIECES: usize = 8192;

/// Most contours [`rasterize`] accepts
pub const RASTER_MAX_CONTOURS: usize = 256;

/// Why [`rasterize`] refused an outline
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum RasterizeError {
    /// A coordinate is NaN or infinite
    NonFinite {
        /// index of the contour
        contour: usize,
        /// index of the point in that contour
        point: usize,
    },
    /// The advance is NaN or infinite
    NonFiniteAdvance,
    /// A coordinate of a point given to [`signed_distances`] is NaN, infinite, or beyond
    /// `f32::MAX` in magnitude (the range of the outline's own coordinates, where no square
    /// overflows)
    UnusableSample {
        /// index of the point
        index: usize,
    },
    /// More points than [`RASTER_MAX_POINTS`]
    TooManyPoints {
        /// points in the outline
        points: usize,
        /// the cap
        max: usize,
    },
    /// More contours than [`RASTER_MAX_CONTOURS`]
    TooManyContours {
        /// contours in the outline
        contours: usize,
        /// the cap
        max: usize,
    },
    /// More edge pieces than [`RASTER_MAX_PIECES`] (the edges cross too many times)
    TooManyPieces {
        /// the cap
        max: usize,
    },
}

impl core::fmt::Display for RasterizeError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match *self {
            Self::NonFinite { contour, point } => {
                write!(
                    f,
                    "outline coordinate is not finite at contour {contour}, point {point}"
                )
            }
            Self::NonFiniteAdvance => write!(f, "outline advance is not finite"),
            Self::UnusableSample { index } => {
                write!(
                    f,
                    "sample point {index} is not finite or is beyond f32::MAX"
                )
            }
            Self::TooManyPoints { points, max } => {
                write!(f, "outline has {points} points, more than {max}")
            }
            Self::TooManyContours { contours, max } => {
                write!(f, "outline has {contours} contours, more than {max}")
            }
            Self::TooManyPieces { max } => {
                write!(f, "outline edges cross into more than {max} pieces")
            }
        }
    }
}

#[cfg(feature = "std")]
impl std::error::Error for RasterizeError {}

/// Two values closer than this (em) are the same point
const EPS: f64 = 1e-12;

#[derive(Clone, Copy)]
struct Seg {
    ax: f64,
    ay: f64,
    bx: f64,
    by: f64,
}

/// Rasterise an outline into a `GLYPH_SDF_SIZE`² signed distance field over the tile
/// [`TILE_EM_LEFT`, `TILE_EM_RIGHT`] × [`TILE_EM_BOTTOM`, `TILE_EM_TOP`].
///
/// Sample `(px, py)` is taken at the centre of its texel,
/// `x = LEFT + (px + 0.5) / N · (RIGHT − LEFT)`, `y = BOTTOM + (py + 0.5) / N · (TOP − BOTTOM)`;
/// row 0 is the bottom. Each contour is closed implicitly (an explicit closing point equal to the
/// first is also accepted). Negative inside, positive outside, in em. An outline with no filled
/// region gives every sample `1.0`, as [`GlyphSdf::empty`].
///
/// # Errors
///
/// [`RasterizeError`] when a coordinate or the advance is not finite, or the outline has more
/// than [`RASTER_MAX_POINTS`] points or [`RASTER_MAX_CONTOURS`] contours, or its edges cut into
/// more than [`RASTER_MAX_PIECES`] pieces. Nothing is rasterised then.
pub fn rasterize(glyph: &OutlineGlyph) -> Result<GlyphSdf, RasterizeError> {
    let mut sdf = GlyphSdf::empty();
    sdf.advance = glyph.advance;
    sdf.bbox_min = Point2::new(TILE_EM_LEFT, TILE_EM_BOTTOM);
    sdf.bbox_max = Point2::new(TILE_EM_RIGHT, TILE_EM_TOP);

    let n = GLYPH_SDF_SIZE as f64;
    let left = f64::from(TILE_EM_LEFT);
    let bottom = f64::from(TILE_EM_BOTTOM);
    let w = f64::from(TILE_EM_RIGHT) - left;
    let h = f64::from(TILE_EM_TOP) - bottom;
    let mut centres = Vec::with_capacity(GLYPH_SDF_SIZE * GLYPH_SDF_SIZE);
    for py in 0..GLYPH_SDF_SIZE {
        let y = bottom + (py as f64 + 0.5) / n * h;
        for px in 0..GLYPH_SDF_SIZE {
            let x = left + (px as f64 + 0.5) / n * w;
            centres.push([x, y]);
        }
    }
    for (texel, signed) in sdf.data.iter_mut().zip(signed_distances(glyph, &centres)?) {
        // an outline with no filled region is infinitely far everywhere: the texel keeps its 1.0
        if signed.is_finite() {
            *texel = signed as f32;
        }
    }
    Ok(sdf)
}

/// The exact signed distance (em) from each of `points` (em, `[x, y]`, the baseline at y = 0) to
/// the boundary of the filled region of `glyph`: negative inside, positive outside.
///
/// The same measurement as [`rasterize`], at the points the caller names instead of the texel
/// centres of the tile, and not narrowed to `f32`: a caller that draws a glyph at a known pixel
/// size measures at its own pixel centres, with nothing interpolated in between. The points may
/// lie anywhere, also outside the tile, in any order; the order does not change a value. Runs of
/// points with the same y are measured faster than points whose y keeps changing.
///
/// The result has one distance per point, in the order of `points`. An outline with no filled
/// region gives `f64::INFINITY` for every point.
///
/// # Errors
///
/// As [`rasterize`], and [`RasterizeError::UnusableSample`] when a point is not finite or is
/// beyond `f32::MAX` in magnitude. Nothing is measured then.
///
/// # Example
///
/// ```
/// use alice_font::outline::{signed_distances, OutlineGlyph};
///
/// let square = OutlineGlyph {
///     codepoint: '\u{25A0}',
///     contours: vec![vec![[0.25, 0.0], [0.75, 0.0], [0.75, 0.5], [0.25, 0.5]]],
///     advance: 1.0,
/// };
/// let d = signed_distances(&square, &[[0.5, 0.25], [1.0, 0.25]])?;
/// assert_eq!(d, [-0.25, 0.25]);
/// # Ok::<(), alice_font::outline::RasterizeError>(())
/// ```
pub fn signed_distances(
    glyph: &OutlineGlyph,
    points: &[[f64; 2]],
) -> Result<Vec<f64>, RasterizeError> {
    check(glyph)?;
    let limit = f64::from(f32::MAX);
    let usable = |v: f64| v.abs() <= limit;
    if let Some(index) = points.iter().position(|p| !(usable(p[0]) && usable(p[1]))) {
        return Err(RasterizeError::UnusableSample { index });
    }
    let segs = segments(glyph);
    let boundary = boundary_pieces(&segs)?;
    if boundary.is_empty() {
        return Ok(alloc::vec![f64::INFINITY; points.len()]);
    }

    let reach = points
        .iter()
        .flatten()
        .fold(1.0, |m, v| law_max_f64(m, v.abs()));
    let grid = PieceGrid::new(&boundary, reach);
    let mut out = Vec::with_capacity(points.len());
    let mut row = Vec::new();
    let mut row_y = None;
    let mut near = 0usize;
    // the point each piece was last measured for (its index + 1; 0 before any)
    let mut seen = alloc::vec![0usize; boundary.len()];
    for (i, &[x, y]) in points.iter().enumerate() {
        if row_y != Some(y) {
            row_crossings(&segs, y, &mut row);
            row_y = Some(y);
        }
        // the previous point's nearest piece bounds the search; it is found again if none is nearer
        let bound = dist2(&boundary[near], x, y);
        let found = grid.nearest(&boundary, [x, y], bound, -1.0, &mut seen, i + 1);
        let (d2, at) = found.unwrap_or((bound, near));
        near = at;
        let d = alice_det_math::ops::sqrt64(d2);
        let wind: i32 = row.iter().filter(|c| x < c.0).map(|c| c.1).sum();
        out.push(if wind != 0 { -d } else { d });
    }
    Ok(out)
}

/// The crossings of the ray toward +x at height `y`: `(x, +1 up / −1 down)` for each edge
/// [`crossing`] counts there, with the same test and the same arithmetic, so the winding number at
/// `(x, y)` is the sum of the signs of the crossings right of `x` (an integer sum, so in any order)
fn row_crossings(segs: &[Seg], y: f64, out: &mut Vec<(f64, i32)>) {
    out.clear();
    for s in segs {
        let up = s.ay <= y && s.by > y;
        let down = s.by <= y && s.ay > y;
        if up || down {
            let t = (y - s.ay) / (s.by - s.ay);
            let xc = s.ax + (s.bx - s.ax) * t;
            out.push((xc, if up { 1 } else { -1 }));
        }
    }
}

/// The unit roundoff of `f64` (2^-53)
const U: f64 = f64::EPSILON / 2.0;

/// Cells per side of [`PieceGrid`]
const GRID: usize = 16;

/// A bounding box: (min x, min y, max x, max y)
type Bounds = [f64; 4];

const NOWHERE: Bounds = [
    f64::INFINITY,
    f64::INFINITY,
    f64::NEG_INFINITY,
    f64::NEG_INFINITY,
];

fn around(a: Bounds, b: Bounds) -> Bounds {
    [
        law_min_f64(a[0], b[0]),
        law_min_f64(a[1], b[1]),
        law_max_f64(a[2], b[2]),
        law_max_f64(a[3], b[3]),
    ]
}

fn bounds(s: &Seg) -> Bounds {
    around([s.ax, s.ay, s.ax, s.ay], [s.bx, s.by, s.bx, s.by])
}

/// One axis of an extent cut into equal cells
struct Cells {
    low: f64,
    width: f64,
    count: usize,
}

impl Cells {
    fn new(low: f64, high: f64, count: usize) -> Self {
        // a flat extent still gets cells of positive size (everything then shares one)
        let width = if high > low {
            (high - low) / count as f64
        } else {
            1.0
        };
        Self { low, width, count }
    }

    /// The cell holding `v`, clamped into the extent. Each step rounds without changing the order,
    /// so `a <= b` gives `at(a) <= at(b)`: two ranges that meet have a cell in common.
    fn at(&self, v: f64) -> usize {
        let i = (v - self.low) / self.width;
        // negative and NaN clamp to 0, and for i ≥ 0 truncation is the floor
        if i.is_nan() || i < 0.0 {
            0
        } else if i >= (self.count - 1) as f64 {
            self.count - 1
        } else {
            i as usize
        }
    }
}

/// The pieces bucketed by the cells their bounding boxes touch, for a nearest-piece search that
/// looks only at the cells that can hold a piece within a known bound
struct PieceGrid {
    columns: Cells,
    rows: Cells,
    /// pieces per cell, row-major, and what is around all of them
    cells: Vec<(Bounds, Vec<u32>)>,
    /// bounding box of each piece
    boxes: Vec<Bounds>,
    /// `E` of the skip test in [`Self::nearest`]: `8 u M`, `M` the largest coordinate magnitude
    /// of any piece or sample (at least 1)
    slack: f64,
}

impl PieceGrid {
    /// `reach`: the largest coordinate magnitude of the samples, at least 1
    fn new(pieces: &[Seg], reach: f64) -> Self {
        let boxes: Vec<Bounds> = pieces.iter().map(bounds).collect();
        let [x0, y0, x1, y1] = boxes.iter().copied().fold(NOWHERE, around);
        let m = boxes
            .iter()
            .flatten()
            .fold(reach, |m, v| law_max_f64(m, v.abs()));
        let mut g = Self {
            columns: Cells::new(x0, x1, GRID),
            rows: Cells::new(y0, y1, GRID),
            slack: 8.0 * U * m,
            cells: alloc::vec![(NOWHERE, Vec::new()); GRID * GRID],
            boxes,
        };
        for (i, &b) in g.boxes.iter().enumerate() {
            for cy in g.rows.at(b[1])..=g.rows.at(b[3]) {
                for cx in g.columns.at(b[0])..=g.columns.at(b[2]) {
                    let cell = &mut g.cells[cy * GRID + cx];
                    cell.0 = around(cell.0, b);
                    cell.1.push(i as u32);
                }
            }
        }
        g
    }

    /// The least squared distance above `over` from `at` to any of `pieces`, the same value the
    /// full `law_min` fold over them gives, and the index of a piece that has it. Where that value
    /// is above `bound`, the answer is some larger distance or `None` instead.
    ///
    /// A piece is skipped only when its computed `dist2` provably exceeds `bound` or the best value
    /// so far, so up to `bound` the minimum over the pieces visited is the minimum over all of
    /// them, bit for bit. The skip test, with `u = 2^-53` and `M` the largest coordinate magnitude
    /// (`slack = E = 8 u M`):
    /// - `dist2` measures from the sample to the point `ax + dx t` with `t` in `[0, 1]`; `dx = bx -
    ///   ax` and `dx t` each round by at most `2 u M` (`|bx - ax|` can reach `2 M` when the piece
    ///   straddles 0) and the add by `u M`, so that point lies within `5 u M` of the piece's
    ///   bounding box on each axis; the box gap computed here (`b0 - x` etc.) is within `2 u M` of
    ///   the exact one, so the computed `|qx| ≥ (gap_x - 7 u M)(1 - u)`, likewise for y, and
    ///   `7 u M ≤ E`.
    /// - The squares and their sum lose at most a factor `(1 - u)^2` more, so the computed
    ///   `dist2 ≥ ((gap_x - E)₊² + (gap_y - E)₊²)(1 - u)^4`; computing that sum `S` here (the
    ///   subtraction of `E`, the squares, the sum) gains at most `(1 + u)^4`, and `best · grow`
    ///   itself rounds down by at most `(1 - u)`.
    /// - Hence `S > fl(best (1 + 16 u))` implies `dist2 ≥ best (1 + 16 u)(1 - u)^5 / (1 + u)^4`,
    ///   which is about `best (1 + 7 u)`, so `dist2 > best`.
    ///
    /// The gap to what is around a cell's pieces is no larger than the gap to any of them, and each
    /// step from the gap to `S` keeps the order, so the same test skips a whole cell.
    ///
    /// The cells looked at are those of the square `at ± r`, `r = √bound (1 + 32 u) + 2 E`. A piece
    /// whose box meets that square shares a cell with it ([`Cells::at`]). One whose box does not
    /// has a gap above `r` less the rounding of `at ± r` (below `E`) on some axis, so
    /// `S > bound (1 + 16 u)`. A piece in several cells is measured once per sample (`seen`).
    fn nearest(
        &self,
        pieces: &[Seg],
        [x, y]: [f64; 2],
        bound: f64,
        over: f64,
        seen: &mut [usize],
        stamp: usize,
    ) -> Option<(f64, usize)> {
        let (e, grow) = (self.slack, 1.0 + 16.0 * U);
        let r = alice_det_math::ops::sqrt64(bound) * (1.0 + 32.0 * U) + 2.0 * e;
        let beyond = |b: &Bounds, best: f64| {
            let gx = law_max_f64(law_max_f64(b[0] - x, x - b[2]) - e, 0.0);
            let gy = law_max_f64(law_max_f64(b[1] - y, y - b[3]) - e, 0.0);
            gx * gx + gy * gy > best * grow
        };
        let (mut best, mut found) = (bound, None);
        let columns = self.columns.at(x - r)..=self.columns.at(x + r);
        for cy in self.rows.at(y - r)..=self.rows.at(y + r) {
            for (around, here) in &self.cells[cy * GRID..][columns.clone()] {
                if here.is_empty() || beyond(around, best) {
                    continue;
                }
                for &i in here {
                    let i = i as usize;
                    if seen[i] == stamp {
                        continue;
                    }
                    seen[i] = stamp;
                    if beyond(&self.boxes[i], best) {
                        continue;
                    }
                    let d = dist2(&pieces[i], x, y);
                    if d > over && found.is_none_or(|(least, _)| d < least) {
                        found = Some((d, i));
                        best = law_min_f64(best, d);
                    }
                }
            }
        }
        found
    }
}

/// The edges bucketed by the heights they span, for the winding number at a point
struct Heights<'a> {
    segs: &'a [Seg],
    rows: Cells,
    /// the edges that reach into each row
    edges: Vec<Vec<u32>>,
}

impl<'a> Heights<'a> {
    fn new(segs: &'a [Seg]) -> Self {
        let [_, y0, _, y1] = segs.iter().map(bounds).fold(NOWHERE, around);
        let rows = Cells::new(y0, y1, 4 * GRID);
        let mut edges = alloc::vec![Vec::new(); rows.count];
        for (i, b) in segs.iter().map(bounds).enumerate() {
            for row in &mut edges[rows.at(b[1])..=rows.at(b[3])] {
                row.push(i as u32);
            }
        }
        Self { segs, rows, edges }
    }

    /// The winding number at `(x, y)`, the sum of [`crossing`] over all edges: an edge that counts spans `y`, so it is in the row of `y`
    fn winding(&self, x: f64, y: f64) -> i32 {
        let row = &self.edges[self.rows.at(y)];
        row.iter()
            .map(|&i| crossing(&self.segs[i as usize], x, y))
            .sum()
    }
}

/// Refuse what cannot be rasterised correctly or in bounded time
fn check(glyph: &OutlineGlyph) -> Result<(), RasterizeError> {
    if glyph.contours.len() > RASTER_MAX_CONTOURS {
        return Err(RasterizeError::TooManyContours {
            contours: glyph.contours.len(),
            max: RASTER_MAX_CONTOURS,
        });
    }
    let points = glyph.total_points();
    if points > RASTER_MAX_POINTS {
        return Err(RasterizeError::TooManyPoints {
            points,
            max: RASTER_MAX_POINTS,
        });
    }
    if !glyph.advance.is_finite() {
        return Err(RasterizeError::NonFiniteAdvance);
    }
    for (contour, c) in glyph.contours.iter().enumerate() {
        if let Some(point) = c
            .iter()
            .position(|p| !(p[0].is_finite() && p[1].is_finite()))
        {
            return Err(RasterizeError::NonFinite { contour, point });
        }
    }
    Ok(())
}

/// The edges of all contours (each closed), without zero-length edges
fn segments(glyph: &OutlineGlyph) -> Vec<Seg> {
    let mut out = Vec::new();
    for c in &glyph.contours {
        if c.len() < 2 {
            continue;
        }
        for i in 0..c.len() {
            let a = c[i];
            let b = c[(i + 1) % c.len()];
            let s = Seg {
                ax: f64::from(a[0]),
                ay: f64::from(a[1]),
                bx: f64::from(b[0]),
                by: f64::from(b[1]),
            };
            if s.ax != s.bx || s.ay != s.by {
                out.push(s);
            }
        }
    }
    out
}

/// What edge `s` adds to the winding number at `(x, y)`: a ray toward +x, crossed by the edge
/// upward counts +1 and downward −1, half-open in y so a shared vertex counts once
fn crossing(s: &Seg, x: f64, y: f64) -> i32 {
    let up = s.ay <= y && s.by > y;
    let down = s.by <= y && s.ay > y;
    if up || down {
        let t = (y - s.ay) / (s.by - s.ay);
        let xc = s.ax + (s.bx - s.ax) * t;
        if x < xc {
            return if up { 1 } else { -1 };
        }
    }
    0
}

/// Non-zero winding number at `(x, y)`: every edge asked
#[cfg(test)]
fn winding(segs: &[Seg], x: f64, y: f64) -> i32 {
    segs.iter().map(|s| crossing(s, x, y)).sum()
}

fn cross(ax: f64, ay: f64, bx: f64, by: f64) -> f64 {
    ax * by - ay * bx
}

/// Squared distance from `(x, y)` to segment `s`
fn dist2(s: &Seg, x: f64, y: f64) -> f64 {
    let dx = s.bx - s.ax;
    let dy = s.by - s.ay;
    let len2 = dx * dx + dy * dy;
    let t = crate::law_float::law_clamp_f64(((x - s.ax) * dx + (y - s.ay) * dy) / len2, 0.0, 1.0);
    let ex = x - (s.ax + dx * t);
    let ey = y - (s.ay + dy * t);
    ex * ex + ey * ey
}

/// Parameters in (0, 1) where `other` meets `s`: a crossing, an endpoint of one on the other, or
/// the ends of a collinear overlap
fn cuts(s: &Seg, other: &Seg, out: &mut Vec<f64>) {
    let dx = s.bx - s.ax;
    let dy = s.by - s.ay;
    let ex = other.bx - other.ax;
    let ey = other.by - other.ay;
    let cx = other.ax - s.ax;
    let cy = other.ay - s.ay;
    let len2 = dx * dx + dy * dy;
    let denom = cross(dx, dy, ex, ey);
    let mut push = |t: f64| {
        if t > EPS && t < 1.0 - EPS {
            out.push(t);
        }
    };
    if denom.abs() > EPS * EPS {
        // most pairs meet nowhere near each other, which the numerators tell without a division:
        // a rounded quotient is at most 0 when the signs differ, and at least 1 in magnitude when
        // the numerator is no smaller than the denominator, so such a `t` is never pushed
        let along = cross(cx, cy, ex, ey) * denom.signum();
        if along <= 0.0 || along >= denom.abs() {
            return;
        }
        let u = cross(cx, cy, dx, dy) / denom;
        if (-EPS..=1.0 + EPS).contains(&u) {
            push(along / denom.abs());
        }
    } else {
        // parallel: only a collinear overlap cuts, at the other's ends
        let len = alice_det_math::ops::sqrt64(len2);
        if (cross(cx, cy, dx, dy) / len).abs() <= EPS {
            push((cx * dx + cy * dy) / len2);
            push(((cx + ex) * dx + (cy + ey) * dy) / len2);
        }
    }
}

/// The pieces of the edges that lie on the boundary of the filled region
fn boundary_pieces(segs: &[Seg]) -> Result<Vec<Seg>, RasterizeError> {
    let mut out = Vec::new();
    let mut ts = Vec::new();
    let mut pieces = 0usize;
    let grid = PieceGrid::new(segs, 1.0);
    let heights = Heights::new(segs);
    let (mut seen, mut stamp) = (alloc::vec![0usize; segs.len()], 0);
    for (i, s) in segs.iter().enumerate() {
        ts.clear();
        ts.push(0.0);
        ts.push(1.0);
        for (j, o) in segs.iter().enumerate() {
            if i != j {
                cuts(s, o, &mut ts);
            }
        }
        ts.sort_by(f64::total_cmp);
        ts.dedup_by(|b, a| *b - *a <= EPS);
        pieces += ts.len() - 1;
        if pieces > RASTER_MAX_PIECES {
            return Err(RasterizeError::TooManyPieces {
                max: RASTER_MAX_PIECES,
            });
        }

        let dx = s.bx - s.ax;
        let dy = s.by - s.ay;
        let len = alice_det_math::ops::sqrt64(dx * dx + dy * dy);
        // unit normal to the left of the edge
        let nx = -dy / len;
        let ny = dx / len;
        for k in 1..ts.len() {
            let (t0, t1) = (ts[k - 1], ts[k]);
            let piece = Seg {
                ax: s.ax + dx * t0,
                ay: s.ay + dy * t0,
                bx: s.ax + dx * t1,
                by: s.ay + dy * t1,
            };
            let tm = (t0 + t1) * 0.5;
            let mx = s.ax + dx * tm;
            let my = s.ay + dy * tm;
            // step aside less than the distance to any edge not through the midpoint (the half
            // length only keeps the step finite when no other edge exists; any bound would do); an
            // edge farther than the half length does not change the step
            let half = (t1 - t0) * len * 0.5;
            stamp += 1;
            let other = grid.nearest(segs, [mx, my], half * half, EPS * EPS, &mut seen, stamp);
            let reach = other.map_or(half, |(d2, _)| {
                // the root of the least square is the least of the roots: it never falls as its
                // argument grows
                law_min_f64(half, alice_det_math::ops::sqrt64(d2))
            });
            let e = reach * 0.25;
            let left = heights.winding(mx + nx * e, my + ny * e) != 0;
            let right = heights.winding(mx - nx * e, my - ny * e) != 0;
            if left != right {
                out.push(piece);
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    /// the field as the plain definition computes it: every boundary piece for the distance and
    /// every edge for the winding number, at every sample (what [`rasterize`] did before it searched)
    fn rasterize_every_piece(glyph: &OutlineGlyph) -> GlyphSdf {
        let mut sdf = GlyphSdf::empty();
        let segs = segments(glyph);
        let boundary = boundary_pieces(&segs).unwrap();
        if boundary.is_empty() {
            return sdf;
        }
        let n = GLYPH_SDF_SIZE as f64;
        let left = f64::from(TILE_EM_LEFT);
        let bottom = f64::from(TILE_EM_BOTTOM);
        let w = f64::from(TILE_EM_RIGHT) - left;
        let h = f64::from(TILE_EM_TOP) - bottom;
        for py in 0..GLYPH_SDF_SIZE {
            let y = bottom + (py as f64 + 0.5) / n * h;
            for px in 0..GLYPH_SDF_SIZE {
                let x = left + (px as f64 + 0.5) / n * w;
                let d2 = boundary
                    .iter()
                    .map(|s| dist2(s, x, y))
                    .fold(f64::INFINITY, crate::law_float::law_min_f64);
                let d = alice_det_math::ops::sqrt64(d2);
                let signed = if winding(&segs, x, y) != 0 { -d } else { d };
                sdf.data[py * GLYPH_SDF_SIZE + px] = signed as f32;
            }
        }
        sdf
    }

    /// [`cuts`] and [`boundary_pieces`] as they are defined: both quotients of every pair, and the
    /// root of every distance
    fn every_pair_pieces(segs: &[Seg]) -> Vec<Seg> {
        let mut out = Vec::new();
        for (i, s) in segs.iter().enumerate() {
            let (dx, dy) = (s.bx - s.ax, s.by - s.ay);
            let len2 = dx * dx + dy * dy;
            let len = alice_det_math::ops::sqrt64(len2);
            let mut ts = vec![0.0, 1.0];
            for (_, o) in segs.iter().enumerate().filter(|(j, _)| *j != i) {
                let (ex, ey) = (o.bx - o.ax, o.by - o.ay);
                let (cx, cy) = (o.ax - s.ax, o.ay - s.ay);
                let denom = cross(dx, dy, ex, ey);
                let mut met = Vec::new();
                if denom.abs() > EPS * EPS {
                    let u = cross(cx, cy, dx, dy) / denom;
                    if (-EPS..=1.0 + EPS).contains(&u) {
                        met.push(cross(cx, cy, ex, ey) / denom);
                    }
                } else if (cross(cx, cy, dx, dy) / len).abs() <= EPS {
                    met.push((cx * dx + cy * dy) / len2);
                    met.push(((cx + ex) * dx + (cy + ey) * dy) / len2);
                }
                ts.extend(met.into_iter().filter(|&t| t > EPS && t < 1.0 - EPS));
            }
            ts.sort_by(f64::total_cmp);
            ts.dedup_by(|b, a| *b - *a <= EPS);
            for w in ts.windows(2) {
                let tm = (w[0] + w[1]) * 0.5;
                let (mx, my) = (s.ax + dx * tm, s.ay + dy * tm);
                let mut reach = (w[1] - w[0]) * len * 0.5;
                for o in segs {
                    let d2 = dist2(o, mx, my);
                    if d2 > EPS * EPS {
                        reach = law_min_f64(reach, alice_det_math::ops::sqrt64(d2));
                    }
                }
                let (nx, ny, e) = (-dy / len, dx / len, reach * 0.25);
                let left = winding(segs, mx + nx * e, my + ny * e) != 0;
                let right = winding(segs, mx - nx * e, my - ny * e) != 0;
                if left != right {
                    out.push(Seg {
                        ax: s.ax + dx * w[0],
                        ay: s.ay + dy * w[0],
                        bx: s.ax + dx * w[1],
                        by: s.ay + dy * w[1],
                    });
                }
            }
        }
        out
    }

    /// The number of pieces, after each was compared with the plain definition's, bit for bit and
    /// in order
    fn same_pieces(glyph: &OutlineGlyph, what: &str) -> usize {
        let bits = |pieces: Vec<Seg>| -> Vec<[u64; 4]> {
            let of = |s: &Seg| [s.ax, s.ay, s.bx, s.by].map(f64::to_bits);
            pieces.iter().map(of).collect()
        };
        let segs = segments(glyph);
        let got = bits(boundary_pieces(&segs).unwrap());
        assert_eq!(got, bits(every_pair_pieces(&segs)), "{what}");
        got.len()
    }

    #[test]
    fn the_pieces_are_bit_identical_to_those_of_every_pair() {
        let mut r = Lcg(0x91EC);
        let (mut whole, mut pieces, mut edges) = (0, 0, 0);
        // corners on a coarse grid give shared corners, collinear overlaps and ends on edges;
        // corners anywhere give crossings
        for k in 0..400 {
            let coarse = k % 2 == 0;
            let contours = (0..1 + k % 3)
                .map(|_| {
                    let n = 3 + (r.next() * 12.0) as usize;
                    let mut at = || {
                        let v = r.next();
                        if coarse {
                            (v * 6.0).floor() / 8.0
                        } else {
                            v * 1.4 - 0.3
                        }
                    };
                    (0..n).map(|_| [at(), at()]).collect()
                })
                .collect();
            let g = glyph(contours);
            let n = same_pieces(&g, &alloc::format!("shape {k}"));
            edges += segments(&g).len();
            pieces += n;
            whole += usize::from(n > 0);
        }
        // the shapes are cut: more pieces than edges, although those inside the filling are gone
        assert!(whole > 350 && pieces > edges, "{whole} {pieces} {edges}");
    }

    fn assert_same(glyph: &OutlineGlyph, what: &str) {
        let fast = rasterize(glyph).unwrap();
        let every = rasterize_every_piece(glyph);
        for (i, (a, b)) in fast.data.iter().zip(&every.data).enumerate() {
            assert_eq!(a.to_bits(), b.to_bits(), "{what}: sample {i}: {a} vs {b}");
        }
    }

    fn glyph(contours: Vec<Vec<[f32; 2]>>) -> OutlineGlyph {
        OutlineGlyph {
            codepoint: 'x',
            contours,
            advance: 1.0,
        }
    }

    /// a deterministic sequence in [0, 1) (no dependency on a random crate)
    struct Lcg(u64);
    impl Lcg {
        fn next(&mut self) -> f32 {
            self.0 = self
                .0
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (self.0 >> 40) as f32 / (1u64 << 24) as f32
        }
    }

    #[test]
    fn the_searched_field_is_bit_identical_to_the_every_piece_field() {
        // shapes: a square, a square with a hole, two overlapping squares (pieces inside the
        // filled region are not boundary), a thin sliver, a shape far outside the tile, a single
        // vertical line pair (a flat grid extent in x), and many random polygons
        let sq =
            |x0: f32, y0: f32, s: f32| vec![[x0, y0], [x0 + s, y0], [x0 + s, y0 + s], [x0, y0 + s]];
        let mut cases: Vec<(&str, OutlineGlyph)> = vec![
            ("square", glyph(vec![sq(0.2, 0.1, 0.5)])),
            (
                "hole",
                glyph(vec![
                    sq(0.1, 0.0, 0.8),
                    sq(0.3, 0.2, 0.4).into_iter().rev().collect(),
                ]),
            ),
            (
                "overlap",
                glyph(vec![sq(0.1, 0.0, 0.5), sq(0.35, 0.25, 0.5)]),
            ),
            (
                "sliver",
                glyph(vec![vec![
                    [0.1, 0.30],
                    [0.9, 0.30],
                    [0.9, 0.3001],
                    [0.1, 0.3001],
                ]]),
            ),
            ("far", glyph(vec![sq(5.0, 7.0, 0.5)])),
            (
                "flat x",
                glyph(vec![vec![[0.5, -0.1], [0.5, 0.8], [0.5, 0.3]]]),
            ),
        ];
        let mut r = Lcg(0x5EED);
        for k in 0..40 {
            let contours = (0..1 + k % 3)
                .map(|_| {
                    let n = 3 + (r.next() * 12.0) as usize;
                    (0..n)
                        .map(|_| [r.next() * 1.4 - 0.2, r.next() * 1.4 - 0.4])
                        .collect()
                })
                .collect();
            cases.push(("random", glyph(contours)));
        }
        for (what, g) in &cases {
            assert_same(g, what);
        }
    }

    /// points anywhere, near and far: each distance is the every-piece value, bit for bit
    #[test]
    fn distances_at_random_points_are_bit_identical_to_the_every_piece_distances() {
        let mut r = Lcg(0xD157);
        let mut compared = 0;
        for k in 0..40 {
            let contours = (0..1 + k % 3)
                .map(|_| {
                    let n = 3 + (r.next() * 12.0) as usize;
                    (0..n)
                        .map(|_| [r.next() * 1.4 - 0.2, r.next() * 1.4 - 0.4])
                        .collect()
                })
                .collect();
            let g = glyph(contours);
            let segs = segments(&g);
            let boundary = boundary_pieces(&segs).unwrap();
            assert!(!boundary.is_empty());
            // spans of 2, 20, .. 2e6 em around the glyph
            let points: Vec<[f64; 2]> = (0..700)
                .map(|i| {
                    let span = 2.0 * [1.0, 1e1, 1e2, 1e3, 1e4, 1e5, 1e6][i % 7];
                    let mut at = || (f64::from(r.next()) - 0.5) * span + 0.4;
                    [at(), at()]
                })
                .collect();
            let got = signed_distances(&g, &points).unwrap();
            for (d, &[x, y]) in got.iter().zip(&points) {
                let d2 = boundary
                    .iter()
                    .map(|s| dist2(s, x, y))
                    .fold(f64::INFINITY, crate::law_float::law_min_f64);
                let far = alice_det_math::ops::sqrt64(d2);
                let every = if winding(&segs, x, y) != 0 { -far } else { far };
                assert_eq!(d.to_bits(), every.to_bits(), "({x}, {y}): {d} vs {every}");
                compared += 1;
            }
        }
        assert_eq!(compared, 28_000);
    }

    /// two pieces whose distances to a sample differ by 1e-12 em (far below any fixed margin one
    /// might pick), the farther one in the sample's own cell (where the search starts), the nearer
    /// one several cells away: the search must still return the nearer one's value
    #[test]
    fn a_planted_near_tie_picks_the_nearer_piece() {
        let seg = |ax, ay, bx, by| Seg { ax, ay, bx, by };
        let far = seg(0.10, 0.30 + 1e-12, 0.15, 0.30 + 1e-12);
        let near = seg(0.90, 0.30, 0.95, 0.30);
        // two tiny pieces at opposite corners only stretch the grid (both are farther than 0.7 em
        // from the sample, the planted pair about 0.425 em)
        let pieces = vec![
            far,
            near,
            seg(-0.2, -0.2, -0.19, -0.2),
            seg(1.0, 0.9, 1.0, 0.89),
        ];
        // equidistant in x from the planted pair, below them: the far one is the seed
        let (x, y) = (0.525, 0.10);
        let all: Vec<f64> = pieces.iter().map(|s| dist2(s, x, y)).collect();
        assert!(
            all[1] < all[0] && all[0] - all[1] < 1e-9,
            "planted: {all:?}"
        );
        assert!(
            all[2] > all[0] && all[3] > all[0],
            "the stretch pieces must be farther: {all:?}"
        );
        let g = PieceGrid::new(&pieces, 1.0);
        let (fx, nx) = (g.columns.at(far.ax), g.columns.at(near.ax));
        assert!(
            nx.abs_diff(fx) >= 4,
            "the pair must be cells apart: {fx} vs {nx}"
        );
        let mut seen = vec![0; pieces.len()];
        let (got, at) = g
            .nearest(&pieces, [x, y], all[0], -1.0, &mut seen, 1)
            .unwrap();
        assert_eq!(at, 1, "the nearer piece");
        assert_eq!(got.to_bits(), all[1].to_bits());
    }

    #[cfg(all(feature = "sfnt", feature = "std"))]
    #[test]
    fn the_searched_field_is_bit_identical_on_the_letter_page() {
        let dir = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tools/real-font-join/fixtures/"
        );
        let font = std::fs::read(alloc::format!("{dir}letter-subset.ttf")).unwrap();
        let text = std::fs::read_to_string(alloc::format!("{dir}letter.txt")).unwrap();
        let g = crate::outline::sfnt::SfntGlyphs::parse(&font).unwrap();
        let mut seen = alloc::collections::BTreeSet::new();
        let mut n = 0;
        for ch in text
            .chars()
            .filter(|c| !c.is_whitespace() && seen.insert(*c))
        {
            let what = alloc::format!("{ch:?}");
            assert_same(&g.outline(ch).unwrap(), &what);
            assert!(same_pieces(&g.outline(ch).unwrap(), &what) > 0);
            n += 1;
        }
        assert_eq!(n, 76, "the letter page's distinct glyphs");
    }
}
