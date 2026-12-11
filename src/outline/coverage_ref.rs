//! Reference coverage of an outline: the area of (filled region ∩ pixel) / pixel area, filled by the
//! **non-zero winding** rule (feature `coverage-reference`, for tests and test harnesses only).
//!
//! This is the yardstick a drawing is compared against, so it is computed by a method of its own, not by
//! the drawing's formula:
//!
//! 1. every quadratic is cut into `n` straight chords at `t = k / n`;
//! 2. per pixel, the x axis is cut into slabs at every chord end, every point where a chord crosses the
//!    pixel's bottom or top, and every point where two chords cross inside the pixel's height, so inside a
//!    slab no two chords cross and none enters or leaves the pixel's height;
//! 3. in a slab, the chords spanning it are ordered bottom to top at the slab's middle; walking up, each
//!    chord adds its direction (+1 when it runs toward +x, −1 toward −x) to the winding number, and every
//!    stretch with a non-zero winding number adds the area between its two chords, clamped to the pixel's
//!    height (a trapezoid: the chords are straight there and stay on one side of each pixel edge).
//!
//! Error: the chords of a quadratic `P0 P1 P2` lie within `|P0 − 2 P1 + P2| / (4 n²)` of the curve (the
//! curve's second derivative is `2 (P0 − 2 P1 + P2)` and a chord over `Δt = 1 / n` is off by at most
//! `|B''| Δt² / 8`), so the area between the curves and the chords is at most the sum over chords of that
//! distance times the chord's length ([`flattening_area_bound`]). The `f64` arithmetic adds a few ulp per
//! operation, far below that bound for the sizes used here.
//!
//! Author: Moroya Sakamoto

extern crate alloc;
use alloc::vec::Vec;

use crate::law_float::{law_max_f64, law_min_f64};

/// One piece of a closed contour, in the same units as the pixels it is measured against
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum RefSegment {
    /// A straight piece from the first point to the second
    Line([f64; 2], [f64; 2]),
    /// A quadratic piece: start, control, end
    Quad([f64; 2], [f64; 2], [f64; 2]),
}

/// A straight chord with its direction (+1 toward +x, −1 toward −x); vertical chords are dropped (they add
/// no area and never cross a vertical line in its interior)
#[derive(Debug, Clone, Copy)]
struct Chord {
    x0: f64,
    y0: f64,
    x1: f64,
    y1: f64,
    dir: i32,
}

impl Chord {
    fn new(a: [f64; 2], b: [f64; 2]) -> Option<Self> {
        if a[0] == b[0] {
            return None;
        }
        // stored left to right, the direction remembers which way the contour ran
        if a[0] < b[0] {
            Some(Self {
                x0: a[0],
                y0: a[1],
                x1: b[0],
                y1: b[1],
                dir: 1,
            })
        } else {
            Some(Self {
                x0: b[0],
                y0: b[1],
                x1: a[0],
                y1: a[1],
                dir: -1,
            })
        }
    }

    fn y_at(&self, x: f64) -> f64 {
        self.y0 + (self.y1 - self.y0) * ((x - self.x0) / (self.x1 - self.x0))
    }

    /// The x where the chord reaches height `y`, when it does strictly inside its x span
    fn x_at(&self, y: f64) -> Option<f64> {
        let (lo, hi) = if self.y0 < self.y1 {
            (self.y0, self.y1)
        } else {
            (self.y1, self.y0)
        };
        if !(y > lo && y < hi) {
            return None;
        }
        Some(self.x0 + (self.x1 - self.x0) * ((y - self.y0) / (self.y1 - self.y0)))
    }
}

fn chords(contours: &[Vec<RefSegment>], n: u32) -> Vec<Chord> {
    let mut out = Vec::new();
    for contour in contours {
        for seg in contour {
            match *seg {
                RefSegment::Line(a, b) => out.extend(Chord::new(a, b)),
                RefSegment::Quad(p0, p1, p2) => {
                    let mut prev = p0;
                    for k in 1..=n {
                        let p = if k == n {
                            p2
                        } else {
                            let t = f64::from(k) / f64::from(n);
                            let u = 1.0 - t;
                            [
                                u * u * p0[0] + 2.0 * u * t * p1[0] + t * t * p2[0],
                                u * u * p0[1] + 2.0 * u * t * p1[1] + t * t * p2[1],
                            ]
                        };
                        out.extend(Chord::new(prev, p));
                        prev = p;
                    }
                }
            }
        }
    }
    out
}

/// The most area (in squared units) by which cutting every quadratic into `n` chords can move the filled
/// region: the sum over quadratics of `n` chords × the chord-to-curve distance bound × the longest chord
#[must_use]
pub fn flattening_area_bound(contours: &[Vec<RefSegment>], n: u32) -> f64 {
    let mut bound = 0.0;
    let nf = f64::from(n.max(1));
    for contour in contours {
        for seg in contour {
            if let RefSegment::Quad(p0, p1, p2) = *seg {
                let (ax, ay) = (p0[0] - 2.0 * p1[0] + p2[0], p0[1] - 2.0 * p1[1] + p2[1]);
                // |a| ≤ |ax| + |ay| (no square root needed for a bound)
                let dev = (ax.abs() + ay.abs()) / (4.0 * nf * nf);
                // every chord is no longer than the control polygon's length / n, itself ≤ the sum of the
                // two legs' |dx| + |dy|
                let legs = (p1[0] - p0[0]).abs()
                    + (p1[1] - p0[1]).abs()
                    + (p2[0] - p1[0]).abs()
                    + (p2[1] - p1[1]).abs();
                bound += dev * legs;
            }
        }
    }
    bound
}

/// The fraction of the pixel `[x0, x1] × [y0, y1]` covered by the outline under the non-zero rule,
/// quadratics cut into `n` chords each
#[must_use]
pub fn pixel_coverage(contours: &[Vec<RefSegment>], pixel: [f64; 4], n: u32) -> f64 {
    let all = chords(contours, n.max(1));
    coverage_of(&all, pixel)
}

/// The coverage of every pixel of a `width × height` image whose pixel `(i, j)` is
/// `[i, i + 1] × [j, j + 1]` in the outline's units (row 0 at the bottom), row-major
#[must_use]
pub fn coverage_image(contours: &[Vec<RefSegment>], width: u32, height: u32, n: u32) -> Vec<f64> {
    let all = chords(contours, n.max(1));
    let mut out = Vec::with_capacity((width as usize) * (height as usize));
    for j in 0..height {
        for i in 0..width {
            let (x0, y0) = (f64::from(i), f64::from(j));
            out.push(coverage_of(&all, [x0, y0, x0 + 1.0, y0 + 1.0]));
        }
    }
    out
}

fn coverage_of(all: &[Chord], [px0, py0, px1, py1]: [f64; 4]) -> f64 {
    // the chords that span part of the pixel's x range; those wholly above the pixel never change a
    // winding number inside it (the walk goes up from below), so they are dropped too
    let strip: Vec<Chord> = all
        .iter()
        .copied()
        .filter(|c| c.x1 > px0 && c.x0 < px1 && law_min_f64(c.y0, c.y1) < py1)
        .collect();
    if strip.is_empty() {
        return 0.0;
    }
    let mut xs: Vec<f64> = alloc::vec![px0, px1];
    let inside = |x: f64| x > px0 && x < px1;
    for c in &strip {
        for x in [c.x0, c.x1] {
            if inside(x) {
                xs.push(x);
            }
        }
        for y in [py0, py1] {
            if let Some(x) = c.x_at(y) {
                if inside(x) {
                    xs.push(x);
                }
            }
        }
    }
    for (i, a) in strip.iter().enumerate() {
        for b in &strip[i + 1..] {
            if let Some(x) = crossing(a, b) {
                if inside(x) {
                    let y = a.y_at(x);
                    if y > py0 && y < py1 {
                        xs.push(x);
                    }
                }
            }
        }
    }
    xs.sort_by(f64::total_cmp);
    xs.dedup();
    let mut area = 0.0;
    let mut active: Vec<(f64, f64, f64, i32)> = Vec::new();
    for w in xs.windows(2) {
        let (xa, xb) = (w[0], w[1]);
        if xb <= xa {
            continue;
        }
        let xm = 0.5 * (xa + xb);
        active.clear();
        for c in &strip {
            if c.x0 <= xa && c.x1 >= xb {
                active.push((c.y_at(xm), c.y_at(xa), c.y_at(xb), c.dir));
            }
        }
        active.sort_by(|p, q| p.0.total_cmp(&q.0));
        let clamp = |y: f64| law_min_f64(law_max_f64(y, py0), py1);
        let mut winding = 0;
        for k in 0..active.len() {
            winding += active[k].3;
            if winding != 0 {
                let lo = active[k];
                // the chord that closes this stretch; when there is none here, it is one of the chords dropped
                // for lying wholly at or above the pixel's top, so the stretch reaches the top
                let (top_a, top_b) = active.get(k + 1).map_or((py1, py1), |hi| (hi.1, hi.2));
                // straight chords that stay on one side of each pixel edge: the clamped heights are linear
                // across the slab, so the area is the trapezoid of the end heights
                let h_a = clamp(top_a) - clamp(lo.1);
                let h_b = clamp(top_b) - clamp(lo.2);
                area += 0.5 * (h_a + h_b) * (xb - xa);
            }
        }
    }
    area / ((px1 - px0) * (py1 - py0))
}

/// The x where two chords cross strictly inside both x spans, if they do
fn crossing(a: &Chord, b: &Chord) -> Option<f64> {
    let lo = law_max_f64(a.x0, b.x0);
    let hi = law_min_f64(a.x1, b.x1);
    if lo >= hi {
        return None;
    }
    let (da, db) = (a.y_at(lo) - b.y_at(lo), a.y_at(hi) - b.y_at(hi));
    if da == 0.0 || db == 0.0 || (da > 0.0) == (db > 0.0) {
        return None;
    }
    Some(lo + (hi - lo) * (da / (da - db)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> Vec<RefSegment> {
        alloc::vec![
            RefSegment::Line([x0, y0], [x1, y0]),
            RefSegment::Line([x1, y0], [x1, y1]),
            RefSegment::Line([x1, y1], [x0, y1]),
            RefSegment::Line([x0, y1], [x0, y0]),
        ]
    }

    fn reversed(c: &[RefSegment]) -> Vec<RefSegment> {
        c.iter()
            .rev()
            .map(|s| match *s {
                RefSegment::Line(a, b) => RefSegment::Line(b, a),
                RefSegment::Quad(a, b, d) => RefSegment::Quad(d, b, a),
            })
            .collect()
    }

    const PX: [f64; 4] = [0.0, 0.0, 1.0, 1.0];

    #[test]
    fn an_axis_aligned_rectangle_covers_its_overlap_with_the_pixel() {
        // closed form: overlap 0.3 x 0.55
        let c = [rect(0.2, -1.0, 0.5, 0.55)];
        assert!((pixel_coverage(&c, PX, 1) - 0.3 * 0.55).abs() < 1e-15);
        // either winding direction fills
        let r = [reversed(&c[0])];
        assert!((pixel_coverage(&r, PX, 1) - 0.3 * 0.55).abs() < 1e-15);
        // a rectangle wholly outside covers nothing, one containing the pixel covers all of it
        assert_eq!(pixel_coverage(&[rect(2.0, 0.0, 3.0, 1.0)], PX, 1), 0.0);
        assert!((pixel_coverage(&[rect(-1.0, -1.0, 2.0, 2.0)], PX, 1) - 1.0).abs() < 1e-15);
    }

    #[test]
    fn a_diagonal_edge_covers_the_triangle_below_it() {
        // the triangle (0,0) (1,0) (0,1) covers half the pixel exactly; a box filter of a distance ramp
        // would give the same here, so a second, off-centre edge is also pinned: y < 0.25 + 0.5 x
        let tri = [alloc::vec![
            RefSegment::Line([0.0, 0.0], [1.0, 0.0]),
            RefSegment::Line([1.0, 0.0], [0.0, 1.0]),
            RefSegment::Line([0.0, 1.0], [0.0, 0.0]),
        ]];
        assert!((pixel_coverage(&tri, PX, 1) - 0.5).abs() < 1e-15);
        let wedge = [alloc::vec![
            RefSegment::Line([-1.0, -1.0], [2.0, -1.0]),
            RefSegment::Line([2.0, -1.0], [2.0, 1.25]),
            RefSegment::Line([2.0, 1.25], [-1.0, -0.25]),
            RefSegment::Line([-1.0, -0.25], [-1.0, -1.0]),
        ]];
        // over x in [0, 1] the edge runs from 0.25 to 0.75: area 0.5 exactly
        assert!((pixel_coverage(&wedge, PX, 1) - 0.5).abs() < 1e-15);
        let up: Vec<RefSegment> = wedge[0]
            .iter()
            .map(|s| match *s {
                RefSegment::Line(a, b) => RefSegment::Line([a[0], a[1] + 0.4], [b[0], b[1] + 0.4]),
                q => q,
            })
            .collect();
        // edge y = 0.65 + 0.5 x meets y = 1 at x = 0.7: area = ∫0^0.7 (0.65 + 0.5x) dx + 0.3
        let want = 0.65 * 0.7 + 0.25 * 0.49 + 0.3;
        assert!((pixel_coverage(&[up], PX, 1) - want).abs() < 1e-14);
    }

    #[test]
    fn overlapping_contours_count_once_and_a_reversed_one_cuts_a_hole() {
        // two same-direction rectangles overlapping in the pixel: the union, not the sum
        let a = rect(0.0, 0.0, 0.6, 1.0);
        let b = rect(0.4, 0.0, 1.0, 1.0);
        assert!((pixel_coverage(&[a.clone(), b.clone()], PX, 1) - 1.0).abs() < 1e-15);
        // a reversed inner rectangle is a hole
        let outer = rect(-1.0, -1.0, 2.0, 2.0);
        let hole = reversed(&rect(0.25, 0.25, 0.75, 0.75));
        assert!((pixel_coverage(&[outer, hole], PX, 1) - 0.75).abs() < 1e-15);
        // the same inner rectangle the same way round is not a hole (winding 2 is still filled)
        let outer = rect(-1.0, -1.0, 2.0, 2.0);
        let inner = rect(0.25, 0.25, 0.75, 0.75);
        assert!((pixel_coverage(&[outer, inner], PX, 1) - 1.0).abs() < 1e-15);
    }

    #[test]
    fn chords_that_cross_inside_the_pixel_are_cut_there() {
        // two same-direction triangles whose slanted sides cross at (0.5, 0.5): y < 1 − x and y < x; the
        // union is ∫ max(x, 1 − x) dx over [0, 1] = 3/4 (the overlap, winding 2, counts once)
        let a = alloc::vec![
            RefSegment::Line([0.0, 0.0], [1.0, 0.0]),
            RefSegment::Line([1.0, 0.0], [0.0, 1.0]),
            RefSegment::Line([0.0, 1.0], [0.0, 0.0]),
        ];
        let b = alloc::vec![
            RefSegment::Line([0.0, 0.0], [1.0, 0.0]),
            RefSegment::Line([1.0, 0.0], [1.0, 1.0]),
            RefSegment::Line([1.0, 1.0], [0.0, 0.0]),
        ];
        assert!((pixel_coverage(&[a, b], PX, 1) - 0.75).abs() < 1e-15);
        // a bow tie (one contour crossing itself at the centre): the two side triangles, of opposite
        // winding, are both filled under the non-zero rule: 1/4 + 1/4
        let bow = [alloc::vec![
            RefSegment::Line([0.0, 0.0], [1.0, 1.0]),
            RefSegment::Line([1.0, 1.0], [1.0, 0.0]),
            RefSegment::Line([1.0, 0.0], [0.0, 1.0]),
            RefSegment::Line([0.0, 1.0], [0.0, 0.0]),
        ]];
        assert!((pixel_coverage(&bow, PX, 1) - 0.5).abs() < 1e-15);
    }

    #[test]
    fn a_parabolic_segment_covers_two_thirds_of_its_triangle() {
        // Archimedes: the region between the chord P0 P2 and the quadratic is 2/3 of the triangle P0 P1 P2
        // (here 2/3 x 0.5 x 1 x 1 = 1/3); closed with the chord, inside the unit pixel
        let p = [alloc::vec![
            RefSegment::Quad([0.0, 0.0], [0.5, 1.0], [1.0, 0.0]),
            RefSegment::Line([1.0, 0.0], [0.0, 0.0]),
        ]];
        let want = 1.0 / 3.0;
        for n in [8u32, 64, 512] {
            let got = pixel_coverage(&p, PX, n);
            let bound = flattening_area_bound(&p, n);
            assert!(
                (got - want).abs() <= bound,
                "n {n}: {got} vs {want}, bound {bound}"
            );
        }
        // the bound shrinks as 1 / n²: n = 512 is within 1e-5 of the closed form
        assert!((pixel_coverage(&p, PX, 512) - want).abs() < 1e-5);
    }

    #[test]
    fn a_stroke_thinner_than_the_pixel_covers_its_own_area() {
        // a 0.1-wide slanted stroke through the pixel: area of a parallelogram clipped to the pixel
        let s = [alloc::vec![
            RefSegment::Line([0.0, 0.2], [1.0, 0.7]),
            RefSegment::Line([1.0, 0.7], [1.0, 0.8]),
            RefSegment::Line([1.0, 0.8], [0.0, 0.3]),
            RefSegment::Line([0.0, 0.3], [0.0, 0.2]),
        ]];
        assert!((pixel_coverage(&s, PX, 1) - 0.1).abs() < 1e-15);
    }

    #[test]
    fn a_shape_whose_top_lies_above_the_pixel_fills_the_pixel_to_its_top() {
        // every chord of the top edge lies above the pixel (dropped from the walk): the fill still reaches
        // the pixel's top; with the bottom edge inside the pixel the coverage is the part above it
        let c = [rect(-1.0, 0.4, 2.0, 5.0)];
        assert!((pixel_coverage(&c, PX, 1) - 0.6).abs() < 1e-15);
        // and a top edge exactly on the pixel's top
        let c = [rect(-1.0, 0.4, 2.0, 1.0)];
        assert!((pixel_coverage(&c, PX, 1) - 0.6).abs() < 1e-15);
    }

    #[test]
    fn the_image_is_the_pixels_in_rows_from_the_bottom() {
        let c = [rect(0.5, 0.0, 1.5, 1.0)];
        let img = coverage_image(&c, 2, 2, 1);
        assert_eq!(img.len(), 4);
        assert!((img[0] - 0.5).abs() < 1e-15 && (img[1] - 0.5).abs() < 1e-15);
        assert_eq!((img[2], img[3]), (0.0, 0.0));
    }
}
