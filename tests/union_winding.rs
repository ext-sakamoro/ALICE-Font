//! outline::union: the output has no overlap, i.e. its own non-zero winding is 0 or 1 at every point off its
//! boundary (the module's postcondition), and is non-zero exactly where the input's is, away from the input's edges.
//!
//! oracle: written here, independent of the union's code: the winding of a point is counted by a ray toward +x,
//! each quadratic's crossings found as the roots of its y polynomial (f64, closed form), and the samples are taken
//! off the grid (offsets 0.1371 / 0.0613 and rings around every output vertex) so no ray meets an end. Inputs:
//! random glyphs of lines and quadratics (xorshift, fixed seed), and one case where two quadratics from a shared
//! vertex cross again inside that vertex's pixel.
#![cfg(feature = "coverage-reference")]

use alice_font::outline::curves::{CurveGlyph, CurveSegment};
use alice_font::outline::union::union_nonzero;

#[allow(clippy::cast_precision_loss, reason = "grid coordinates, exact in f64")]
fn f(v: i32) -> f64 {
    f64::from(v)
}

fn eval(s: &CurveSegment, t: f64) -> [f64; 2] {
    match *s {
        CurveSegment::Line(a, b) => [f(a[0]) + f(b[0] - a[0]) * t, f(a[1]) + f(b[1] - a[1]) * t],
        CurveSegment::Quad(a, c, b) => {
            let u = 1.0 - t;
            [
                u * u * f(a[0]) + 2.0 * u * t * f(c[0]) + t * t * f(b[0]),
                u * u * f(a[1]) + 2.0 * u * t * f(c[1]) + t * t * f(b[1]),
            ]
        }
    }
}

/// The signed crossings of the ray from `p` toward +x (no end lies on the ray: `p[1]` is never a grid value)
fn winding(segs: &[CurveSegment], p: [f64; 2]) -> i32 {
    let mut w = 0;
    for s in segs {
        let (a, c, b) = match *s {
            CurveSegment::Line(a, b) => (f(a[1]), (f(a[1]) + f(b[1])) / 2.0, f(b[1])),
            CurveSegment::Quad(a, c, b) => (f(a[1]), f(c[1]), f(b[1])),
        };
        // y(t) - p_y = qa t^2 + qb t + qc
        let (qa, qb, qc) = (a - 2.0 * c + b, 2.0 * (c - a), a - p[1]);
        let mut roots = [f64::NAN; 2];
        if qa.abs() < 1e-12 {
            if qb != 0.0 {
                roots[0] = -qc / qb;
            }
        } else {
            let disc = qb * qb - 4.0 * qa * qc;
            if disc >= 0.0 {
                let r = disc.sqrt();
                roots = [(-qb - r) / (2.0 * qa), (-qb + r) / (2.0 * qa)];
            }
        }
        for t in roots {
            if !(0.0..=1.0).contains(&t) || eval(s, t)[0] <= p[0] {
                continue;
            }
            let dy = 2.0 * qa * t + qb;
            w += i32::from(dy > 0.0) - i32::from(dy < 0.0);
        }
    }
    w
}

/// The distance from `p` to the nearest curve, each drawn as 64 chords (only used to skip points on a curve)
fn dist_to(segs: &[CurveSegment], p: [f64; 2]) -> f64 {
    let mut best = f64::INFINITY;
    for s in segs {
        let mut prev = eval(s, 0.0);
        for i in 1..=64 {
            let q = eval(s, f64::from(i) / 64.0);
            let (dx, dy) = (q[0] - prev[0], q[1] - prev[1]);
            let l2 = dx * dx + dy * dy;
            let t = if l2 == 0.0 {
                0.0
            } else {
                (((p[0] - prev[0]) * dx + (p[1] - prev[1]) * dy) / l2).clamp(0.0, 1.0)
            };
            best = best.min((prev[0] + dx * t - p[0]).hypot(prev[1] + dy * t - p[1]));
            prev = q;
        }
    }
    best
}

/// Samples off the grid over the box `[-1, range + 1]`, every `step`, plus a ring of 12 x 12 around every output
/// vertex: the points where the output's winding is not 0 or 1, and where it is non-zero but the input's is not
/// (or the reverse) farther than 1.5 steps from the input
fn check(g: &CurveGlyph, u: &CurveGlyph, range: i32, step: f64) -> (usize, usize, usize) {
    check_box(g, u, [-1.0, -1.0, f(range) + 1.0, f(range) + 1.0], step)
}

/// As [`check`], over the box `[x0, y0, x1, y1]`
fn check_box(g: &CurveGlyph, u: &CurveGlyph, b: [f64; 4], step: f64) -> (usize, usize, usize) {
    let ins: Vec<CurveSegment> = g.contours().iter().flatten().copied().collect();
    let outs: Vec<CurveSegment> = u.contours().iter().flatten().copied().collect();
    let mut samples: Vec<[f64; 2]> = Vec::new();
    let mut y = b[1] + 0.1371 * step;
    while y < b[3] {
        let mut x = b[0] + 0.0613 * step;
        while x < b[2] {
            samples.push([x, y]);
            x += step;
        }
        y += step;
    }
    for s in &outs {
        let v = s.start();
        for i in 0..12 {
            for j in 0..12 {
                samples.push([
                    f(v[0]) - 0.6 + 1.2 * (f(i) + 0.37) / 12.0,
                    f(v[1]) - 0.6 + 1.2 * (f(j) + 0.71) / 12.0,
                ]);
            }
        }
    }
    let (mut overlapped, mut changed) = (0, 0);
    let n = samples.len();
    for p in samples {
        // a point on an output curve has no winding of its own: it is skipped (the distance is taken only for
        // points that would count, the rest are off every curve almost surely)
        let wo = winding(&outs, p);
        if wo != 0 && wo != 1 && dist_to(&outs, p) > 1e-6 {
            overlapped += 1;
        }
        if (winding(&ins, p) != 0) != (wo != 0)
            && dist_to(&ins, p) > 1.5
            && dist_to(&outs, p) > 1e-6
        {
            changed += 1;
        }
    }
    (n, overlapped, changed)
}

/// Random glyphs: 2 or 3 contours of 3 to 5 corners in a square of side 8 to 87, each side a line (one in three) or
/// a quadratic with a random control point; a side between equal corners is skipped and the gap it leaves is
/// closed by a line (so a contour can double back on itself)
fn random_glyphs(n: usize) -> Vec<(i32, Vec<Vec<CurveSegment>>)> {
    let mut st: u64 = 0x2545_f491_4f6c_dd1d;
    let mut rnd = |n: i32| {
        st ^= st << 13;
        st ^= st >> 7;
        st ^= st << 17;
        i32::try_from(st % u64::try_from(n).unwrap()).unwrap()
    };
    let mut out = Vec::new();
    for _ in 0..n {
        let range = 8 + rnd(80);
        let mut contours = Vec::new();
        for _ in 0..(2 + rnd(2)) {
            let k = usize::try_from(3 + rnd(3)).unwrap();
            let pts: Vec<[i32; 2]> = (0..k).map(|_| [rnd(range), rnd(range)]).collect();
            let mut sides = Vec::new();
            for i in 0..k {
                let (a, b) = (pts[i], pts[(i + 1) % k]);
                if a == b {
                    continue;
                }
                if rnd(3) == 0 {
                    sides.push(CurveSegment::Line(a, b));
                } else {
                    sides.push(CurveSegment::Quad(a, [rnd(range), rnd(range)], b));
                }
            }
            if sides.len() < 2 {
                continue;
            }
            let mut chain = Vec::new();
            let mut cur = sides[0].start();
            for s in &sides {
                if s.start() != cur {
                    chain.push(CurveSegment::Line(cur, s.start()));
                }
                chain.push(*s);
                cur = s.end();
            }
            if cur != sides[0].start() {
                chain.push(CurveSegment::Line(cur, sides[0].start()));
            }
            contours.push(chain);
        }
        if !contours.is_empty() {
            out.push((range, contours));
        }
    }
    out
}

#[test]
fn the_union_of_random_curve_glyphs_overlaps_nowhere() {
    let (mut ok, mut refused, mut samples) = (0usize, 0usize, 0usize);
    let (mut overlapped, mut changed) = (0usize, 0usize);
    let mut first = String::new();
    for (range, contours) in random_glyphs(400) {
        let Ok(g) = CurveGlyph::new('q', contours.clone(), 10) else {
            continue;
        };
        let Ok(u) = union_nonzero(&g) else {
            refused += 1;
            continue;
        };
        ok += 1;
        let (n, o, c) = check(&g, &u, range, 1.0);
        samples += n;
        overlapped += usize::from(o > 0);
        changed += usize::from(c > 0);
        if (o > 0 || c > 0) && first.is_empty() {
            first = format!("input {contours:?}\noutput {:?}", u.contours());
        }
    }
    println!(
        "random curve glyphs: ok {ok}, refused {refused}, samples {samples}, glyphs overlapping {overlapped}, glyphs \
         changed inside/outside {changed}"
    );
    assert!(
        ok >= 300 && samples > 100_000,
        "{ok} glyphs, {samples} samples"
    );
    assert_eq!((overlapped, changed), (0, 0), "{first}");
}

#[test]
fn random_curve_glyphs_are_all_drawn() {
    // 3000 random glyphs of lines and quadratics, a few dozen steps across, wild controls (self-crossing contours,
    // nearly touching curves, fans of curves through one pixel): none is refused, and every output closes (as many
    // pieces leave each grid point as arrive). The repairs that turn quadratics into lines near a failing piece, an
    // open point or a knot of pixels are what keep these from being refused
    let (mut ok, mut refused, mut open) = (0usize, 0usize, 0usize);
    let mut first = String::new();
    for (_, contours) in random_glyphs(3000) {
        let Ok(g) = CurveGlyph::new('q', contours.clone(), 10) else {
            continue;
        };
        match union_nonzero(&g) {
            Ok(u) => {
                ok += 1;
                let s: Vec<CurveSegment> = u.contours().iter().flatten().copied().collect();
                if s.iter().any(|x| {
                    let p = x.start();
                    s.iter().filter(|y| y.start() == p).count()
                        != s.iter().filter(|y| y.end() == p).count()
                }) {
                    open += 1;
                }
            }
            Err(e) => {
                refused += 1;
                if first.is_empty() {
                    first = format!("{e}: {contours:?}");
                }
            }
        }
    }
    println!("random curve glyphs: drawn {ok}, refused {refused}, open {open}");
    assert!(ok >= 2900, "{ok} drawn");
    assert_eq!((refused, open), (0, 0), "{first}");
}

#[test]
fn two_curves_crossing_inside_their_shared_vertex_pixel_do_not_overlap() {
    // A and B leave (0, 0) together and cross again at about (0.357, 0.0036), inside the pixel of the shared
    // vertex; each contour closes by lines. The rounding must not keep both curves as they are across each other
    let q = CurveSegment::Quad;
    let l = CurveSegment::Line;
    let g = CurveGlyph::new(
        'v',
        vec![
            vec![
                q([0, 0], [100, 1], [200, 3]),
                l([200, 3], [200, -50]),
                l([200, -50], [0, 0]),
            ],
            vec![
                q([0, 0], [100, 0], [200, 1000]),
                l([200, 1000], [-50, 1000]),
                l([-50, 1000], [0, 0]),
            ],
        ],
        0,
    )
    .unwrap();
    if let Ok(u) = union_nonzero(&g) {
        // the crossing sits a third of a step from the shared vertex: a fine grid over the vertex's few pixels, and
        // a coarse one over the whole glyph
        let (n, o, c) = check_box(&g, &u, [-3.0, -3.0, 4.0, 3.0], 1.0 / 64.0);
        let (m, p, d) = check(&g, &u, 1000, 8.0);
        assert!(n > 100_000 && m > 10_000, "{n} + {m} samples");
        assert_eq!((o + p, c + d), (0, 0), "{:?}", u.contours());
    }
}
