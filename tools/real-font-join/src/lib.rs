//! One page of text built on the device from a per-page outline subset
//!
//! [`subset`] cuts the page's glyphs out of a TrueType font (done once, where the page is made);
//! [`build_page`] is what the device runs: parse the subset with alice-sfnt, flatten each outline
//! (8 steps per curve) and build its glyph field with `alice_font::outline::rasterize`, each distinct
//! char once, in order of appearance. The same code is exported to wasm (`build_page_wasm`) so the
//! browser run (`web/`, `drive.mjs`) and the native test must give one checksum.

pub mod subset;
pub use subset::{subset, verify_subset};

use alice_font::outline::{rasterize, OutlineGlyph};
use alice_sfnt::{Font, OutlineSink};

/// Steps per curve when flattening (4 doubles the worst distance error, 16 does not improve it)
pub const FLATTEN_STEPS: usize = 8;

/// Checksum of the committed letter page (`fixtures/letter.txt` from `fixtures/letter-subset.ttf`),
/// the same natively and in the browser, on the page's main thread and on a background thread
pub const LETTER_CHECKSUM: u64 = 718_794_785;

struct Flat {
    c: Vec<Vec<[f32; 2]>>,
    cur: Vec<[f32; 2]>,
    s: f32,
    p: [f32; 2],
}
impl OutlineSink for Flat {
    fn move_to(&mut self, x: f32, y: f32) {
        if !self.cur.is_empty() {
            self.c.push(std::mem::take(&mut self.cur));
        }
        self.p = [x * self.s, y * self.s];
        self.cur.push(self.p);
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.p = [x * self.s, y * self.s];
        self.cur.push(self.p);
    }
    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        let (a, b, c) = (self.p, [x1 * self.s, y1 * self.s], [x * self.s, y * self.s]);
        for i in 1..=FLATTEN_STEPS {
            let t = i as f32 / FLATTEN_STEPS as f32;
            let u = 1.0 - t;
            self.cur.push([
                u * u * a[0] + 2.0 * u * t * b[0] + t * t * c[0],
                u * u * a[1] + 2.0 * u * t * b[1] + t * t * c[1],
            ]);
        }
        self.p = c;
    }
    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let (a, b, c, d) = (
            self.p,
            [x1 * self.s, y1 * self.s],
            [x2 * self.s, y2 * self.s],
            [x * self.s, y * self.s],
        );
        for i in 1..=FLATTEN_STEPS {
            let t = i as f32 / FLATTEN_STEPS as f32;
            let u = 1.0 - t;
            let f = |k: usize| {
                u * u * u * a[k]
                    + 3.0 * u * u * t * b[k]
                    + 3.0 * u * t * t * c[k]
                    + t * t * t * d[k]
            };
            self.cur.push([f(0), f(1)]);
        }
        self.p = d;
    }
    fn close(&mut self) {
        if !self.cur.is_empty() {
            self.c.push(std::mem::take(&mut self.cur));
        }
    }
}

/// What [`build_page`] measured and built
#[derive(Debug, Clone, PartialEq)]
pub struct PageBuild {
    pub parse_ms: f64,
    /// from the call to the first glyph built
    pub first_glyph_ms: f64,
    pub total_ms: f64,
    pub glyphs: u32,
    pub inside_texels: u64,
    pub checksum: u64,
    /// the lowest field value over the page (em)
    pub min_em: f32,
}

/// Builds every distinct non-space char of `text` from `font`, timed with `clock` (ms)
///
/// Each glyph must meet the field contract: every value finite, at least one inside (negative) and
/// one outside texel, nothing deeper than 4 spreads inside.
///
/// # Errors
/// A font that does not parse, a char it has no glyph for, a raster error, a glyph breaking the
/// contract, or 0 glyphs built
pub fn build_page(
    font: &[u8],
    text: &str,
    mut clock: impl FnMut() -> f64,
) -> Result<PageBuild, String> {
    let t0 = clock();
    let f = Font::parse(font, 0).map_err(|e| format!("parse: {e:?}"))?;
    let upem = f32::from(f.units_per_em());
    let parse_ms = clock() - t0;
    let (mut first, mut n, mut inside, mut sum, mut min_em) = (f64::NAN, 0u32, 0u64, 0u64, 0f32);
    let mut seen = std::collections::BTreeSet::new();
    for ch in text
        .chars()
        .filter(|c| !c.is_whitespace() && seen.insert(*c))
    {
        let gid = f
            .glyph_index(ch as u32)
            .map_err(|e| format!("{ch}: {e:?}"))?
            .ok_or_else(|| format!("{ch:?}: not in the font"))?;
        let mut fl = Flat {
            c: vec![],
            cur: vec![],
            s: 1.0 / upem,
            p: [0.0; 2],
        };
        f.outline(gid, &mut fl)
            .map_err(|e| format!("{ch}: {e:?}"))?;
        fl.close();
        let advance = f32::from(f.advance(gid).map_err(|e| format!("{ch}: {e:?}"))?) / upem;
        let g = OutlineGlyph {
            codepoint: ch,
            contours: fl.c,
            advance,
        };
        let s = rasterize(&g).map_err(|e| format!("{ch:?}: raster {e:?}"))?;
        if first.is_nan() {
            first = clock() - t0;
        }
        let ins = s.data.iter().filter(|&&d| d < 0.0).count();
        let lowest = s.data.iter().copied().fold(f32::MAX, f32::min);
        if s.data.iter().any(|d| !d.is_finite())
            || ins == 0
            || ins == s.data.len()
            || lowest < -4.0 * alice_font::GLYPH_SDF_SPREAD_EM
        {
            return Err(format!(
                "{ch:?}: breaks the field contract (inside {ins} of {}, lowest {lowest} em)",
                s.data.len()
            ));
        }
        min_em = min_em.min(lowest);
        inside += ins as u64;
        n += 1;
        for &d in &s.data {
            sum = sum
                .wrapping_mul(1_000_003)
                .wrapping_add(u64::from(d.to_bits()));
        }
    }
    if n == 0 {
        return Err("built 0 glyphs".into());
    }
    Ok(PageBuild {
        parse_ms,
        first_glyph_ms: first,
        total_ms: clock() - t0,
        glyphs: n,
        inside_texels: inside,
        checksum: sum % 1_000_000_007,
        min_em,
    })
}

/// A field-shaped loop for comparing engines (web/bench.js runs the same loop in JS): for each texel of
/// a 64 x 64 tile, the distance to the nearest of 64 segments of a circle, `reps` times; returns the sum
/// of the distances, so the work can not be skipped
pub fn bench_field(reps: u32) -> f32 {
    const N: usize = 64;
    const S: usize = 64;
    let mut pts = [(0.0f32, 0.0f32); S + 1];
    for (k, p) in pts.iter_mut().enumerate() {
        let a = k as f32 * std::f32::consts::TAU / S as f32;
        *p = (0.5 + 0.35 * a.cos(), 0.5 + 0.35 * a.sin());
    }
    let mut sum = 0.0f32;
    for _ in 0..reps {
        for r in 0..N {
            for c in 0..N {
                let (px, py) = ((c as f32 + 0.5) / N as f32, (r as f32 + 0.5) / N as f32);
                let mut best = f32::MAX;
                for w in pts.windows(2) {
                    let ((ax, ay), (bx, by)) = (w[0], w[1]);
                    let (dx, dy) = (bx - ax, by - ay);
                    let t =
                        (((px - ax) * dx + (py - ay) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
                    let (qx, qy) = (ax + t * dx - px, ay + t * dy - py);
                    best = best.min(qx * qx + qy * qy);
                }
                sum += best.sqrt();
            }
        }
    }
    sum
}

/// [`bench_field`] with the per-texel work in a small kernel the compiler keeps as its own function, so an
/// engine that only optimizes small functions can optimize it; same sum as `bench_field`
pub fn bench_field_kernel(reps: u32) -> f32 {
    const N: usize = 64;
    const S: usize = 64;
    let mut xs = [0.0f32; S + 1];
    let mut ys = [0.0f32; S + 1];
    for k in 0..=S {
        let a = k as f32 * std::f32::consts::TAU / S as f32;
        xs[k] = 0.5 + 0.35 * a.cos();
        ys[k] = 0.5 + 0.35 * a.sin();
    }
    let mut sum = 0.0f32;
    for _ in 0..reps {
        for r in 0..N {
            for c in 0..N {
                let (px, py) = ((c as f32 + 0.5) / N as f32, (r as f32 + 0.5) / N as f32);
                sum += texel(px, py, &xs, &ys);
            }
        }
    }
    sum
}

/// the distance from (px, py) to the nearest of the segments xs[k]..xs[k + 1]
#[inline(never)]
fn texel(px: f32, py: f32, xs: &[f32; 65], ys: &[f32; 65]) -> f32 {
    let mut best = f32::MAX;
    for k in 0..64 {
        let (ax, ay, bx, by) = (xs[k], ys[k], xs[k + 1], ys[k + 1]);
        let (dx, dy) = (bx - ax, by - ay);
        let t = (((px - ax) * dx + (py - ay) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
        let (qx, qy) = (ax + t * dx - px, ay + t * dy - py);
        best = best.min(qx * qx + qy * qy);
    }
    best.sqrt()
}

#[cfg(target_arch = "wasm32")]
mod web {
    use wasm_bindgen::prelude::*;
    #[wasm_bindgen]
    extern "C" {
        #[wasm_bindgen(js_namespace = performance)]
        fn now() -> f64;
    }
    /// [`super::build_page`] timed with the page's `performance.now`:
    /// `[parse_ms, first_glyph_ms, total_ms, glyphs, inside_texels, checksum, min_em]`
    #[wasm_bindgen(js_name = build_page)]
    pub fn build_page_wasm(font: &[u8], text: &str) -> Result<Vec<f64>, JsValue> {
        let b = super::build_page(font, text, now).map_err(|e| JsValue::from_str(&e))?;
        Ok(vec![
            b.parse_ms,
            b.first_glyph_ms,
            b.total_ms,
            f64::from(b.glyphs),
            b.inside_texels as f64,
            b.checksum as f64,
            f64::from(b.min_em),
        ])
    }
    /// [`super::bench_field`] for the page: the loop's sum (the page takes the time)
    #[wasm_bindgen(js_name = bench_field)]
    pub fn bench_field_wasm(reps: u32) -> f32 {
        super::bench_field(reps)
    }
    /// [`super::bench_field_kernel`] for the page
    #[wasm_bindgen(js_name = bench_field_kernel)]
    pub fn bench_field_kernel_wasm(reps: u32) -> f32 {
        super::bench_field_kernel(reps)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_kernel_loop_has_the_monolithic_loops_sum() {
        for reps in [1, 3] {
            assert_eq!(bench_field_kernel(reps).to_bits(), bench_field(reps).to_bits());
        }
    }
    use crate::subset::{drop_last_contour, subset_with};

    const QUAD: &[u8] = include_bytes!("../../../crates/alice-sfnt/tests/fonts/quad.ttf");
    const LETTER_FONT: &[u8] = include_bytes!("../fixtures/letter-subset.ttf");
    const LETTER: &str = include_str!("../fixtures/letter.txt");

    #[test]
    fn subset_keeps_every_outline_and_advance() {
        // C is a composite (A scaled + O): its parts must be kept and renumbered
        let sub = subset(QUAD, "AOC").unwrap();
        assert_eq!(verify_subset(QUAD, &sub, "AOC"), Ok(3));
        let distinct = LETTER
            .chars()
            .collect::<std::collections::BTreeSet<_>>()
            .len();
        let again = subset(LETTER_FONT, LETTER).unwrap();
        assert_eq!(verify_subset(LETTER_FONT, &again, LETTER), Ok(distinct));
        assert_eq!(
            again, LETTER_FONT,
            "the committed subset is what subset() writes for the page"
        );
    }

    #[test]
    fn a_subset_that_drops_a_contour_is_refused() {
        let quad = Font::parse(QUAD, 0).unwrap();
        let o = quad.glyph_index('O' as u32).unwrap().unwrap();
        let bad = subset_with(
            QUAD,
            "AOC",
            |g, b| if g == o { drop_last_contour(b) } else { b },
        )
        .unwrap();
        let e = verify_subset(QUAD, &bad, "AOC").unwrap_err();
        assert!(e.contains("outline differs"), "{e}");
        // a glyph of several contours keeps the others: the check must still see the missing one
        let font = Font::parse(LETTER_FONT, 0).unwrap();
        let g = font.glyph_index('嬉' as u32).unwrap().unwrap();
        let bad = subset_with(LETTER_FONT, LETTER, |x, b| {
            if x == g {
                drop_last_contour(b)
            } else {
                b
            }
        })
        .unwrap();
        let e = verify_subset(LETTER_FONT, &bad, LETTER).unwrap_err();
        assert!(
            e.starts_with("'嬉'") && e.contains("outline differs"),
            "{e}"
        );
    }

    #[test]
    fn the_letter_builds_to_one_checksum() {
        let b = build_page(LETTER_FONT, LETTER, || 0.0).unwrap();
        assert_eq!(b.glyphs, 76);
        assert!(b.inside_texels > 0 && b.min_em < 0.0);
        assert_eq!(
            b.checksum, LETTER_CHECKSUM,
            "the browser runs (drive.mjs, main and background thread) give this value"
        );
        assert_eq!(
            build_page(LETTER_FONT, LETTER, || 0.0).unwrap().checksum,
            LETTER_CHECKSUM
        );
    }

    #[test]
    fn a_glyph_breaking_the_field_contract_is_refused() {
        // 'O' with its only contour dropped has no inside: the build must say so, not pass it on
        let quad = Font::parse(QUAD, 0).unwrap();
        let o = quad.glyph_index('O' as u32).unwrap().unwrap();
        let bad = subset_with(
            QUAD,
            "O",
            |g, b| if g == o { drop_last_contour(b) } else { b },
        )
        .unwrap();
        let e = build_page(&bad, "O", || 0.0).unwrap_err();
        assert!(e.contains("breaks the field contract"), "{e}");
        assert!(build_page(&subset(QUAD, "O").unwrap(), "O", || 0.0).is_ok());
    }

    #[test]
    fn a_page_with_a_char_the_subset_lacks_is_refused() {
        let e = build_page(LETTER_FONT, "愛", || 0.0).unwrap_err();
        assert!(e.contains("not in the font"), "{e}");
    }
}
