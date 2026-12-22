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
        let (d2, at) = grid.nearest(&boundary, x, y, near, &mut seen, i + 1);
        near = at;
        let d = alice_det_math::ops::sqrt64(d2);
        let wind: i32 = row.iter().filter(|c| x < c.0).map(|c| c.1).sum();
        out.push(if wind != 0 { -d } else { d });
    }
    Ok(out)
}

/// The crossings of the ray toward +x at height `y`: `(x, +1 up / −1 down)` for each edge
/// [`winding`] counts there, with the same test and the same arithmetic, so the winding number at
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

/// The boundary pieces bucketed by the cells their bounding boxes touch, for a nearest-piece
/// search that visits cells in rings around the sample and stops when no farther ring can hold a
/// nearer piece
struct PieceGrid {
    x0: f64,
    y0: f64,
    cw: f64,
    ch: f64,
    /// pieces per cell, row-major
    cells: Vec<Vec<u32>>,
    /// bounding box of each piece: (min x, min y, max x, max y)
    boxes: Vec<[f64; 4]>,
    /// `E` of the skip test in [`Self::nearest`]: `8 u M`, `M` the largest coordinate magnitude
    /// of any piece or sample (at least 1)
    slack: f64,
}

impl PieceGrid {
    /// `reach`: the largest coordinate magnitude of the samples, at least 1
    fn new(pieces: &[Seg], reach: f64) -> Self {
        let boxes: Vec<[f64; 4]> = pieces
            .iter()
            .map(|s| {
                [
                    law_min_f64(s.ax, s.bx),
                    law_min_f64(s.ay, s.by),
                    law_max_f64(s.ax, s.bx),
                    law_max_f64(s.ay, s.by),
                ]
            })
            .collect();
        let x0 = boxes.iter().map(|b| b[0]).fold(f64::INFINITY, law_min_f64);
        let y0 = boxes.iter().map(|b| b[1]).fold(f64::INFINITY, law_min_f64);
        let x1 = boxes
            .iter()
            .map(|b| b[2])
            .fold(f64::NEG_INFINITY, law_max_f64);
        let y1 = boxes
            .iter()
            .map(|b| b[3])
            .fold(f64::NEG_INFINITY, law_max_f64);
        // a flat extent still gets cells of positive size (all pieces then share a row / column)
        let cw = if x1 > x0 {
            (x1 - x0) / GRID as f64
        } else {
            1.0
        };
        let ch = if y1 > y0 {
            (y1 - y0) / GRID as f64
        } else {
            1.0
        };
        let m = boxes
            .iter()
            .flat_map(|b| b.iter())
            .fold(reach, |m, v| law_max_f64(m, v.abs()));
        let mut g = Self {
            x0,
            y0,
            cw,
            ch,
            slack: 8.0 * U * m,
            cells: alloc::vec![Vec::new(); GRID * GRID],
            boxes,
        };
        for i in 0..pieces.len() {
            let b = g.boxes[i];
            // the cells of the box's corners, each computed with rounding (so one off at most near
            // a cell edge: [`Self::nearest`] gives up a cell for that)
            let (cx0, cy0) = g.cell(b[0], b[1]);
            let (cx1, cy1) = g.cell(b[2], b[3]);
            for cy in cy0..=cy1 {
                for cx in cx0..=cx1 {
                    g.cells[cy * GRID + cx].push(i as u32);
                }
            }
        }
        g
    }

    /// The cell holding `(x, y)`, clamped into the grid
    fn cell(&self, x: f64, y: f64) -> (usize, usize) {
        // negative and NaN clamp to 0, and for v ≥ 0 truncation is the floor
        let ix = (x - self.x0) / self.cw;
        let iy = (y - self.y0) / self.ch;
        let clamp = |v: f64| {
            if v.is_nan() || v < 0.0 {
                0
            } else if v >= (GRID - 1) as f64 {
                GRID - 1
            } else {
                v as usize
            }
        };
        (clamp(ix), clamp(iy))
    }

    /// The least squared distance from `(x, y)` to any of `pieces`, the same value the full
    /// `law_min` fold over all pieces gives, and the index of a piece that has it; `start` (the
    /// previous sample's nearest piece) seeds the search
    ///
    /// A piece is skipped only when its computed `dist2` provably exceeds the best value so far,
    /// so the minimum over the pieces visited is the minimum over all of them, bit for bit. The
    /// bound, with `u = 2^-53` and `M` the largest coordinate magnitude (`slack = E = 8 u M`):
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
    /// The rings use the same bound with the gap `(r - 3) step (1 - 4 u) - E`: every point of a
    /// cell `r` rings out is at least `r - 1` cells from every point of the centre cell (the
    /// sample is no nearer than its projection into the grid, which is in the centre cell); a cell
    /// index computed with rounding is at most one off, which is given up once for the sample's
    /// cell and once for the cells a piece is registered in; and `step = min(cw, ch)` is computed
    /// within `2 u`. A piece whose box spans several cells is measured once per sample (`seen`).
    fn nearest(
        &self,
        pieces: &[Seg],
        x: f64,
        y: f64,
        start: usize,
        seen: &mut [usize],
        stamp: usize,
    ) -> (f64, usize) {
        let mut best = dist2(&pieces[start], x, y);
        seen[start] = stamp;
        let mut at = start;
        let (cx, cy) = self.cell(x, y);
        let step = law_min_f64(self.cw, self.ch) * (1.0 - 4.0 * U);
        let e = self.slack;
        let grow = 1.0 + 16.0 * U;
        for r in 0..GRID {
            if r >= 3 {
                let gap = (r - 3) as f64 * step - e;
                if gap > 0.0 && gap * gap > best * grow {
                    break;
                }
            }
            let (rx0, rx1) = (cx.saturating_sub(r), (cx + r).min(GRID - 1));
            let (ry0, ry1) = (cy.saturating_sub(r), (cy + r).min(GRID - 1));
            for gy in ry0..=ry1 {
                for gx in rx0..=rx1 {
                    // only the ring itself: the inner cells were visited at smaller r
                    if gx.abs_diff(cx) != r && gy.abs_diff(cy) != r {
                        continue;
                    }
                    for &i in &self.cells[gy * GRID + gx] {
                        let i = i as usize;
                        if seen[i] == stamp {
                            continue;
                        }
                        seen[i] = stamp;
                        let b = self.boxes[i];
                        let gx2 = law_max_f64(law_max_f64(b[0] - x, x - b[2]) - e, 0.0);
                        let gy2 = law_max_f64(law_max_f64(b[1] - y, y - b[3]) - e, 0.0);
                        if gx2 * gx2 + gy2 * gy2 > best * grow {
                            continue;
                        }
                        let d = dist2(&pieces[i], x, y);
                        if d < best {
                            at = i;
                        }
                        best = crate::law_float::law_min_f64(best, d);
                    }
                }
            }
        }
        (best, at)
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

/// Non-zero winding number at `(x, y)`: a ray toward +x, each edge crossing it upward counts +1
/// and downward −1, half-open in y so a shared vertex counts once
fn winding(segs: &[Seg], x: f64, y: f64) -> i32 {
    let mut w = 0;
    for s in segs {
        let up = s.ay <= y && s.by > y;
        let down = s.by <= y && s.ay > y;
        if up || down {
            let t = (y - s.ay) / (s.by - s.ay);
            let xc = s.ax + (s.bx - s.ax) * t;
            if x < xc {
                w += if up { 1 } else { -1 };
            }
        }
    }
    w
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
        let t = cross(cx, cy, ex, ey) / denom;
        let u = cross(cx, cy, dx, dy) / denom;
        if (-EPS..=1.0 + EPS).contains(&u) {
            push(t);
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
            // length only keeps the step finite when no other edge exists; any bound would do)
            let mut reach = (t1 - t0) * len * 0.5;
            for o in segs {
                let d2 = dist2(o, mx, my);
                if d2 > EPS * EPS {
                    reach = crate::law_float::law_min_f64(reach, alice_det_math::ops::sqrt64(d2));
                }
            }
            let e = reach * 0.25;
            let left = winding(segs, mx + nx * e, my + ny * e) != 0;
            let right = winding(segs, mx - nx * e, my - ny * e) != 0;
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
        let (fx, _) = g.cell(far.ax, far.ay);
        let (nx, _) = g.cell(near.ax, near.ay);
        assert!(
            nx.abs_diff(fx) >= 4,
            "the pair must be cells apart: {fx} vs {nx}"
        );
        let mut seen = vec![0; pieces.len()];
        let (got, at) = g.nearest(&pieces, x, y, 0, &mut seen, 1);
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
            assert_same(&g.outline(ch).unwrap(), &alloc::format!("{ch:?}"));
            n += 1;
        }
        assert_eq!(n, 76, "the letter page's distinct glyphs");
    }
}
