//! Heavy face: the seven letters of the word `Extoria`, each contour written from a law
//!
//! A letter is not a table of points. It is a few numbers ([`Thickness`]: how thick each kind of stroke is, as a
//! share of the cap height) and a construction of straight lines and ellipse arcs that uses them, so a thickness
//! moves every place it governs. Contours never overlap: a letter is right under the even-odd rule as under the
//! non-zero rule, and no union is needed.
//!
//! The seven chars are `E x t o r i a`; every other char is `None` (a caller falls back to another face, it does
//! not get a box). `a` is single-storey: a round bowl joined to a stem.
//!
//! # Units
//!
//! The constructions work in cap heights with the baseline at 0 and y up. A finished point is in em, at
//! [`CAP_HEIGHT_EM`] em per cap height, rounded to 1/4096 em, so it is exact in `f32`. Outer contours run clockwise,
//! holes counter-clockwise. The side bearings give the six gaps of the word by adding the advances: no kerning.
//!
//! # Arithmetic
//!
//! `+ - * /`, [`alice_det_math::ops::sqrt64`] and [`alice_det_math::ops::round64`] only. The points of an arc come
//! from halving a right angle with square roots, so no trigonometric function is called.
//!
//! SPDX-License-Identifier: LicenseRef-Proprietary
//! Author: Moroya Sakamoto

extern crate alloc;
use alloc::vec;
use alloc::vec::Vec;

use alice_det_math::ops::{round64, sqrt64};

use super::OutlineGlyph;

/// Cap height of the face in em (3072 steps of 1/4096 em)
pub const CAP_HEIGHT_EM: f64 = 0.75;

/// The chars the face draws, in the order of the word
pub const CHARS: [char; 7] = ['E', 'x', 't', 'o', 'r', 'i', 'a'];

/// Steps per em a finished coordinate is rounded to
const STEPS_PER_EM: f64 = 4096.0;

/// Chords per right angle of an arc. The sagitta of a chord is `radius * (1 - cos(pi / 64))` = 0.0012 radius, under
/// 0.0005 cap heights for the largest arc of the face (semi-axis 0.401).
const QUARTER: usize = 16;

/// How thick each kind of stroke is, as shares of the cap height
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Thickness {
    /// Stem of `E`
    pub cap_stem: f64,
    /// Top and bottom bars of `E`
    pub cap_bar: f64,
    /// Middle bar of `E`
    pub cap_middle: f64,
    /// Stems of `t r i a`
    pub stem: f64,
    /// Left and right sides of `o`, left side of `a`
    pub round_side: f64,
    /// Top and bottom of `o` and `a`, foot of `t`
    pub round_bar: f64,
    /// Crossbar of `t`
    pub crossbar: f64,
    /// The band of `x` that falls to the right, across the band
    pub falling: f64,
    /// The band of `x` that rises to the right, across the band
    pub rising: f64,
}

impl Thickness {
    /// The thicknesses of the face
    pub const FACE: Self = Self {
        cap_stem: 0.291,
        cap_bar: 0.226,
        cap_middle: 0.209,
        stem: 0.255,
        round_side: 0.260,
        round_bar: 0.193,
        crossbar: 0.177,
        falling: 0.249,
        rising: 0.220,
    };

    /// Every stroke has a thickness and leaves the counters and joins it borders open
    fn fits(&self) -> bool {
        let all = [
            self.cap_stem,
            self.cap_bar,
            self.cap_middle,
            self.stem,
            self.round_side,
            self.round_bar,
            self.crossbar,
            self.falling,
            self.rising,
        ];
        let bowl_end = A_WIDTH - self.stem;
        all.iter().all(|t| t.is_finite() && *t > 0.0)
            && self.cap_stem < E_MIDDLE
            && 2.0 * self.cap_bar + self.cap_middle < 1.0
            && 2.0 * self.round_side < O_WIDTH
            && 2.0 * self.round_bar < X_HEIGHT
            && self.round_side < bowl_end
            && bowl_end > A_BOWL_HALF
            && bowl_end < 2.0 * A_BOWL_HALF
            && self.stem > R_ARM_X - R_OUTER.0
            && self.stem < R_ARM_X
            && T_STEM_X + self.stem + T_INNER.0 < T_WIDTH
            && self.round_bar - UNDERSHOOT + T_INNER.1 < X_HEIGHT - self.crossbar
            && self.falling < X_HEIGHT / 2.0
            && self.rising < X_HEIGHT / 2.0
    }
}

// Heights and widths, in cap heights
const X_HEIGHT: f64 = 0.733;
/// How far a round letter rises above the x-height
const OVERSHOOT: f64 = 0.019;
/// How far a round letter falls below the baseline
const UNDERSHOOT: f64 = 0.014;
const E_TOP: f64 = 0.694;
const E_MIDDLE: f64 = 0.610;
const E_BOTTOM: f64 = 0.715;
const X_WIDTH: f64 = 0.808;
/// How far the top of `x` stands in from its foot, left and right
const X_INSET: (f64, f64) = (0.011, 0.020);
const T_HEIGHT: f64 = 0.885;
const T_WIDTH: f64 = 0.486;
/// Left overhang of the crossbar
const T_STEM_X: f64 = 0.090;
/// Semi-axes of the outer and inner corner of the foot
const T_OUTER: (f64, f64) = (0.310, 0.270);
const T_INNER: (f64, f64) = (0.085, 0.100);
const O_WIDTH: f64 = 0.802;
const R_ARM_X: f64 = 0.500;
/// Rise of the arm above the x-height, and the height of its vertical cut
const R_ARM_RISE: f64 = 0.010;
const R_ARM_CUT: f64 = 0.230;
/// Semi-axes of the arm's upper edge, and the drop of its lower edge
const R_OUTER: (f64, f64) = (0.300, 0.338);
const R_INNER_DROP: f64 = 0.165;
/// Square roots that make a curve squarer than an ellipse ([`squarer`]): the counters of `o` and `a` (exponent 16/7),
/// the lower edge of the arm of `r` (exponent 8/3)
const COUNTER_ROOTS: usize = 3;
const ARM_ROOTS: usize = 2;
const I_DOT: (f64, f64) = (0.278, 0.262);
/// Between the stem of `i` and its dot
const I_DOT_GAP: f64 = 0.065;
const A_WIDTH: f64 = 0.782;
/// Half the width the bowl of `a` would have as a whole ellipse
const A_BOWL_HALF: f64 = 0.310;

/// The heavy outline of `ch`, or `None` for a char the face does not draw
#[must_use]
pub fn outline(ch: char) -> Option<OutlineGlyph> {
    outline_with(ch, &Thickness::FACE)
}

/// The outline of `ch` with other thicknesses, or `None` for a char the face does not draw and for thicknesses that
/// are not finite and positive or that close a counter or a join of any of the seven letters
#[must_use]
pub fn outline_with(ch: char, t: &Thickness) -> Option<OutlineGlyph> {
    if !t.fits() {
        return None;
    }
    // (contours, left edge, right edge, left bearing, right bearing)
    let (contours, left, right, before, after) = match ch {
        'E' => (vec![cap_e(t)], 0.0, E_BOTTOM, 0.053, 0.045),
        'x' => (vec![x(t)], 0.0, X_WIDTH, 0.011, 0.011),
        't' => (vec![tee(t)], 0.0, T_WIDTH, 0.011, 0.022),
        'o' => (o(t), 0.0, O_WIDTH, 0.045, 0.045),
        'r' => (vec![r(t)], 0.0, R_ARM_X, 0.053, 0.049),
        'i' => {
            let half = if t.stem > I_DOT.0 { t.stem } else { I_DOT.0 } / 2.0;
            let mid = t.stem / 2.0;
            (i(t), mid - half, mid + half, 0.049, 0.049)
        }
        'a' => (a(t), 0.0, A_WIDTH, 0.045, 0.053),
        _ => return None,
    };
    let shift = before - left;
    Some(OutlineGlyph {
        codepoint: ch,
        contours: contours.iter().map(|c| finish(c, shift)).collect(),
        advance: em(before + (right - left) + after),
    })
}

/// Cap heights to em, on the 1/4096 em grid
#[allow(clippy::cast_possible_truncation)] // a multiple of 1/4096 below 8 em is exact in f32
fn em(v: f64) -> f32 {
    (round64(v * CAP_HEIGHT_EM * STEPS_PER_EM) / STEPS_PER_EM) as f32
}

/// The contour moved right by `shift` and put on the grid, without repeated neighbours
fn finish(contour: &[[f64; 2]], shift: f64) -> Vec<[f32; 2]> {
    let mut out: Vec<[f32; 2]> = contour
        .iter()
        .map(|p| [em(p[0] + shift), em(p[1])])
        .collect();
    out.dedup();
    if out.len() > 1 && out.first() == out.last() {
        out.pop();
    }
    out
}

/// An ellipse with its axes along x and y
#[derive(Clone, Copy)]
struct Ellipse {
    cx: f64,
    cy: f64,
    a: f64,
    b: f64,
}

impl Ellipse {
    /// Point `k` of the `4 * QUARTER`, counter-clockwise from the right end
    fn point(&self, table: &[[f64; 2]; QUARTER + 1], k: usize) -> [f64; 2] {
        let [c, s] = table[k % QUARTER];
        let (c, s) = match (k / QUARTER) % 4 {
            0 => (c, s),
            1 => (-s, c),
            2 => (-c, -s),
            _ => (s, -c),
        };
        [self.cx + self.a * c, self.cy + self.b * s]
    }

    /// Half the height of the ellipse at `x`
    fn half_height(&self, x: f64) -> f64 {
        let u = (x - self.cx) / self.a;
        self.b * sqrt64(1.0 - u * u)
    }

    fn whole(&self, table: &[[f64; 2]; QUARTER + 1], clockwise: bool) -> Vec<[f64; 2]> {
        let n = 4 * QUARTER;
        (0..n)
            .map(|k| self.point(table, if clockwise { n - k } else { k }))
            .collect()
    }
}

/// The table of `|x|^n + |y|^n = 1` with `n = 2 / (1 - 2^-roots)`, a little squarer than a circle for few roots:
/// cos and sin to the power `1 - 2^-roots`, which is the product of the square root, its square root, and so on
fn squarer(mut table: [[f64; 2]; QUARTER + 1], roots: usize) -> [[f64; 2]; QUARTER + 1] {
    for v in table.iter_mut().flatten() {
        let (mut root, mut power) = (*v, 1.0);
        for _ in 0..roots {
            root = sqrt64(root);
            power *= root;
        }
        *v = power;
    }
    table
}

/// `[cos, sin]` of `k / QUARTER` of a right angle: the middle of two unit vectors is their sum over its length
fn quarter() -> [[f64; 2]; QUARTER + 1] {
    let mut t = [[0.0; 2]; QUARTER + 1];
    t[0] = [1.0, 0.0];
    t[QUARTER] = [0.0, 1.0];
    let mut step = QUARTER;
    while step > 1 {
        let half = step / 2;
        let mut k = 0;
        while k < QUARTER {
            let (x, y) = (t[k][0] + t[k + step][0], t[k][1] + t[k + step][1]);
            let len = sqrt64(x * x + y * y);
            t[k + half] = [x / len, y / len];
            k += step;
        }
        step = half;
    }
    t
}

/// `E`: a stem and three bars, the two counters equally high
fn cap_e(t: &Thickness) -> Vec<[f64; 2]> {
    let (s, bar) = (t.cap_stem, t.cap_bar);
    let counter = (1.0 - 2.0 * bar - t.cap_middle) / 2.0;
    let (m0, m1) = (bar + counter, 1.0 - bar - counter);
    vec![
        [0.0, 1.0],
        [E_TOP, 1.0],
        [E_TOP, 1.0 - bar],
        [s, 1.0 - bar],
        [s, m1],
        [E_MIDDLE, m1],
        [E_MIDDLE, m0],
        [s, m0],
        [s, bar],
        [E_BOTTOM, bar],
        [E_BOTTOM, 0.0],
        [0.0, 0.0],
    ]
}

/// `x`: two straight bands between the baseline and the x-height, their edges meeting in four corners, the top a
/// little narrower than the foot
fn x(t: &Thickness) -> Vec<[f64; 2]> {
    let (w, h) = (X_WIDTH, X_HEIGHT);
    // the ends of the top
    let (x0, x1) = (X_INSET.0, X_WIDTH - X_INSET.1);
    // the horizontal width c of a band of thickness d whose edge runs w - c sideways over the height h, w from the
    // band's outer end at the top to its outer end at the foot:
    // d * sqrt(h^2 + (w - c)^2) = c * h, a quadratic in c with one positive root
    let across = |d: f64, w: f64| {
        let (hh, dd) = (h * h, d * d);
        let (qa, qb, qc) = (hh - dd, dd * w, dd * (hh + w * w));
        (sqrt64(qb * qb + qa * qc) - qb) / qa
    };
    let (f, r) = (across(t.falling, w - x0), across(t.rising, x1));
    // the sideways run of each band, and the height where a falling edge from `p` (at the x-height) meets a
    // rising edge from `q` (at the baseline)
    let (fr, rr) = (w - x0 - f, x1 - r);
    let meet = |p: f64, q: f64| {
        let up = (p + fr - q) / (fr + rr);
        [q + rr * up, h * up]
    };
    vec![
        [x0, h],
        [x0 + f, h],
        meet(x0 + f, 0.0),
        [x1 - r, h],
        [x1, h],
        meet(x0 + f, r),
        [w, 0.0],
        [w - f, 0.0],
        meet(x0, r),
        [r, 0.0],
        [0.0, 0.0],
        meet(x0, 0.0),
    ]
}

/// The outer edge of a round letter of half width `half`
fn bowl(half: f64) -> Ellipse {
    Ellipse {
        cx: half,
        cy: (X_HEIGHT + OVERSHOOT - UNDERSHOOT) / 2.0,
        a: half,
        b: (X_HEIGHT + OVERSHOOT + UNDERSHOOT) / 2.0,
    }
}

/// `o`: an ellipse with a slightly squarer counter
fn o(t: &Thickness) -> Vec<Vec<[f64; 2]>> {
    let outer = bowl(O_WIDTH / 2.0);
    let inner = Ellipse {
        a: outer.a - t.round_side,
        b: outer.b - t.round_bar,
        ..outer
    };
    let table = quarter();
    vec![
        outer.whole(&table, true),
        inner.whole(&squarer(table, COUNTER_ROOTS), false),
    ]
}

/// `a`: the left part of a bowl run into a stem, the counter ending at the stem's left edge
fn a(t: &Thickness) -> Vec<Vec<[f64; 2]>> {
    let table = quarter();
    let outer = bowl(A_BOWL_HALF);
    let edge = A_WIDTH - t.stem;
    let reach = outer.half_height(edge);
    let mut c = vec![[edge, outer.cy - reach]];
    c.extend(
        (1..4 * QUARTER)
            .rev()
            .map(|k| outer.point(&table, k))
            .filter(|p| p[0] < edge),
    );
    c.extend([
        [edge, outer.cy + reach],
        [edge, X_HEIGHT],
        [A_WIDTH, X_HEIGHT],
        [A_WIDTH, 0.0],
        [edge, 0.0],
    ]);
    let counter = Ellipse {
        cx: (t.round_side + edge) / 2.0,
        cy: outer.cy,
        a: (edge - t.round_side) / 2.0,
        b: outer.b - t.round_bar,
    };
    vec![c, counter.whole(&squarer(table, COUNTER_ROOTS), false)]
}

/// `r`: a stem and an arm that leaves it as an arc and ends in a vertical cut
fn r(t: &Thickness) -> Vec<[f64; 2]> {
    let table = quarter();
    let top = X_HEIGHT + R_ARM_RISE;
    let upper = Ellipse {
        cx: R_ARM_X,
        cy: top - R_OUTER.1,
        a: R_OUTER.0,
        b: R_OUTER.1,
    };
    let lower = Ellipse {
        cx: R_ARM_X,
        cy: top - R_ARM_CUT - R_INNER_DROP,
        a: R_ARM_X - t.stem,
        b: R_INNER_DROP,
    };
    let mut c = vec![
        [0.0, 0.0],
        [0.0, X_HEIGHT],
        [t.stem, X_HEIGHT],
        [t.stem, upper.cy + upper.half_height(t.stem)],
    ];
    c.extend(
        (QUARTER..=2 * QUARTER)
            .rev()
            .map(|k| upper.point(&table, k))
            .filter(|p| p[0] > t.stem),
    );
    let table = squarer(table, ARM_ROOTS);
    c.extend((QUARTER..=2 * QUARTER).map(|k| lower.point(&table, k)));
    c.push([t.stem, 0.0]);
    c
}

/// `t`: a stem that turns right into a foot with a vertical cut, and a crossbar under the x-height
fn tee(t: &Thickness) -> Vec<[f64; 2]> {
    let table = quarter();
    let (x0, x1) = (T_STEM_X, T_STEM_X + t.stem);
    let under = X_HEIGHT - t.crossbar;
    let inner = Ellipse {
        cx: x1 + T_INNER.0,
        cy: t.round_bar - UNDERSHOOT + T_INNER.1,
        a: T_INNER.0,
        b: T_INNER.1,
    };
    let outer = Ellipse {
        cx: x0 + T_OUTER.0,
        cy: T_OUTER.1 - UNDERSHOOT,
        a: T_OUTER.0,
        b: T_OUTER.1,
    };
    let mut c = vec![
        [x0, T_HEIGHT],
        [x1, T_HEIGHT],
        [x1, X_HEIGHT],
        [T_WIDTH, X_HEIGHT],
        [T_WIDTH, under],
        [x1, under],
    ];
    c.extend((2 * QUARTER..=3 * QUARTER).map(|k| inner.point(&table, k)));
    c.push([T_WIDTH, t.round_bar - UNDERSHOOT]);
    c.push([T_WIDTH, outer.cy - outer.half_height(T_WIDTH)]);
    c.extend(
        (2 * QUARTER..4 * QUARTER)
            .rev()
            .map(|k| outer.point(&table, k))
            .filter(|p| p[0] < T_WIDTH),
    );
    c.extend([[x0, under], [0.0, under], [0.0, X_HEIGHT], [x0, X_HEIGHT]]);
    c
}

/// `i`: a stem and a dot wider than it is tall
fn i(t: &Thickness) -> Vec<Vec<[f64; 2]>> {
    let (w, h) = I_DOT;
    let dot = Ellipse {
        cx: t.stem / 2.0,
        cy: X_HEIGHT + I_DOT_GAP + h / 2.0,
        a: w / 2.0,
        b: h / 2.0,
    };
    vec![
        vec![
            [0.0, 0.0],
            [0.0, X_HEIGHT],
            [t.stem, X_HEIGHT],
            [t.stem, 0.0],
        ],
        dot.whole(&quarter(), true),
    ]
}
