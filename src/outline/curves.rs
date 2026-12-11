//! Glyph outlines kept as lines and quadratic curves on an integer grid of [`GRID_PER_EM`] steps per em.
//!
//! The web drawing of whole glyphs reads curves, not polylines: [`CurveGlyph`] is the outline as the font draws it
//! (TrueType's quadratics, with every on-curve point and control point on the grid), each contour closed.
//!
//! [`CurveGlyph::monotone`] cuts every quadratic at the interior extremes of x and of y, so every piece runs one
//! way in x and one way in y (a line through a pixel edge meets it at most once). The cut points and the new
//! control points lie off the grid; each is rounded to the nearest grid point, and the control point of a piece
//! is then kept inside the box of the piece's two ends (which keeps the piece monotone). All arithmetic is `f64`
//! `+ - * /` (correctly rounded on every platform), so the same glyph gives the same pieces everywhere.
//!
//! How far rounding moves the outline: every point of a piece moves by at most half a grid step in x and in y
//! (the nearest grid point), and a point of a quadratic is a convex combination of its three points, so every
//! point of the curve moves by at most half a grid step in x and in y ([`MONOTONE_MOVE_GRID`]).
//!
//! Author: Moroya Sakamoto

extern crate alloc;
use alloc::vec::Vec;

/// Grid steps per em (a font of 2048 units per em lands on even steps, one of 1000 on 4.096 steps per unit)
pub const GRID_PER_EM: i32 = 4096;

/// The most a point of a [`CurveGlyph::monotone`] piece lies from the curve it was cut from, in grid steps, in x
/// and in y each
pub const MONOTONE_MOVE_GRID: f64 = 0.5;

/// The largest coordinate magnitude a curve point may have, in grid steps (8 em either way: far outside any
/// glyph box, and small enough that every product in the cutting fits an `f64` exactly)
pub const MAX_GRID_COORD: i32 = 8 * GRID_PER_EM;

/// One piece of a closed contour, points in grid steps
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CurveSegment {
    /// A straight piece from the first point to the second
    Line([i32; 2], [i32; 2]),
    /// A quadratic piece: start, control, end
    Quad([i32; 2], [i32; 2], [i32; 2]),
}

impl CurveSegment {
    /// The piece's first point
    #[must_use]
    pub const fn start(&self) -> [i32; 2] {
        match *self {
            Self::Line(a, _) | Self::Quad(a, _, _) => a,
        }
    }

    /// The piece's last point
    #[must_use]
    pub const fn end(&self) -> [i32; 2] {
        match *self {
            Self::Line(_, b) | Self::Quad(_, _, b) => b,
        }
    }
}

/// Why a [`CurveGlyph`] was not made
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CurveError {
    /// A contour has no piece
    EmptyContour {
        /// index of the contour
        contour: usize,
    },
    /// A piece does not start where the one before it ends (or the last does not end where the first starts)
    NotClosed {
        /// index of the contour
        contour: usize,
        /// index of the piece whose start is not the previous end
        segment: usize,
    },
    /// A coordinate is beyond [`MAX_GRID_COORD`]
    OutOfRange {
        /// index of the contour
        contour: usize,
        /// index of the piece
        segment: usize,
    },
}

impl core::fmt::Display for CurveError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::EmptyContour { contour } => write!(f, "contour {contour} has no piece"),
            Self::NotClosed { contour, segment } => write!(
                f,
                "contour {contour}: piece {segment} does not start where the previous piece ends"
            ),
            Self::OutOfRange { contour, segment } => write!(
                f,
                "contour {contour}: piece {segment} has a coordinate beyond {MAX_GRID_COORD} grid steps"
            ),
        }
    }
}

/// A glyph's outline as closed contours of lines and quadratics on the grid, with its advance in grid steps
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct CurveGlyph {
    codepoint: char,
    contours: Vec<Vec<CurveSegment>>,
    advance: i32,
}

impl CurveGlyph {
    /// The glyph of `codepoint` with these contours and advance
    ///
    /// # Errors
    /// [`CurveError`] when a contour is empty, not closed, or has a coordinate beyond [`MAX_GRID_COORD`]
    pub fn new(
        codepoint: char,
        contours: Vec<Vec<CurveSegment>>,
        advance: i32,
    ) -> Result<Self, CurveError> {
        for (ci, c) in contours.iter().enumerate() {
            let Some(last) = c.last() else {
                return Err(CurveError::EmptyContour { contour: ci });
            };
            let mut prev = last.end();
            for (si, s) in c.iter().enumerate() {
                if s.start() != prev {
                    return Err(CurveError::NotClosed {
                        contour: ci,
                        segment: si,
                    });
                }
                let pts: &[[i32; 2]] = match s {
                    CurveSegment::Line(a, b) => &[*a, *b],
                    CurveSegment::Quad(a, b, d) => &[*a, *b, *d],
                };
                if pts
                    .iter()
                    .any(|p| p[0].abs() > MAX_GRID_COORD || p[1].abs() > MAX_GRID_COORD)
                {
                    return Err(CurveError::OutOfRange {
                        contour: ci,
                        segment: si,
                    });
                }
                prev = s.end();
            }
        }
        Ok(Self {
            codepoint,
            contours,
            advance,
        })
    }

    /// The character the glyph draws
    #[must_use]
    pub const fn codepoint(&self) -> char {
        self.codepoint
    }

    /// The closed contours
    #[must_use]
    pub fn contours(&self) -> &[Vec<CurveSegment>] {
        &self.contours
    }

    /// The advance, grid steps
    #[must_use]
    pub const fn advance(&self) -> i32 {
        self.advance
    }

    /// The same outline with every quadratic cut at its interior extremes of x and y, each piece monotone in x
    /// and in y (its control point inside the box of its ends); points rounded to the grid as the module says
    #[must_use]
    pub fn monotone(&self) -> Self {
        let contours = self
            .contours
            .iter()
            .map(|c| {
                let mut out = Vec::with_capacity(c.len());
                for s in c {
                    match *s {
                        CurveSegment::Line(..) => out.push(*s),
                        CurveSegment::Quad(p0, p1, p2) => split_monotone(p0, p1, p2, &mut out),
                    }
                }
                out
            })
            .collect();
        Self {
            codepoint: self.codepoint,
            contours,
            advance: self.advance,
        }
    }
}

/// The parameter in (0, 1) where the quadratic's coordinate `a b c` turns, if it does inside the piece
fn turn(a: i32, b: i32, c: i32) -> Option<f64> {
    let den = f64::from(a) - 2.0 * f64::from(b) + f64::from(c);
    if den == 0.0 {
        return None;
    }
    let t = (f64::from(a) - f64::from(b)) / den;
    (t > 0.0 && t < 1.0).then_some(t)
}

fn lerp(a: [f64; 2], b: [f64; 2], t: f64) -> [f64; 2] {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]
}

fn to_f(p: [i32; 2]) -> [f64; 2] {
    [f64::from(p[0]), f64::from(p[1])]
}

/// The nearest grid point, ties away from zero (truncation and a comparison of an exact difference: the same on
/// every platform)
#[allow(
    clippy::cast_possible_truncation,
    reason = "coordinates are within MAX_GRID_COORD plus a step, far inside i32"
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

/// A control point kept inside the box of the piece's ends (a quadratic is monotone in an axis exactly when its
/// control coordinate lies between its end coordinates)
fn clamp_control(c: [i32; 2], a: [i32; 2], b: [i32; 2]) -> [i32; 2] {
    let k = |v: i32, p: i32, q: i32| v.clamp(p.min(q), p.max(q));
    [k(c[0], a[0], b[0]), k(c[1], a[1], b[1])]
}

fn split_monotone(p0: [i32; 2], p1: [i32; 2], p2: [i32; 2], out: &mut Vec<CurveSegment>) {
    let mut ts: Vec<f64> = [turn(p0[0], p1[0], p2[0]), turn(p0[1], p1[1], p2[1])]
        .into_iter()
        .flatten()
        .collect();
    ts.sort_by(f64::total_cmp);
    ts.dedup();
    if ts.is_empty() {
        out.push(CurveSegment::Quad(p0, clamp_control(p1, p0, p2), p2));
        return;
    }
    // de Casteljau on the exact curve: every cut is made on the original quadratic, then rounded once
    let (f0, f1, f2) = (to_f(p0), to_f(p1), to_f(p2));
    let point = |t: f64| lerp(lerp(f0, f1, t), lerp(f1, f2, t), t);
    let mut start = p0;
    let mut t_prev = 0.0;
    let cuts: Vec<f64> = ts.into_iter().chain(core::iter::once(1.0)).collect();
    for t in cuts {
        let end = if t == 1.0 { p2 } else { snap(point(t)) };
        // the sub-curve between t_prev and t: its control point is where the tangents at both ends meet,
        // B(t_prev) + (t - t_prev) / 2 * B'(t_prev) = (1 - s) * L0 + s * L1 with the derivative's lerp
        let d = t - t_prev;
        let tan = |u: f64| {
            [
                2.0 * ((f1[0] - f0[0]) + ((f2[0] - f1[0]) - (f1[0] - f0[0])) * u),
                2.0 * ((f1[1] - f0[1]) + ((f2[1] - f1[1]) - (f1[1] - f0[1])) * u),
            ]
        };
        let b = point(t_prev);
        let g = tan(t_prev);
        let ctrl = snap([b[0] + g[0] * d / 2.0, b[1] + g[1] * d / 2.0]);
        if start != end {
            out.push(CurveSegment::Quad(
                start,
                clamp_control(ctrl, start, end),
                end,
            ));
        }
        start = end;
        t_prev = t;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    fn q(a: [i32; 2], b: [i32; 2], c: [i32; 2]) -> CurveSegment {
        CurveSegment::Quad(a, b, c)
    }

    fn l(a: [i32; 2], b: [i32; 2]) -> CurveSegment {
        CurveSegment::Line(a, b)
    }

    /// The signed area of a closed contour, exact for lines and quadratics: the shoelace of the ends plus, per
    /// quadratic, 2/3 of the signed triangle of its three points (the area between the chord and the curve)
    fn area(c: &[CurveSegment]) -> f64 {
        let cr = |a: [i32; 2], b: [i32; 2]| {
            f64::from(a[0]) * f64::from(b[1]) - f64::from(b[0]) * f64::from(a[1])
        };
        let mut s = 0.0;
        for seg in c {
            match *seg {
                CurveSegment::Line(a, b) => s += cr(a, b) / 2.0,
                CurveSegment::Quad(a, b, d) => {
                    s += cr(a, d) / 2.0;
                    let tri = (f64::from(b[0] - a[0]) * f64::from(d[1] - a[1])
                        - f64::from(d[0] - a[0]) * f64::from(b[1] - a[1]))
                        / 2.0;
                    s += tri * 2.0 / 3.0;
                }
            }
        }
        s
    }

    #[test]
    fn a_contour_must_close_and_stay_in_range() {
        let ok = vec![vec![
            l([0, 0], [100, 0]),
            q([100, 0], [100, 100], [0, 100]),
            l([0, 100], [0, 0]),
        ]];
        assert!(CurveGlyph::new('a', ok, 2048).is_ok());
        assert_eq!(
            CurveGlyph::new('a', vec![vec![l([0, 0], [100, 0]), l([100, 1], [0, 0])]], 0),
            Err(CurveError::NotClosed {
                contour: 0,
                segment: 1
            })
        );
        assert_eq!(
            CurveGlyph::new('a', vec![vec![l([0, 0], [100, 0])]], 0),
            Err(CurveError::NotClosed {
                contour: 0,
                segment: 0
            })
        );
        assert_eq!(
            CurveGlyph::new('a', vec![vec![]], 0),
            Err(CurveError::EmptyContour { contour: 0 })
        );
        let far = MAX_GRID_COORD + 1;
        assert_eq!(
            CurveGlyph::new('a', vec![vec![l([0, 0], [far, 0]), l([far, 0], [0, 0])]], 0),
            Err(CurveError::OutOfRange {
                contour: 0,
                segment: 0
            })
        );
    }

    #[test]
    fn every_monotone_piece_runs_one_way_and_the_contour_stays_closed() {
        // an arch whose top turns in y at t = 1/2, and an S-free bulge that turns in x and y
        let g = CurveGlyph::new(
            'n',
            vec![vec![
                q([0, 0], [100, 400], [200, 0]),
                q([200, 0], [450, -150], [100, -100]),
                l([100, -100], [0, 0]),
            ]],
            0,
        )
        .unwrap();
        let m = g.monotone();
        let c = &m.contours()[0];
        // the arch is cut once (y turns), the bulge twice (x and y both turn inside it)
        assert_eq!(c.len(), 2 + 3 + 1, "{c:?}");
        for s in c {
            if let CurveSegment::Quad(a, b, d) = *s {
                for k in 0..2 {
                    assert!(b[k] >= a[k].min(d[k]) && b[k] <= a[k].max(d[k]), "{s:?}");
                }
            }
        }
        assert!(
            CurveGlyph::new('n', m.contours().to_vec(), 0).is_ok(),
            "still closed"
        );
        // the arch's top is the exact curve point B(1/2) = (100, 200) (on the grid, no rounding)
        assert_eq!(c[0].end(), [100, 200]);
    }

    #[test]
    fn cutting_keeps_the_area_within_the_rounding_bound() {
        // every point moves at most half a step in x and in y, so the area moves at most half a step times the
        // contour's length in x plus its length in y, which the control polygon's |dx| + |dy| bounds
        let g = CurveGlyph::new(
            'n',
            vec![vec![
                q([0, 0], [100, 400], [200, 0]),
                q([200, 0], [450, -150], [100, -100]),
                l([100, -100], [0, 0]),
            ]],
            0,
        )
        .unwrap();
        let mut length = 0.0;
        for s in &g.contours()[0] {
            let pts: Vec<[i32; 2]> = match *s {
                CurveSegment::Line(a, b) => vec![a, b],
                CurveSegment::Quad(a, b, c) => vec![a, b, c],
            };
            for w in pts.windows(2) {
                length += f64::from((w[1][0] - w[0][0]).abs() + (w[1][1] - w[0][1]).abs());
            }
        }
        let before = area(&g.contours()[0]);
        let after = area(&g.monotone().contours()[0]);
        assert!(
            (before - after).abs() <= MONOTONE_MOVE_GRID * length,
            "{before} vs {after}, bound {}",
            MONOTONE_MOVE_GRID * length
        );
        // pieces already monotone are kept as they are
        let bowl = CurveGlyph::new(
            'o',
            vec![vec![
                q([0, 1000], [1000, 1000], [1000, 0]),
                q([1000, 0], [1000, -1000], [0, -1000]),
                q([0, -1000], [-1000, -1000], [-1000, 0]),
                q([-1000, 0], [-1000, 1000], [0, 1000]),
            ]],
            0,
        )
        .unwrap();
        assert_eq!(bowl.monotone(), bowl);
    }

    #[test]
    fn the_same_glyph_cuts_to_the_same_pieces() {
        let g = CurveGlyph::new(
            'z',
            vec![vec![
                q([0, 0], [333, 777], [999, 1]),
                q([999, 1], [-7, -500], [0, 0]),
            ]],
            0,
        )
        .unwrap();
        assert_eq!(g.monotone(), g.monotone());
        assert_eq!(snap([2.5, -2.5]), [3, -3]);
        assert_eq!(snap([2.4999, -0.5000001]), [2, -1]);
    }
}
