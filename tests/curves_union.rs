//! outline::union: the non-zero filled region as contours that do not overlap.
//!
//! oracle: closed forms for rectangles (union area, a hole kept), and for a real glyph the independent
//! coverage reference (`outline::coverage_ref`, chords + slabs, non-zero) of the original contours: the union's
//! own coverage per pixel and its plain signed-area sum must match it within the rounding bound.
#![cfg(all(feature = "sfnt", feature = "coverage-reference"))]

use alice_font::outline::coverage_ref::{coverage_image, RefSegment};
use alice_font::outline::curves::{CurveGlyph, CurveSegment, GRID_PER_EM};
use alice_font::outline::sfnt::SfntGlyphs;
use alice_font::outline::union::{union_nonzero, UnionError};
use sha2::{Digest, Sha256};

const FONT: &[u8] = include_bytes!("../tools/real-font-join/fixtures/letter-subset.ttf");
const PAGE: &str = include_str!("../tools/real-font-join/fixtures/letter.txt");

fn rect(x0: i32, y0: i32, x1: i32, y1: i32) -> Vec<CurveSegment> {
    vec![
        CurveSegment::Line([x0, y0], [x1, y0]),
        CurveSegment::Line([x1, y0], [x1, y1]),
        CurveSegment::Line([x1, y1], [x0, y1]),
        CurveSegment::Line([x0, y1], [x0, y0]),
    ]
}

/// exact signed area of closed contours of lines and quadratics (shoelace + 2/3 of each quadratic's triangle)
fn area(g: &CurveGlyph) -> f64 {
    let cr = |a: [i32; 2], b: [i32; 2]| {
        f64::from(a[0]) * f64::from(b[1]) - f64::from(b[0]) * f64::from(a[1])
    };
    let mut s = 0.0;
    for c in g.contours() {
        for seg in c {
            match *seg {
                CurveSegment::Line(a, b) => s += cr(a, b) / 2.0,
                CurveSegment::Quad(a, b, d) => {
                    s += cr(a, d) / 2.0;
                    s += (f64::from(b[0] - a[0]) * f64::from(d[1] - a[1])
                        - f64::from(d[0] - a[0]) * f64::from(b[1] - a[1]))
                        / 3.0;
                }
            }
        }
    }
    s
}

/// the contours in pixel units: `px` pixels per em, offset so the glyph box starts at pixel 0
fn to_ref(g: &CurveGlyph, px: f64, off: [f64; 2]) -> Vec<Vec<RefSegment>> {
    let k = px / f64::from(GRID_PER_EM);
    let p = |q: [i32; 2]| [f64::from(q[0]) * k + off[0], f64::from(q[1]) * k + off[1]];
    g.contours()
        .iter()
        .map(|c| {
            c.iter()
                .map(|s| match *s {
                    CurveSegment::Line(a, b) => RefSegment::Line(p(a), p(b)),
                    CurveSegment::Quad(a, b, d) => RefSegment::Quad(p(a), p(b), p(d)),
                })
                .collect()
        })
        .collect()
}

#[test]
fn overlapping_rectangles_become_one_contour_of_their_union() {
    // two 1000-square overlapping by 500 x 1000, same direction: union area 1500 x 1000, one contour
    let g = CurveGlyph::new(
        'x',
        vec![rect(0, 0, 1000, 1000), rect(500, 0, 1500, 1000)],
        0,
    )
    .unwrap();
    let u = union_nonzero(&g).unwrap();
    assert_eq!(u.contours().len(), 1, "{:?}", u.contours());
    assert_eq!(area(&u), 1_500_000.0);
    // a crossing (plus sign) of two bars: 3 x 1 + 3 x 1 - 1 x 1 = 5 squares of 1000
    let plus = CurveGlyph::new(
        '+',
        vec![rect(0, 1000, 3000, 2000), rect(1000, 0, 2000, 3000)],
        0,
    )
    .unwrap();
    let u = union_nonzero(&plus).unwrap();
    assert_eq!(u.contours().len(), 1);
    assert_eq!(area(&u), 5_000_000.0);
}

#[test]
fn edges_drawn_twice_are_one_edge_or_none() {
    // two squares sharing an edge (drawn opposite ways round): filled on both sides, so not boundary; one contour
    // of area 2000 x 1000
    let g = CurveGlyph::new(
        'm',
        vec![rect(0, 0, 1000, 1000), rect(1000, 0, 2000, 1000)],
        0,
    )
    .unwrap();
    let u = union_nonzero(&g).unwrap();
    assert_eq!(u.contours().len(), 1, "{:?}", u.contours());
    assert_eq!(area(&u), 2_000_000.0);
    // a contour of a line and a quadratic, and the same glyph with that contour drawn twice: the union is the
    // same contours (every stretch is shared, the same way round)
    let lens = vec![
        CurveSegment::Line([0, 0], [1000, 0]),
        CurveSegment::Quad([1000, 0], [500, 1000], [0, 0]),
    ];
    let once = union_nonzero(&CurveGlyph::new('d', vec![lens.clone()], 0).unwrap()).unwrap();
    let twice = union_nonzero(&CurveGlyph::new('d', vec![lens.clone(), lens], 0).unwrap()).unwrap();
    assert_eq!(once, twice);
    assert!(area(&once) > 300_000.0, "{}", area(&once));
    let sq = union_nonzero(
        &CurveGlyph::new('s', vec![rect(0, 0, 10, 10), rect(0, 0, 10, 10)], 0).unwrap(),
    )
    .unwrap();
    assert_eq!(sq.contours().len(), 1);
    assert_eq!(area(&sq), 100.0);
}

#[test]
fn a_hole_stays_a_hole_and_separate_contours_stay_apart() {
    let mut inner = rect(250, 250, 750, 750);
    inner.reverse();
    let inner: Vec<CurveSegment> = inner
        .into_iter()
        .map(|s| match s {
            CurveSegment::Line(a, b) => CurveSegment::Line(b, a),
            q => q,
        })
        .collect();
    let g = CurveGlyph::new('o', vec![rect(0, 0, 1000, 1000), inner], 0).unwrap();
    let u = union_nonzero(&g).unwrap();
    assert_eq!(u.contours().len(), 2);
    assert_eq!(area(&u), 1_000_000.0 - 250_000.0);
    let apart =
        CurveGlyph::new('=', vec![rect(0, 0, 100, 100), rect(200, 0, 300, 100)], 0).unwrap();
    assert_eq!(union_nonzero(&apart).unwrap().contours().len(), 2);
}

#[test]
fn three_quadratics_through_one_point_meet_there_once() {
    // three lenses whose curved sides all pass through (500, 500) (the middle of each quadratic: (a + 2c + b) / 4);
    // the crossings found by halving each pair land in one pixel, which every curve goes through: the union closes,
    // and its area matches the reference within the rounding bound
    let lens = |a: [i32; 2], b: [i32; 2]| {
        let c = [(2000 - a[0] - b[0]) / 2, (2000 - a[1] - b[1]) / 2];
        assert_eq!(
            [a[0] + 2 * c[0] + b[0], a[1] + 2 * c[1] + b[1]],
            [2000, 2000]
        );
        vec![CurveSegment::Quad(a, c, b), CurveSegment::Line(b, a)]
    };
    let g = CurveGlyph::new(
        'y',
        vec![
            lens([0, 400], [1000, 400]),
            lens([400, 0], [400, 1000]),
            lens([100, 1000], [1000, 100]),
        ],
        0,
    )
    .unwrap();
    let u = union_nonzero(&g).unwrap_or_else(|e| panic!("{e}"));
    let pts: Vec<[i32; 2]> = u
        .contours()
        .iter()
        .flatten()
        .map(CurveSegment::start)
        .collect();
    assert!(pts.contains(&[500, 500]), "{:?}", u.contours());
    let px = 64.0;
    let a = coverage_image(&to_ref(&g, px, [2.0, 2.0]), 24, 24, 64);
    let filled: f64 =
        a.iter().sum::<f64>() * f64::from(GRID_PER_EM) * f64::from(GRID_PER_EM) / (px * px);
    // each moved point moves the region by at most half a diagonal step along the curves next to it; the
    // reference flattens each quadratic into 64 chords
    assert!(
        (filled - area(&u)).abs() <= 0.02 * filled,
        "filled {filled}, union {}",
        area(&u)
    );
}

#[test]
fn a_crossing_found_by_halving_is_a_vertex_of_both_curves() {
    // two small random contours (from the same search) where a crossing found by halving lands in a pixel one of
    // its curves only touches a hair off: the pixel is put on both curves at the crossing, so the union closes and
    // every vertex has as many pieces going out as coming in (left to each curve's own test, the rounded curves
    // cross and the union is refused)
    let q = CurveSegment::Quad;
    let l = CurveSegment::Line;
    for contours in [
        vec![
            vec![
                q([65, 4], [96, 26], [105, 86]),
                l([105, 86], [100, 65]),
                q([100, 65], [12, 38], [65, 4]),
            ],
            vec![
                q([6, 18], [104, 49], [72, 71]),
                l([72, 71], [93, 14]),
                q([93, 14], [108, 61], [6, 18]),
            ],
        ],
        vec![
            vec![
                q([35, 48], [54, 32], [57, 53]),
                l([57, 53], [11, 51]),
                q([11, 51], [57, 15], [35, 48]),
            ],
            vec![
                q([55, 26], [33, 26], [22, 29]),
                l([22, 29], [47, 37]),
                q([47, 37], [24, 40], [55, 26]),
            ],
        ],
    ] {
        let u = union_nonzero(&CurveGlyph::new('h', contours, 0).unwrap())
            .unwrap_or_else(|e| panic!("{e}"));
        let s: Vec<&CurveSegment> = u.contours().iter().flatten().collect();
        for p in s.iter().map(|x| x.start()) {
            let out = s.iter().filter(|x| x.start() == p).count();
            let into = s.iter().filter(|x| x.end() == p).count();
            assert_eq!(out, into, "{p:?}");
        }
    }
}

#[test]
fn quadratics_the_rounding_made_cross_become_line_chains() {
    // small random glyphs (from a search over random quadratic glyphs) whose rounded curves crossed or touched away
    // from a shared end: the quadratics behind the failing links are redrawn as line chains (within a step of the
    // curve) and the union closes, every vertex balanced; the last glyph, a few steps across, ends all in lines
    let q = CurveSegment::Quad;
    let l = CurveSegment::Line;
    for contours in [
        vec![
            vec![
                q([7, 69], [13, 70], [80, 41]),
                l([80, 41], [68, 25]),
                q([68, 25], [44, 41], [7, 69]),
            ],
            vec![
                q([95, 73], [76, 61], [72, 39]),
                l([72, 39], [73, 49]),
                q([73, 49], [62, 2], [95, 73]),
            ],
        ],
        vec![
            vec![
                q([161, 42], [144, 110], [3, 18]),
                l([3, 18], [126, 170]),
                q([126, 170], [117, 166], [161, 42]),
            ],
            vec![
                q([89, 148], [173, 9], [9, 80]),
                l([9, 80], [106, 34]),
                q([106, 34], [13, 1], [89, 148]),
            ],
        ],
        vec![
            vec![
                q([4, 0], [2, 2], [1, 1]),
                l([1, 1], [5, 0]),
                q([5, 0], [0, 4], [4, 0]),
            ],
            vec![
                q([3, 2], [4, 6], [3, 1]),
                l([3, 1], [0, 5]),
                q([0, 5], [1, 3], [3, 2]),
            ],
        ],
    ] {
        let u = union_nonzero(&CurveGlyph::new('r', contours, 0).unwrap())
            .unwrap_or_else(|e| panic!("{e}"));
        let s: Vec<&CurveSegment> = u.contours().iter().flatten().collect();
        for p in s.iter().map(|x| x.start()) {
            assert_eq!(
                s.iter().filter(|x| x.start() == p).count(),
                s.iter().filter(|x| x.end() == p).count(),
                "{p:?}"
            );
        }
    }
}

/// Two combs of `n` teeth (2 wide every 4, 4n long) laid across each other: n * n crossings of lines
fn combs(n: i32) -> CurveGlyph {
    let comb = |horizontal: bool| {
        let len = 4 * n + 4;
        let mut pts: Vec<[i32; 2]> = vec![[0, 0]];
        for i in 0..n {
            let x0 = 4 * i + 1;
            pts.extend([[x0, 0], [x0, -len], [x0 + 2, -len], [x0 + 2, 0]]);
        }
        pts.extend([[4 * n + 1, 0], [4 * n + 1, 2], [0, 2]]);
        let pts: Vec<[i32; 2]> = if horizontal {
            pts.iter().map(|p| [-p[1] - 2, p[0]]).collect()
        } else {
            pts.iter().map(|p| [p[0], p[1] + len]).collect()
        };
        let k = pts.len();
        (0..k)
            .map(|i| CurveSegment::Line(pts[i], pts[(i + 1) % k]))
            .collect::<Vec<_>>()
    };
    CurveGlyph::new('c', vec![comb(false), comb(true)], 10).unwrap()
}

#[test]
fn many_crossings_are_bounded_by_the_work_budget() {
    // the union of two crossed combs grows with n^2 crossings and more: every stage draws on MAX_UNION_WORK, so a
    // large one is refused by name within a bounded time instead of running for minutes (100 teeth took 99 s
    // before every stage drew on it); a small one is done
    for (n, want_done) in [(10, true), (400, false)] {
        let r = union_nonzero(&combs(n));
        println!("combs {n}: {:?}", r.as_ref().map(|u| u.contours().len()));
        if want_done {
            assert!(r.is_ok(), "{r:?}");
        } else {
            assert_eq!(r.err(), Some(UnionError::TooComplex { ch: 'c' }));
        }
    }
}

#[test]
fn a_glyph_beyond_the_work_bound_is_refused() {
    // 1025 squares (4100 pieces): the all-pairs stages alone need more than MAX_UNION_WORK, refused by name before
    // they run; 256 squares are within it
    let squares = |n: i32| {
        (0..n)
            .map(|i| rect(i * 20, 0, i * 20 + 10, 10))
            .collect::<Vec<_>>()
    };
    let over = CurveGlyph::new('n', squares(1025), 0).unwrap();
    assert_eq!(
        union_nonzero(&over),
        Err(UnionError::TooComplex { ch: 'n' })
    );
    let within = CurveGlyph::new('n', squares(256), 0).unwrap();
    assert_eq!(union_nonzero(&within).map(|u| u.contours().len()), Ok(256));
}

#[test]
fn two_quadratics_on_one_parabola() {
    // a parabola and a piece of it (its first quarter: (0, 0)-(2, 4)-(4, 6) of (0, 0)-(8, 16)-(16, 0), scaled):
    // the two curves lie on one another along a stretch but are not the same quadratic, so their crossings are a
    // stretch, not points. Long (at 100 times): the search stops at MAX_CROSS_WORK and says so
    let parabola = |k: i32, c: [i32; 2], b: [i32; 2]| {
        vec![
            vec![
                CurveSegment::Quad([0, 0], [8 * k, 16 * k], [16 * k, 0]),
                CurveSegment::Line([16 * k, 0], [0, 0]),
            ],
            vec![
                CurveSegment::Quad([0, 0], [c[0] * k, c[1] * k], [b[0] * k, b[1] * k]),
                CurveSegment::Line([b[0] * k, b[1] * k], [0, 0]),
            ],
        ]
    };
    let long = CurveGlyph::new('P', parabola(100, [2, 4], [4, 6]), 0).unwrap();
    assert_eq!(
        union_nonzero(&long),
        Err(UnionError::CurvesOverlap { ch: 'P' })
    );
    // short: the halving ends and cuts the stretch at every grid step; the bundle that leaves open is redrawn as
    // lines and the union closes, every vertex balanced
    let short = CurveGlyph::new('p', parabola(1, [2, 4], [4, 6]), 0).unwrap();
    let u = union_nonzero(&short).unwrap_or_else(|e| panic!("{e}"));
    let s: Vec<&CurveSegment> = u.contours().iter().flatten().collect();
    for p in s.iter().map(|x| x.start()) {
        assert_eq!(
            s.iter().filter(|x| x.start() == p).count(),
            s.iter().filter(|x| x.end() == p).count(),
            "{p:?}"
        );
    }
}

/// The glyph with a copy of itself moved by (300, 200) grid steps laid over it: real curves that overlap (the
/// font's own glyphs have no overlapping contours, so this is how the union meets real curve crossings)
fn overlaid(g: &CurveGlyph) -> CurveGlyph {
    let m = |p: [i32; 2]| [p[0] + 300, p[1] + 200];
    let mut cs = g.contours().to_vec();
    cs.extend(g.contours().iter().map(|c| {
        c.iter()
            .map(|s| match *s {
                CurveSegment::Line(a, b) => CurveSegment::Line(m(a), m(b)),
                CurveSegment::Quad(a, b, d) => CurveSegment::Quad(m(a), m(b), m(d)),
            })
            .collect::<Vec<_>>()
    }));
    CurveGlyph::new(g.codepoint(), cs, g.advance()).unwrap()
}

#[test]
fn real_glyphs_keep_their_coverage_and_lose_their_overlaps() {
    // each page glyph overlaid with a moved copy of itself; per pixel at 48 px per em, the union's coverage
    // equals the overlaid glyph's (both by the reference, non-zero) within the rounding bound, and the union's
    // plain signed area equals the overlaid glyph's filled area
    let f = SfntGlyphs::parse(FONT).unwrap();
    let px = 48.0;
    let size = 64u32;
    let off = [8.0, 12.0];
    let mut overlapped = 0;
    let mut compared = 0usize;
    // every 6th page glyph (the per-pixel reference is O(chords^2) a pixel, slow in a debug test build; the digest
    // test below runs the union over every page glyph)
    let mut tried = 0;
    for ch in PAGE.chars().filter(|c| !c.is_whitespace()).step_by(6) {
        tried += 1;
        let g = overlaid(&f.curves(ch).unwrap());
        let u = union_nonzero(&g).unwrap_or_else(|e| panic!("{e}"));
        let a = coverage_image(&to_ref(&g, px, off), size, size, 64);
        let b = coverage_image(&to_ref(&u, px, off), size, size, 64);
        // a crossing moves at most half a grid step: at 48 px per em that is 48 / 8192 px, so a pixel's
        // coverage moves at most that much per unit of cut length inside it (taken as 4 px here) plus the
        // reference's own flattening at n = 64
        let bound = 4.0 * px / 8192.0 + 1e-3;
        for (x, y) in a.iter().zip(&b) {
            assert!((x - y).abs() <= bound, "{ch:?}: {x} vs {y} (bound {bound})");
            compared += 1;
        }
        let filled: f64 =
            a.iter().sum::<f64>() * f64::from(GRID_PER_EM) * f64::from(GRID_PER_EM) / (px * px);
        let summed = area(&u).abs();
        assert!(
            (filled - summed).abs() <= filled * 1e-3 + 2.0e4,
            "{ch:?}: filled {filled}, summed {summed}"
        );
        if area(&g).abs() > summed + 1.0 {
            overlapped += 1;
        }
    }
    assert!(compared > 0);
    // most overlaid glyphs overlap themselves (their plain sum exceeds the filled area)
    assert!(
        tried >= 20 && overlapped * 10 >= tried * 8,
        "{overlapped} of {tried} glyphs overlapped"
    );
}

#[test]
fn the_union_is_the_same_bytes_on_every_machine() {
    // the union of every overlaid page glyph, its points in order, hashed: a change detector (the oracles above check
    // correctness), pinned from a run of this code and recomputed on every CI machine (x86_64 and arm64), so the
    // same font gives the same bytes everywhere
    let f = SfntGlyphs::parse(FONT).unwrap();
    let mut h = Sha256::new();
    let mut hashed = 0usize;
    for ch in PAGE.chars().filter(|c| !c.is_whitespace()) {
        hashed += 1;
        // the overlaid glyph, so the cuts and their rounding are in the bytes
        let g = overlaid(&f.curves(ch).unwrap());
        let u = union_nonzero(&g).unwrap();
        for c in u.contours() {
            for s in c {
                let pts: &[[i32; 2]] = match s {
                    CurveSegment::Line(a, b) => &[*a, *b],
                    CurveSegment::Quad(a, b, d) => &[*a, *b, *d],
                };
                for p in pts {
                    h.update(p[0].to_le_bytes());
                    h.update(p[1].to_le_bytes());
                }
            }
            h.update(b"|");
        }
        assert_eq!(union_nonzero(&g).unwrap(), u, "{ch:?} twice");
    }
    assert!(hashed >= 150, "{hashed} glyphs hashed");
    let got: String = h.finalize().iter().map(|b| format!("{b:02x}")).collect();
    const PINNED: &str = "cd4304312db5ee1ed2cf7aef88517d0c44c511b683e8be2418a3132e67f2d767";
    assert_eq!(got, PINNED, "the union digest");
}
