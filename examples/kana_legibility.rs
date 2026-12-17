//! Can every kana this crate draws be read as itself? Each of the 46 hiragana and 46 katakana is drawn at 24 and
//! 48 pixels per em from [`generate`]'s field and compared with the kana of real typefaces; the typefaces' best
//! match has to be the kana itself.
//!
//!     cargo run --release --features sfnt --example kana_legibility -- <font> <font> <font> [...]
//!
//! The fonts are only measured against: nothing is read out of them into this crate. Give at least three sans
//! typefaces of different design (weights of one family are one design).
//!
//! The measure: the glyph's grey pixels, its box (longer side) scaled to [`SIDE`] samples, blurred by
//! [`BLUR`] of the box, the mean removed, the length set to 1; the likeness of two glyphs is the inner product.
//! A glyph's answer is the kana with the highest likeness averaged over the fonts.
//!
//! Before this crate's glyphs are looked at, the measure is checked on the fonts themselves, each against the
//! others: at 48 pixels every kana of every font has to be answered as itself, and the misses at 24 pixels have to
//! be exactly [`FONT_MISSES_24`]. Only those directed misses are left to the 48 pixel answer. A glyph also has to
//! be at least as like its own kana as the least like of the fonts' own, per script and size.
//!
//! Small kana: height over the large kana's and the bottom edge lie in the range the fonts span (all letters and
//! fonts in one range, since the crate has one scale and one offset), and the ink stays inside the advance.
//!
//! Anything that can not be measured (a font that does not parse, a kana a font lacks, fewer than three fonts,
//! nothing compared) is a failure. Exit status 0 only when everything above holds.
//!
//! Author: Moroya Sakamoto

use std::collections::BTreeMap;
use std::process::ExitCode;

use alice_font::glyph::{GlyphSdf, GLYPH_SDF_SIZE};
use alice_font::glyph_dispatcher::generate;
use alice_font::outline::sfnt::SfntGlyphs;
use alice_font::MetaFontParams;

const HIRAGANA: &str =
    "あいうえおかきくけこさしすせそたちつてとなにぬねのはひふへほまみむめもやゆよらりるれろわをん";
const KATAKANA: &str =
    "アイウエオカキクケコサシスセソタチツテトナニヌネノハヒフヘホマミムメモヤユヨラリルレロワヲン";
/// (small, large) pairs the fonts' range is taken from
const SMALL: &str = "ぁあぃいぅうぇえぉおっつゃやゅゆょよァアィイゥウェエォオッツャヤュユョヨヮワ";
/// Drawn by this crate and held to the same range, which it does not widen
const SMALL_TOO: &str = "ゎわ";
const SIZES: [usize; 2] = [24, 48];
/// Pixels per em for the small kana's boxes
const BOX_SIZE: usize = 200;
/// Samples along the glyph's box, and the blur's standard deviation as a share of the box
const SIDE: usize = 32;
const BLUR: f64 = 0.06;
/// Subsamples along each side of a pixel when a font's outline is drawn
const SUB: usize = 8;
/// The misses the fonts make among themselves at 24 pixels: (kana, answer)
const FONT_MISSES_24: &[(char, char)] = &[('ぬ', 'め'), ('フ', 'ワ')];

/// Grey pixels, row 0 at the top, two em on a side; the pen starts at (n / 2, 1.4 n)
struct Image {
    n: usize,
    grey: Vec<f64>,
}

impl Image {
    fn em(n: usize, col: f64, row: f64) -> [f64; 2] {
        [col / n as f64 - 0.5, 1.4 - row / n as f64]
    }

    /// A font's outline, non-zero winding, `SUB`² samples per pixel
    fn of_outline(contours: &[Vec<[f32; 2]>], n: usize) -> Self {
        let side = 2 * n;
        let mut grey = vec![0.0; side * side];
        for sub_row in 0..side * SUB {
            let y = Self::em(n, 0.0, (sub_row as f64 + 0.5) / SUB as f64)[1];
            let mut crossings: Vec<(f64, i32)> = Vec::new();
            for contour in contours {
                for (i, a) in contour.iter().enumerate() {
                    let b = contour[(i + 1) % contour.len()];
                    let ([ax, ay], [bx, by]) = (a.map(f64::from), b.map(f64::from));
                    if (ay <= y) != (by <= y) {
                        let x = ax + (y - ay) / (by - ay) * (bx - ax);
                        crossings.push((x, if ay < by { 1 } else { -1 }));
                    }
                }
            }
            crossings.sort_by(|a, b| a.0.total_cmp(&b.0));
            let (mut next, mut winding) = (0, 0);
            for sub_col in 0..side * SUB {
                let x = Self::em(n, (sub_col as f64 + 0.5) / SUB as f64, 0.0)[0];
                while next < crossings.len() && crossings[next].0 <= x {
                    winding += crossings[next].1;
                    next += 1;
                }
                if winding != 0 {
                    grey[sub_row / SUB * side + sub_col / SUB] += 1.0 / (SUB * SUB) as f64;
                }
            }
        }
        Self { n, grey }
    }

    /// This crate's field: each pixel centre's distance, read through the tile's box, as coverage
    fn of_field(sdf: &GlyphSdf, n: usize) -> Self {
        let side = 2 * n;
        let last = (GLYPH_SDF_SIZE - 1) as f64;
        let (x0, y0) = (f64::from(sdf.bbox_min.x), f64::from(sdf.bbox_min.y));
        let w = f64::from(sdf.bbox_max.x) - x0;
        let h = f64::from(sdf.bbox_max.y) - y0;
        let mut grey = vec![0.0; side * side];
        for (i, g) in grey.iter_mut().enumerate() {
            let [x, y] = Self::em(n, (i % side) as f64 + 0.5, (i / side) as f64 + 0.5);
            let (u, v) = ((x - x0) / w * last, (y - y0) / h * last);
            if !(0.0..=last).contains(&u) || !(0.0..=last).contains(&v) {
                continue;
            }
            let (c, r) = (u.min(last - 1.0).floor(), v.min(last - 1.0).floor());
            let (fu, fv) = (u - c, v - r);
            let at = |r: f64, c: f64| f64::from(sdf.data[r as usize * GLYPH_SDF_SIZE + c as usize]);
            let low = at(r, c) * (1.0 - fu) + at(r, c + 1.0) * fu;
            let high = at(r + 1.0, c) * (1.0 - fu) + at(r + 1.0, c + 1.0) * fu;
            *g = (0.5 - (low * (1.0 - fv) + high * fv) * n as f64).clamp(0.0, 1.0);
        }
        Self { n, grey }
    }

    /// The ink's box in pixels (left, top, right, bottom), `None` without ink
    fn ink(&self) -> Option<[f64; 4]> {
        let side = 2 * self.n;
        let cells: Vec<usize> = (0..side * side).filter(|i| self.grey[*i] > 0.5).collect();
        let cols = || cells.iter().map(|i| i % side);
        let (left, right) = (cols().min()?, cols().max()? + 1);
        let (top, bottom) = (cells.first()? / side, cells.last()? / side + 1);
        Some([left, top, right, bottom].map(|v| v as f64))
    }

    /// The ink's box in em (left, bottom, right, top)
    fn ink_em(&self) -> Option<[f64; 4]> {
        let [left, top, right, bottom] = self.ink()?;
        let ([l, t], [r, b]) = (Self::em(self.n, left, top), Self::em(self.n, right, bottom));
        Some([l, b, r, t])
    }

    fn at(&self, row: f64, col: f64) -> f64 {
        let side = 2 * self.n;
        let cell = |r: f64, c: f64| {
            if r < 0.0 || c < 0.0 || r >= side as f64 || c >= side as f64 {
                0.0
            } else {
                self.grey[r as usize * side + c as usize]
            }
        };
        let (r, c) = (row.floor(), col.floor());
        let (fr, fc) = (row - r, col - c);
        (cell(r, c) * (1.0 - fc) + cell(r, c + 1.0) * fc) * (1.0 - fr)
            + (cell(r + 1.0, c) * (1.0 - fc) + cell(r + 1.0, c + 1.0) * fc) * fr
    }

    /// What is compared: the box on `SIDE`² samples (a tenth wider than the box), blurred, mean 0, length 1
    fn shape(&self) -> Option<Vec<f64>> {
        let [left, top, right, bottom] = self.ink()?;
        let long = (right - left).max(bottom - top);
        let step = |i: usize| ((i as f64 + 0.5) / SIDE as f64 * 1.1 - 0.55) * long - 0.5;
        let (row, col) = (f64::midpoint(top, bottom), f64::midpoint(left, right));
        let sampled: Vec<f64> = (0..SIDE * SIDE)
            .map(|i| self.at(row + step(i / SIDE), col + step(i % SIDE)))
            .collect();
        let mut out = blur(&blur(&sampled));
        let mean = out.iter().sum::<f64>() / out.len() as f64;
        for v in &mut out {
            *v -= mean;
        }
        let length = out.iter().map(|v| v * v).sum::<f64>().sqrt();
        (length > 0.0).then(|| out.iter().map(|v| v / length).collect())
    }
}

/// A Gaussian along the rows, mirrored at the ends; the result is transposed, so twice is both directions
fn blur(v: &[f64]) -> Vec<f64> {
    let sigma = SIDE as f64 * BLUR;
    let reach = (4.0 * sigma).round() as isize;
    let weight = |d: isize| (-0.5 * (d as f64 / sigma).powi(2)).exp();
    let total: f64 = (-reach..=reach).map(weight).sum();
    let side = SIDE as isize;
    let mirror = |i: isize| match i {
        _ if i < 0 => -1 - i,
        _ if i >= side => 2 * side - 1 - i,
        _ => i,
    };
    (0..SIDE * SIDE)
        .map(|i| {
            let (row, col) = (i % SIDE, (i / SIDE) as isize);
            let sum: f64 = (-reach..=reach)
                .map(|d| weight(d) * v[row * SIDE + mirror(col + d) as usize])
                .sum();
            sum / total
        })
        .collect()
}

type Shapes = BTreeMap<char, Vec<f64>>;
/// A glyph's image and its advance in em
type Drawn = Result<(Image, f64), String>;

struct Answer {
    best: char,
    own: f64,
    /// own likeness less the best other's
    lead: f64,
}

fn answer(ch: char, shape: &[f64], refs: &[&Shapes], kana: &str) -> Answer {
    let like = |other: &[f64]| shape.iter().zip(other).map(|(x, y)| x * y).sum::<f64>();
    let score = |k: char| refs.iter().map(|r| like(&r[&k])).sum::<f64>() / refs.len() as f64;
    let own = score(ch);
    let other = kana
        .chars()
        .filter(|k| *k != ch)
        .map(|k| (score(k), k))
        .max_by(|a, b| a.0.total_cmp(&b.0))
        .expect("more than one kana");
    Answer {
        best: if own > other.0 { ch } else { other.1 },
        own,
        lead: own - other.0,
    }
}

fn shapes(draw: &dyn Fn(char) -> Drawn, kana: &str) -> Result<Shapes, String> {
    let shape = |c: char| draw(c)?.0.shape().ok_or_else(|| format!("{c}: no ink"));
    kana.chars().map(|c| Ok((c, shape(c)?))).collect()
}

struct Small {
    ch: char,
    /// over the large kana's
    height: f64,
    /// less the large kana's
    bottom: f64,
    right: f64,
    advance: f64,
}

fn small_kana(pairs: &str, draw: &dyn Fn(char) -> Drawn) -> Result<Vec<Small>, String> {
    let ink = |c: char| {
        let (image, advance) = draw(c)?;
        let ink = image.ink_em().ok_or_else(|| format!("{c}: no ink"))?;
        Ok::<_, String>((ink, advance))
    };
    let chars: Vec<char> = pairs.chars().collect();
    chars
        .chunks_exact(2)
        .map(|pair| {
            let ((a, advance), (b, _)) = (ink(pair[0])?, ink(pair[1])?);
            Ok(Small {
                ch: pair[0],
                height: (a[3] - a[1]) / (b[3] - b[1]),
                bottom: a[1] - b[1],
                right: a[2],
                advance,
            })
        })
        .collect()
}

/// The fonts' shapes and the least likeness one of them has to its own kana, per size and script
type Measured = BTreeMap<(usize, &'static str), (Vec<Shapes>, f64)>;

/// Each font against the others
fn self_test(
    names: &[String],
    draw: &dyn Fn(usize, char, usize) -> Drawn,
    faults: &mut Vec<String>,
) -> Result<Measured, String> {
    let mut measured = Measured::new();
    let mut misses = Vec::new();
    for n in SIZES {
        for (script, kana) in [("hiragana", HIRAGANA), ("katakana", KATAKANA)] {
            let sets: Vec<Shapes> = (0..names.len())
                .map(|i| shapes(&|c| draw(i, c, n), kana))
                .collect::<Result<_, _>>()?;
            let (mut right, mut compared, mut least) = (0, 0, f64::MAX);
            for (i, set) in sets.iter().enumerate() {
                let others = sets.iter().enumerate().filter(|(j, _)| *j != i);
                let others: Vec<&Shapes> = others.map(|(_, s)| s).collect();
                for (c, shape) in set {
                    let a = answer(*c, shape, &others, kana);
                    compared += 1;
                    least = least.min(a.own);
                    if a.best == *c {
                        right += 1;
                        continue;
                    }
                    println!("self-test {n} px {}: {c} read as {}", names[i], a.best);
                    if n == 24 {
                        misses.push((*c, a.best));
                    } else {
                        faults.push(format!("self-test {n} px: {c} read as {}", a.best));
                    }
                }
            }
            println!("self-test {n} px {script}: {right} of {compared} right, least own likeness {least:.3}");
            if compared != 46 * names.len() {
                faults.push(format!("self-test {n} px {script}: {compared} compared"));
            }
            measured.insert((n, script), (sets, least));
        }
    }
    misses.sort_unstable();
    misses.dedup();
    if misses != FONT_MISSES_24 {
        faults.push(format!(
            "self-test 24 px: the misses are {misses:?}, the list has {FONT_MISSES_24:?}"
        ));
    }
    Ok(measured)
}

/// This crate's kana against the fonts
fn read_crate(
    measured: &Measured,
    draw: &dyn Fn(char, usize) -> Drawn,
    faults: &mut Vec<String>,
) -> Result<(), String> {
    let mut compared = 0;
    for n in SIZES {
        for (script, kana) in [("hiragana", HIRAGANA), ("katakana", KATAKANA)] {
            let (sets, floor) = &measured[&(n, script)];
            let refs: Vec<&Shapes> = sets.iter().collect();
            let set = shapes(&|c| draw(c, n), kana)?;
            let (mut right, mut wrong, mut faint) = (0, String::new(), String::new());
            let mut nearest = (f64::MAX, ' ');
            for (c, shape) in &set {
                let a = answer(*c, shape, &refs, kana);
                compared += 1;
                if a.best == *c {
                    right += 1;
                    if a.lead < nearest.0 {
                        nearest = (a.lead, *c);
                    }
                } else if n == 24 && FONT_MISSES_24.contains(&(*c, a.best)) {
                    println!("{n} px: {c} read as {}, left to 48 px", a.best);
                } else {
                    wrong += &format!(" {c}→{}", a.best);
                }
                if a.own < *floor {
                    faint += &format!(" {c}{:.2}", a.own);
                }
            }
            println!(
                "{n} px {script}: {right} of {} right, least lead {:.3} ({})",
                set.len(),
                nearest.0,
                nearest.1
            );
            if !wrong.is_empty() {
                faults.push(format!("{n} px {script} read as another:{wrong}"));
            }
            if !faint.is_empty() {
                faults.push(format!(
                    "{n} px {script} less like itself than any font ({floor:.3}):{faint}"
                ));
            }
        }
    }
    println!("compared {compared} glyphs");
    if compared != 4 * 46 {
        faults.push(format!("{compared} glyphs compared"));
    }
    Ok(())
}

fn check_small(fonts: &[Small], ours: &[Small], faults: &mut Vec<String>) {
    let range = |of: fn(&Small) -> f64| {
        let widen = |r: [f64; 2], v: f64| [r[0].min(v), r[1].max(v)];
        fonts.iter().map(of).fold([f64::MAX, f64::MIN], widen)
    };
    let (height, bottom) = (range(|s| s.height), range(|s| s.bottom));
    println!("small kana of the fonts: height {height:.3?}, bottom {bottom:.3?}");
    // both edges of a box are read to one pixel
    let pixel = 1.0 / BOX_SIZE as f64;
    let inside = |v: f64, r: [f64; 2]| v >= r[0] - pixel && v <= r[1] + pixel;
    for s in ours {
        if !inside(s.height, height) || !inside(s.bottom, bottom) || s.right > s.advance {
            faults.push(format!(
                "small {}: height {:.3}, bottom {:.3}, right edge {:.3} of advance {:.3}",
                s.ch, s.height, s.bottom, s.right, s.advance
            ));
        }
    }
    println!("compared {} small kana with {}", ours.len(), fonts.len());
    let pairs = SMALL.chars().count() / 2;
    if ours.len() != pairs + SMALL_TOO.chars().count() / 2 || fonts.len() < 3 * pairs {
        faults.push(format!(
            "{} small kana compared with {}",
            ours.len(),
            fonts.len()
        ));
    }
}

fn run() -> Result<Vec<String>, String> {
    let names: Vec<String> = std::env::args().skip(1).collect();
    if names.len() < 3 {
        return Err(format!("{} fonts given, 3 designs needed", names.len()));
    }
    let read = |p: &String| std::fs::read(p).map_err(|e| format!("{p}: {e}"));
    let bytes: Vec<Vec<u8>> = names.iter().map(read).collect::<Result<_, _>>()?;
    let parse = |b| SfntGlyphs::parse(b).map_err(|e| e.to_string());
    let fonts: Vec<SfntGlyphs> = bytes.iter().map(|b| parse(b)).collect::<Result<_, _>>()?;
    for (name, font) in names.iter().zip(&fonts) {
        let weight = font.weight_class().map_err(|e| e.to_string())?;
        println!("font {name}: face 0, weight {weight:?}");
    }
    let of_font = |i: usize, ch: char, n: usize| -> Drawn {
        let glyph = fonts[i].outline(ch).map_err(|e| e.to_string())?;
        let image = Image::of_outline(&glyph.contours, n);
        Ok((image, f64::from(glyph.advance)))
    };
    let params = MetaFontParams::sans_regular();
    let of_crate = |ch: char, n: usize| -> Drawn {
        let sdf = generate(ch, &params).map_err(|e| format!("{ch}: {e:?}"))?;
        Ok((Image::of_field(&sdf, n), f64::from(sdf.advance)))
    };

    let mut faults = Vec::new();
    let measured = self_test(&names, &of_font, &mut faults)?;
    if !faults.is_empty() {
        faults.push("the measure does not read these fonts, so it can not judge".into());
        return Ok(faults);
    }
    read_crate(&measured, &of_crate, &mut faults)?;
    let mut of_fonts = Vec::new();
    for i in 0..fonts.len() {
        of_fonts.extend(small_kana(SMALL, &|c| of_font(i, c, BOX_SIZE))?);
    }
    let pairs = format!("{SMALL}{SMALL_TOO}");
    let ours = small_kana(&pairs, &|c| of_crate(c, BOX_SIZE))?;
    check_small(&of_fonts, &ours, &mut faults);
    Ok(faults)
}

fn main() -> ExitCode {
    let faults = run().unwrap_or_else(|e| vec![format!("not measured: {e}")]);
    for fault in &faults {
        println!("FAIL {fault}");
    }
    if faults.is_empty() {
        println!("every kana is read as itself");
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
