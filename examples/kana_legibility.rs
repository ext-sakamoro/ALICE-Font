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
//! be exactly [`FONT_MISSES_24`]. Only those directed misses are left to the 48 pixel answer.
//!
//! A glyph also has to be as like its own kana as a right skeleton drawn with this crate's line is. That floor is
//! measured per letter and size: each font's glyph is thinned to its centre line, drawn again with this crate's
//! even, round line (the control), and held against the other fonts; the least of the controls is the floor. A
//! control that is not answered as itself, or whose parts or holes are not the glyph's, is left out and listed;
//! with fewer than two left the floor is the least likeness any font has to its own kana (script and size). The
//! floors have to be those in `kana_legibility_floors.txt`, so that another font or another rule is seen.
//!
//! Small kana: height over the large kana's and the bottom edge lie in the range the fonts span (all letters and
//! fonts in one range, since the crate has one scale and one offset), and the ink stays inside the advance.
//!
//! Marked kana (this crate's only: typefaces let the marks touch): the voiced mark is two more parts than the
//! plain kana has, the half voiced one more part with a hole, and each part of a mark is a pixel at 24 pixels per
//! em or more away from all other ink.
//!
//! The long vowel mark has to be answered as itself among the katakana and itself.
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
use alice_font::stroke::Point2;
use alice_font::{MetaFontParams, PenModel};

const HIRAGANA: &str =
    "あいうえおかきくけこさしすせそたちつてとなにぬねのはひふへほまみむめもやゆよらりるれろわをん";
const KATAKANA: &str =
    "アイウエオカキクケコサシスセソタチツテトナニヌネノハヒフヘホマミムメモヤユヨラリルレロワヲン";
/// (small, large) pairs the fonts' range is taken from
const SMALL: &str = "ぁあぃいぅうぇえぉおっつゃやゅゆょよァアィイゥウェエォオッツャヤュユョヨヮワ";
/// Drawn by this crate and held to the same range, which it does not widen
const SMALL_TOO: &str = "ゎわ";
/// (marked, plain) pairs: two ticks, and a ring
const VOICED: &str =
    "がかぎきぐくげけごこざさじしずすぜせぞそだたぢちづつでてどとばはびひぶふべへぼほゔうガカギキグクゲケゴコザサジシズスゼセゾソダタヂチヅツデテドトバハビヒブフベヘボホヴウ";
const HALF_VOICED: &str = "ぱはぴひぷふぺへぽほパハピヒプフペヘポホ";
const LONG: char = 'ー';
/// Least space around a mark: a pixel at the smallest size, less the pixel its edge is read to
const MARK_GAP: f64 = 1.0 / SIZES[0] as f64 - 1.0 / BOX_SIZE as f64;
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
/// `<kana> <floor at 24 px> <floor at 48 px>` per line
const FLOORS: &str = include_str!("kana_legibility_floors.txt");
/// Pixels per em a font's glyph is thinned at
const THIN_SIZE: usize = 200;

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

/// The connected groups of the cells `of` on a `side`² grid, diagonal neighbours included or not
fn groups(of: &dyn Fn(usize) -> bool, side: usize, diagonal: bool) -> Vec<Vec<usize>> {
    let (mut seen, mut out) = (vec![false; side * side], Vec::new());
    for first in 0..side * side {
        if seen[first] || !of(first) {
            continue;
        }
        seen[first] = true;
        let (mut cells, mut next) = (vec![first], 0);
        while next < cells.len() {
            let i = cells[next];
            next += 1;
            let (row, col) = (i / side, i % side);
            for r in row.saturating_sub(1)..(row + 2).min(side) {
                for c in col.saturating_sub(1)..(col + 2).min(side) {
                    let j = r * side + c;
                    if (diagonal || r == row || c == col) && !seen[j] && of(j) {
                        seen[j] = true;
                        cells.push(j);
                    }
                }
            }
        }
        out.push(cells);
    }
    out
}

impl Image {
    /// How many parts the ink has, and how many holes
    fn parts_and_holes(&self) -> (usize, usize) {
        let ink = |i: usize| self.grey[i] > 0.5;
        let side = 2 * self.n;
        let holes = groups(&|i| !ink(i), side, false).len() - 1;
        (groups(&ink, side, true).len(), holes)
    }

    /// The ink thinned to lines one cell wide (Zhang and Suen 1984)
    fn centre_line(&self) -> Vec<usize> {
        let side = 2 * self.n;
        let mut ink: Vec<bool> = self.grey.iter().map(|g| *g > 0.5).collect();
        let mut pass = 0;
        let mut quiet = 0;
        while quiet < 2 {
            let gone: Vec<usize> = (0..side * side)
                .filter(|i| ink[*i])
                .filter(|i| {
                    // the eight neighbours, from above, clockwise
                    let around = [
                        i - side,
                        i - side + 1,
                        i + 1,
                        i + side + 1,
                        i + side,
                        i + side - 1,
                        i - 1,
                        i - side - 1,
                    ]
                    .map(|j| ink[j]);
                    let inked = around.iter().filter(|a| **a).count();
                    let begins = (0..8).filter(|k| !around[*k] && around[(k + 1) % 8]);
                    let [up, _, right, _, down, _, left, _] = around;
                    let edge = if pass % 2 == 0 {
                        !(up && right && down) && !(right && down && left)
                    } else {
                        !(up && right && left) && !(up && down && left)
                    };
                    (2..=6).contains(&inked) && begins.count() == 1 && edge
                })
                .collect();
            quiet = if gone.is_empty() { quiet + 1 } else { 0 };
            for i in gone {
                ink[i] = false;
            }
            pass += 1;
        }
        (0..side * side).filter(|i| ink[*i]).collect()
    }

    /// Half the thickness of the ink in em: the median distance from the centre line to the nearest bare cell
    fn half_width(&self, line: &[usize]) -> f64 {
        let side = 2 * self.n;
        let place = |i: usize| ((i / side) as f64, (i % side) as f64);
        let bare = |i: usize| self.grey[i] <= 0.5;
        let rim: Vec<(f64, f64)> = (side..side * (side - 1))
            .filter(|i| bare(*i) && [i - 1, i + 1, i - side, i + side].iter().any(|j| !bare(*j)))
            .map(place)
            .collect();
        let near = |i: &usize| {
            let (r, c) = place(*i);
            let all = rim.iter().map(|(y, x)| (y - r).hypot(x - c));
            all.fold(f64::MAX, f64::min) - 0.5
        };
        let mut widths: Vec<f64> = line.iter().map(near).collect();
        widths.sort_by(f64::total_cmp);
        widths[widths.len() / 2] / self.n as f64
    }

    /// Points in em drawn with an even, round line
    fn of_line(points: &[[f64; 2]], half: f64, n: usize) -> Self {
        let side = 2 * n;
        let mut near = vec![f64::MAX; side * side];
        let reach = half + 1.0 / n as f64;
        for [x, y] in points {
            let (col, row) = ((x + 0.5) * n as f64, (1.4 - y) * n as f64);
            let span = |v: f64| {
                let r = reach * n as f64;
                (v - r).max(0.0) as usize..((v + r) as usize + 1).min(side)
            };
            for r in span(row) {
                for c in span(col) {
                    let d = (r as f64 + 0.5 - row).hypot(c as f64 + 0.5 - col);
                    let cell = &mut near[r * side + c];
                    *cell = cell.min(d);
                }
            }
        }
        let cover = |d: f64| (0.5 + half * n as f64 - d).clamp(0.0, 1.0);
        let grey = near.into_iter().map(cover).collect();
        Self { n, grey }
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

/// The fonts' shapes and the floor of each kana, per size and script
type Measured = BTreeMap<(usize, &'static str), (Vec<Shapes>, BTreeMap<char, f64>)>;

/// A font's glyph as its centre line and half its thickness, in em
struct Thinned {
    points: Vec<[f64; 2]>,
    half: f64,
    /// why it can not be a control
    broken: Option<String>,
}

fn thin(image: &Image, half: f64) -> Thinned {
    let (side, line) = (2 * image.n, image.centre_line());
    let em = |i: &usize| Image::em(image.n, (i % side) as f64 + 0.5, (i / side) as f64 + 0.5);
    let points: Vec<[f64; 2]> = line.iter().map(em).collect();
    let (was, is) = (
        image.parts_and_holes(),
        Image::of_line(&points, half, image.n).parts_and_holes(),
    );
    Thinned {
        half: image.half_width(&line),
        points,
        broken: (was != is).then(|| format!("(parts, holes) {was:?} became {is:?}")),
    }
}

/// The floor of every kana: the least of its usable controls, `least` with fewer than two
fn floors(
    names: &[String],
    sets: &[Shapes],
    thinned: &[BTreeMap<char, Thinned>],
    (n, half, kana, least): (usize, f64, &str, f64),
) -> Result<BTreeMap<char, f64>, String> {
    let mut out = BTreeMap::new();
    let (mut used, mut redrawn) = (0, (f64::MAX, ' ', 0.0));
    for c in kana.chars() {
        let mut scores = Vec::new();
        for (i, name) in names.iter().enumerate() {
            let t = &thinned[i][&c];
            let draw = |half: f64| Image::of_line(&t.points, half, n).shape();
            let (control, own) = draw(half)
                .zip(draw(t.half))
                .ok_or_else(|| format!("{c}: thinned to nothing"))?;
            let back: f64 = own.iter().zip(&sets[i][&c]).map(|(x, y)| x * y).sum();
            redrawn.2 += back;
            if back < redrawn.0 {
                (redrawn.0, redrawn.1) = (back, c);
            }
            let others = sets.iter().enumerate().filter(|(j, _)| *j != i);
            let a = answer(
                c,
                &control,
                &others.map(|(_, s)| s).collect::<Vec<_>>(),
                kana,
            );
            let read = (a.best != c).then(|| format!("read as {}", a.best));
            match t.broken.clone().or(read) {
                Some(why) => println!("control {n} px {name}: {c} left out, {why}"),
                None => scores.push(a.own),
            }
        }
        used += scores.len();
        let low = scores.iter().copied().fold(f64::MAX, f64::min);
        if scores.len() < 2 {
            println!(
                "floor {n} px: {c} has {} controls, {least:.3} stays",
                scores.len()
            );
        }
        out.insert(c, if scores.len() < 2 { least } else { low });
    }
    let all = (names.len() * out.len()) as f64;
    println!(
        "controls {n} px: {used} of {all} used; thinned and drawn in the font's own weight: likeness to the glyph {:.3} on average, least {:.3} ({})",
        redrawn.2 / all,
        redrawn.0,
        redrawn.1
    );
    Ok(out)
}

/// The measured floors against the written ones
fn check_floors(measured: &Measured, faults: &mut Vec<String>) {
    let mut table = String::new();
    for (script, kana) in [("hiragana", HIRAGANA), ("katakana", KATAKANA)] {
        for c in kana.chars() {
            let [a, b] = SIZES.map(|n| measured[&(n, script)].1[&c]);
            table += &format!("{c} {a:.3} {b:.3}\n");
        }
    }
    let rows = table.lines().count();
    let same = table
        .lines()
        .zip(FLOORS.lines())
        .filter(|(a, b)| a == b)
        .count();
    println!("floors: {same} of {rows} as written");
    if rows != 92 || table != FLOORS {
        println!("the floors measured:\n{table}");
        faults.push(format!("floors: {same} of {rows} are the written ones"));
    }
}

/// Each font against the others
fn self_test(
    names: &[String],
    draw: &dyn Fn(usize, char, usize) -> Drawn,
    half: f64,
    faults: &mut Vec<String>,
) -> Result<Measured, String> {
    let mut measured = Measured::new();
    let both = format!("{HIRAGANA}{KATAKANA}");
    let line = |i, c| Ok::<_, String>((c, thin(&draw(i, c, THIN_SIZE)?.0, half)));
    let thinned: Vec<BTreeMap<char, Thinned>> = (0..names.len())
        .map(|i| both.chars().map(|c| line(i, c)).collect())
        .collect::<Result<_, _>>()?;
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
            let floor = floors(names, &sets, &thinned, (n, half, kana, least))?;
            measured.insert((n, script), (sets, floor));
        }
    }
    misses.sort_unstable();
    misses.dedup();
    if misses != FONT_MISSES_24 {
        faults.push(format!(
            "self-test 24 px: the misses are {misses:?}, the list has {FONT_MISSES_24:?}"
        ));
    }
    check_floors(&measured, faults);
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
            let (sets, floors) = &measured[&(n, script)];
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
                if a.own < floors[c] {
                    faint += &format!(" {c}{:.3}<{:.3}", a.own, floors[c]);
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
                faults.push(format!("{n} px {script} under the floor:{faint}"));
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

/// The space between two groups of cells, in cells
fn space(a: &[usize], b: &[usize], side: usize) -> f64 {
    let far = |i: usize, j: usize| {
        let gap = |v: usize, w: usize| v.abs_diff(w) as f64;
        gap(i / side, j / side).hypot(gap(i % side, j % side))
    };
    let each = a.iter().flat_map(|i| b.iter().map(move |j| far(*i, *j)));
    each.fold(f64::MAX, f64::min) - 1.0
}

/// The parts and the space of every mark this crate draws
fn check_marks(draw: &dyn Fn(char) -> Drawn, faults: &mut Vec<String>) -> Result<(), String> {
    let (mut compared, mut least) = (0, (f64::MAX, ' '));
    for (pairs, ticks, ring) in [(VOICED, 2, 0), (HALF_VOICED, 1, 1)] {
        let chars: Vec<char> = pairs.chars().collect();
        for pair in chars.chunks_exact(2) {
            compared += 1;
            let (marked, plain) = (draw(pair[0])?.0, draw(pair[1])?.0);
            let ((parts, holes), was) = (marked.parts_and_holes(), plain.parts_and_holes());
            if (parts, holes) != (was.0 + ticks, was.1 + ring) {
                let c = pair[0];
                faults.push(format!(
                    "mark of {c}: (parts, holes) {:?}, {was:?} without it",
                    (parts, holes)
                ));
                continue;
            }
            let side = 2 * marked.n;
            let mut all = groups(&|i| marked.grey[i] > 0.5, side, true);
            // the marks are the parts furthest to the upper right
            let low = |part: &Vec<usize>| {
                let up_right = part.iter().map(|i| side + i % side - i / side);
                up_right.min().expect("a group has a cell")
            };
            all.sort_by_key(|part| std::cmp::Reverse(low(part)));
            for (i, part) in all[..ticks].iter().enumerate() {
                let others = all.iter().enumerate().filter(|(j, _)| *j != i);
                let gap = others
                    .map(|(_, o)| space(part, o, side))
                    .fold(f64::MAX, f64::min)
                    / marked.n as f64;
                if gap < least.0 {
                    least = (gap, pair[0]);
                }
                if gap < MARK_GAP {
                    faults.push(format!("mark of {}: {gap:.3} em from other ink", pair[0]));
                }
            }
        }
    }
    println!(
        "compared {compared} marked kana, least space {:.3} em ({})",
        least.0, least.1
    );
    if compared != 52 {
        faults.push(format!("{compared} marked kana compared"));
    }
    Ok(())
}

/// The long vowel mark among the katakana and itself
fn check_long(
    fonts: usize,
    of_font: &dyn Fn(usize, char, usize) -> Drawn,
    of_crate: &dyn Fn(char, usize) -> Drawn,
    faults: &mut Vec<String>,
) -> Result<(), String> {
    let kana = format!("{KATAKANA}{LONG}");
    for n in SIZES {
        let sets: Vec<Shapes> = (0..fonts)
            .map(|i| shapes(&|c| of_font(i, c, n), &kana))
            .collect::<Result<_, _>>()?;
        let shape = of_crate(LONG, n)?.0.shape();
        let shape = shape.ok_or_else(|| format!("{LONG}: no ink"))?;
        let a = answer(LONG, &shape, &sets.iter().collect::<Vec<_>>(), &kana);
        println!("{n} px {LONG}: read as {}, lead {:.3}", a.best, a.lead);
        if a.best != LONG {
            faults.push(format!("{n} px: {LONG} read as {}", a.best));
        }
    }
    Ok(())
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
    let pen = PenModel::from_params(&params);
    let [across, down] =
        [(1.0, 0.0), (0.0, 1.0)].map(|(x, y)| f64::from(pen.half_width(Point2::new(x, y))));
    println!("half of this crate's line: {across:.4} em level, {down:.4} em upright");
    let half = f64::midpoint(across, down);
    let measured = self_test(&names, &of_font, half, &mut faults)?;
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
    check_marks(&|c| of_crate(c, BOX_SIZE), &mut faults)?;
    check_long(fonts.len(), &of_font, &of_crate, &mut faults)?;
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
