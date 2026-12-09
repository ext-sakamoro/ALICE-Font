//! alice-sfnt against an independent reader on valid fonts: every glyph's outline, every advance, and the cmap
//! over the BMP plus the supplementary planes' first code points must agree.
//!
//! The reference reads the raw tables with read-fonts (glyf points and flags, composite components, hmtx, cmap
//! subtables) and builds outlines here by the TrueType rules ([`ref_contours`], [`segments`], unit-tested at the
//! end of this file). CFF / CFF2 charstrings are evaluated by skrifa (the same project's outline layer). Both
//! readers' outlines are compared as closed cycles of segments: where a contour starts and whether its last line
//! back to the start is written out are not part of the shape. A line to the point it starts from and a contour
//! whose points all coincide draw nothing; they are dropped on both sides and counted per side ([`Counts`]).
//!
//! Fonts: tests/fonts/* (made by tests/fonts/make_test_fonts.py) always; the counts on them are pinned
//! ([`COMMITTED`]), so a reader that starts or stops needing an adjustment fails. With
//! ALICE_SFNT_SYSTEM_FONTS=1, also every .ttf / .otf / .ttc under the system font directories and the
//! directories in ALICE_SFNT_FONT_DIRS (`:`-separated): a local run in a release build; nothing derived from
//! those fonts is committed, and its counts are printed, not pinned. Any difference fails, and so does a run
//! that compared no glyph.
//!
//! The reference was ttf-parser 0.25.1 until 2026-12-09 (it is unmaintained, RUSTSEC-2026-0192). What that
//! reader needed adjusting, measured on main 207fb05, is kept here as the baseline the new reference is
//! measured against ([`TTF_PARSER_BASELINE`]).

use alice_sfnt::{fonts_in, ErrorKind, Font, OutlineSink};
use skrifa::instance::{LocationRef, Size};
use skrifa::outline::DrawSettings;
use skrifa::raw::tables::glyf::{Anchor, CompositeGlyphFlags, Glyph};
use skrifa::raw::types::Tag;
use skrifa::raw::{FontRef, TableProvider};
use skrifa::{GlyphId, MetadataProvider};
use std::path::{Path, PathBuf};

/// ttf-parser 0.25.1 (the reference before 2026-12-09): how often each of its adjustments fired.
/// (committed fonts, system fonts: 375 files / 792 faces / 2,408,382 glyphs, one desktop system font set)
/// - close markers dropped (ttf-parser did not close the last CFF2 contour): 0, 4,882
/// - an outline with an empty bounding box dropped by ttf-parser: 4, 16,946
/// - cmap glyph 0 read as no glyph (format 4 delta wrapping to 0): 5, 753
/// - glyf read directly (its gvar path failed on some variable fonts): 0, 2,968
/// - a font ttf-parser could not draw (cubic2.otf, CFF2 without a variation store): 4, 4
/// - faces ttf-parser could not open: 0, 1; code points only alice-sfnt mapped: 0, 10
///
/// With the raw-table reference none of these is an adjustment any more: each would now show as a
/// difference, and on the committed fonts and the system fonts above none does.
pub const TTF_PARSER_BASELINE: &str =
    "close 0/4882, empty-bbox 4/16946, cmap0 5/753, glyf-direct 0/2968, \
     cannot-draw 4/4, cannot-open 0/1, only-ours 0/10";

/// The new reference on the system fonts above (2026-12-09, a local run, not pinned): 0 differences;
/// zero-length lines 36,290 (alice-sfnt) / 8,656 (reference), degenerate contours 26,579 / 26,711, glyf
/// cubic 0, glyphs both refuse 0, glyphs alice-sfnt refuses that the reference draws as nothing 0, faces
/// without head / maxp 1 (a bitmap-only font with bhed). alice-sfnt writes the closing line
/// of a contour that ends on its start point; it leaves out the one-point contours the reference counts.
/// Not exercised by any font here: point-anchored components and SCALED_COMPONENT_OFFSET (0 of 2,126,426
/// components); the reference applies both per the spec.
///
/// what one run compared and every adjustment it made, by name
#[derive(Default, Debug, PartialEq, Eq, Clone, Copy)]
struct Counts {
    faces: usize,
    glyphs: usize,
    lookups: usize,
    /// glyphs alice-sfnt reports as Unsupported (CFF seac)
    unsupported: usize,
    /// lines to their own start point removed, alice-sfnt side / reference side
    zero_lines_ours: usize,
    zero_lines_ref: usize,
    /// contours of one point (or all points coinciding) removed, alice-sfnt side / reference side
    degenerate_ours: usize,
    degenerate_ref: usize,
    /// glyf glyphs with the cubic flag: the reference here does not build them (skipped, counted)
    ref_glyf_cubic: usize,
    /// glyphs both sides refuse (alice-sfnt an error, the reference unreadable)
    both_refuse: usize,
    /// glyphs alice-sfnt refuses that the reference draws as nothing (no contour after canonical)
    ours_err_ref_empty: usize,
    /// faces the reference cannot open
    ref_cannot_open: usize,
    /// faces without head or maxp (both readers refuse them)
    no_head_or_maxp: usize,
}

/// the pinned counts of the committed fonts (tests/fonts): a change is a change in a reader
const COMMITTED: Counts = Counts {
    faces: 6,
    glyphs: 30,
    lookups: 393_216,
    unsupported: 0,
    zero_lines_ours: 0,
    zero_lines_ref: 0,
    degenerate_ours: 0,
    degenerate_ref: 0,
    ref_glyf_cubic: 0,
    both_refuse: 0,
    ours_err_ref_empty: 0,
    ref_cannot_open: 0,
    no_head_or_maxp: 0,
};

fn system_fonts() -> bool {
    std::env::var("ALICE_SFNT_SYSTEM_FONTS").as_deref() == Ok("1")
}

type Pt = (f32, f32);

/// one segment of a closed contour, from its start point: a line or a quadratic / cubic Bézier
#[derive(Clone, Copy, PartialEq, Debug)]
enum Seg {
    Line(Pt, Pt),
    Quad(Pt, Pt, Pt),
    Cubic(Pt, Pt, Pt, Pt),
}

impl Seg {
    fn start(self) -> Pt {
        match self {
            Seg::Line(a, _) | Seg::Quad(a, _, _) | Seg::Cubic(a, _, _, _) => a,
        }
    }
    fn end(self) -> Pt {
        match self {
            Seg::Line(_, b) | Seg::Quad(_, _, b) | Seg::Cubic(_, _, _, b) => b,
        }
    }
    fn points(self) -> Vec<Pt> {
        match self {
            Seg::Line(a, b) => vec![a, b],
            Seg::Quad(a, c, b) => vec![a, c, b],
            Seg::Cubic(a, c, d, b) => vec![a, c, d, b],
        }
    }
}

/// The segments of one closed TrueType contour (on-curve flag per point): two off-curve points in a row
/// imply an on-curve point at their midpoint; the contour closes back to its start. It starts at the first
/// on-curve point, or, with none, at the midpoint of the first two points. A contour of one point draws
/// nothing.
fn segments(c: &[(Pt, bool)]) -> Vec<Seg> {
    let n = c.len();
    if n < 2 {
        return Vec::new();
    }
    let mid = |a: Pt, b: Pt| ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0);
    // the start point and the index of the point after it
    let (start, from) = match c.iter().position(|p| p.1) {
        Some(i) => (c[i].0, i + 1),
        None => (mid(c[0].0, c[1].0), 1),
    };
    let mut out = Vec::new();
    let mut at = start;
    let mut ctrl: Option<Pt> = None;
    for k in 0..n {
        let (p, on) = c[(from + k) % n];
        match (ctrl, on) {
            (None, true) => {
                out.push(Seg::Line(at, p));
                at = p;
            }
            (None, false) => ctrl = Some(p),
            (Some(q), true) => {
                out.push(Seg::Quad(at, q, p));
                at = p;
                ctrl = None;
            }
            (Some(q), false) => {
                let m = mid(q, p);
                out.push(Seg::Quad(at, q, m));
                at = m;
                ctrl = Some(p);
            }
        }
    }
    // back to the start (the loop ends on the start point itself when it was an on-curve point)
    match ctrl {
        Some(q) => out.push(Seg::Quad(at, q, start)),
        None if at != start => out.push(Seg::Line(at, start)),
        None => {}
    }
    out
}

/// Drop lines to their own start and contours that draw nothing (one point, or every point the same);
/// returns how many lines and contours were dropped.
fn canonical(cs: Vec<Vec<Seg>>) -> (Vec<Vec<Seg>>, usize, usize) {
    let (mut lines, mut degenerate) = (0, 0);
    let mut out = Vec::new();
    for c in cs {
        let before = c.len();
        let c: Vec<Seg> = c
            .into_iter()
            .filter(|s| !matches!(s, Seg::Line(a, b) if a == b))
            .collect();
        lines += before - c.len();
        let p0 = c.first().map(|s| s.start());
        if c.is_empty() || c.iter().all(|s| s.points().iter().all(|&p| Some(p) == p0)) {
            degenerate += 1;
            continue;
        }
        out.push(c);
    }
    (out, lines, degenerate)
}

/// two closed contours are the same shape when one is the other started at another segment
fn same_cycle(a: &[Seg], b: &[Seg]) -> bool {
    a.len() == b.len()
        && (0..b.len()).any(|r| a.iter().zip(b.iter().cycle().skip(r)).all(|(x, y)| x == y))
}

fn same_shape(a: &[Vec<Seg>], b: &[Vec<Seg>]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| same_cycle(x, y))
}

/// what a pen draws, as closed contours of segments (each contour closes back to its move)
#[derive(Default)]
struct Pen {
    contours: Vec<Vec<Seg>>,
    start: Pt,
    at: Pt,
}

impl Pen {
    fn push(&mut self, s: Seg) {
        if let Some(c) = self.contours.last_mut() {
            c.push(s);
        }
        self.at = s.end();
    }
    fn close_current(&mut self) {
        if self.at != self.start && !self.contours.is_empty() {
            let (a, b) = (self.at, self.start);
            self.push(Seg::Line(a, b));
        }
    }
    fn done(mut self) -> Vec<Vec<Seg>> {
        self.close_current();
        self.contours
    }
}

impl OutlineSink for Pen {
    fn move_to(&mut self, x: f32, y: f32) {
        self.close_current();
        self.contours.push(Vec::new());
        self.start = (x, y);
        self.at = (x, y);
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.push(Seg::Line(self.at, (x, y)));
    }
    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        self.push(Seg::Quad(self.at, (x1, y1), (x, y)));
    }
    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        self.push(Seg::Cubic(self.at, (x1, y1), (x2, y2), (x, y)));
    }
    fn close(&mut self) {
        self.close_current();
        self.at = self.start;
    }
}

impl skrifa::outline::OutlinePen for Pen {
    fn move_to(&mut self, x: f32, y: f32) {
        OutlineSink::move_to(self, x, y)
    }
    fn line_to(&mut self, x: f32, y: f32) {
        OutlineSink::line_to(self, x, y)
    }
    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        OutlineSink::quad_to(self, x1, y1, x, y)
    }
    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        OutlineSink::curve_to(self, x1, y1, x2, y2, x, y)
    }
    fn close(&mut self) {
        OutlineSink::close(self)
    }
}

/// why the reference does not build a glyf glyph
#[derive(Debug)]
enum RefSkip {
    Cubic,
    Unreadable(String),
}

/// an affine map [a, b, c, d, e, f]: x' = a·x + c·y + e, y' = b·x + d·y + f
type Aff = [f32; 6];
const ID: Aff = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

fn apply(t: &Aff, (x, y): Pt) -> Pt {
    (t[0] * x + t[2] * y + t[4], t[1] * x + t[3] * y + t[5])
}

/// `outer` after `inner` (the matrix product outer · inner)
fn compose(outer: &Aff, inner: &Aff) -> Aff {
    let (o, i) = (outer, inner);
    [
        o[0] * i[0] + o[2] * i[1],
        o[1] * i[0] + o[3] * i[1],
        o[0] * i[2] + o[2] * i[3],
        o[1] * i[2] + o[3] * i[3],
        o[0] * i[4] + o[2] * i[5] + o[4],
        o[1] * i[4] + o[3] * i[5] + o[5],
    ]
}

fn map_seg(t: &Aff, s: Seg) -> Seg {
    if *t == ID {
        return s;
    }
    match s {
        Seg::Line(a, b) => Seg::Line(apply(t, a), apply(t, b)),
        Seg::Quad(a, c, b) => Seg::Quad(apply(t, a), apply(t, c), apply(t, b)),
        Seg::Cubic(a, c, d, b) => Seg::Cubic(apply(t, a), apply(t, c), apply(t, d), apply(t, b)),
    }
}

/// a contour's points with their on-curve flag, in the simple glyph's own space
type RefContour = Vec<(Pt, bool)>;

/// A glyf glyph's contours, each in the coordinate space of the simple glyph it comes from, with the map that
/// places it in the glyph (the OpenType glyf table: a component's points go through its 2×2 matrix, then its
/// offset, the offset itself through the matrix only with SCALED_COMPONENT_OFFSET; with point anchors the
/// offset puts the component's point on the point placed before it). The TrueType rules (implied midpoints)
/// apply in the simple glyph's own space, so the segments are built there and mapped after.
fn ref_contours(
    f: &FontRef<'_>,
    gid: GlyphId,
    place: &Aff,
    depth: u8,
) -> Result<Vec<(RefContour, Aff)>, RefSkip> {
    let bad = |e: &dyn std::fmt::Debug| RefSkip::Unreadable(format!("{e:?}"));
    if depth > 16 {
        return Err(RefSkip::Unreadable("composite depth".into()));
    }
    let glyf = f.glyf().map_err(|e| bad(&e))?;
    let loca = f.loca(None).map_err(|e| bad(&e))?;
    let Some(g) = loca.get_glyf(gid, &glyf).map_err(|e| bad(&e))? else {
        return Ok(Vec::new());
    };
    match g {
        Glyph::Simple(s) => {
            let pts: Vec<_> = s.points().collect();
            if pts.iter().any(|p| p.cubic) {
                return Err(RefSkip::Cubic);
            }
            let mut out = Vec::new();
            let mut from = 0usize;
            for end in s.end_pts_of_contours() {
                let end = usize::from(end.get());
                let c = pts
                    .get(from..=end)
                    .ok_or_else(|| RefSkip::Unreadable("contour end past the points".into()))?;
                out.push((
                    c.iter()
                        .map(|p| ((f32::from(p.x), f32::from(p.y)), p.on_curve))
                        .collect(),
                    *place,
                ));
                from = end + 1;
            }
            Ok(out)
        }
        Glyph::Composite(c) => {
            let mut out: Vec<(RefContour, Aff)> = Vec::new();
            for comp in c.components() {
                let t = comp.transform;
                let m: Aff = [
                    t.xx.to_f32(),
                    t.yx.to_f32(),
                    t.xy.to_f32(),
                    t.yy.to_f32(),
                    0.0,
                    0.0,
                ];
                let offset = match comp.anchor {
                    Anchor::Offset { x, y } => {
                        let o = (f32::from(x), f32::from(y));
                        if comp
                            .flags
                            .contains(CompositeGlyphFlags::SCALED_COMPONENT_OFFSET)
                            && !comp
                                .flags
                                .contains(CompositeGlyphFlags::UNSCALED_COMPONENT_OFFSET)
                        {
                            apply(&m, o)
                        } else {
                            o
                        }
                    }
                    Anchor::Point { base, component } => {
                        if *place != ID {
                            return Err(RefSkip::Unreadable(
                                "point anchor inside a placed component".into(),
                            ));
                        }
                        let placed: Vec<Pt> = out
                            .iter()
                            .flat_map(|(k, a)| k.iter().map(move |p| apply(a, p.0)))
                            .collect();
                        let own: Vec<Pt> = ref_contours(f, comp.glyph, &m, depth + 1)?
                            .iter()
                            .flat_map(|(k, a)| k.iter().map(move |p| apply(a, p.0)))
                            .collect();
                        let (Some(&p), Some(&q)) = (
                            placed.get(usize::from(base)),
                            own.get(usize::from(component)),
                        ) else {
                            return Err(RefSkip::Unreadable("anchor point out of range".into()));
                        };
                        (p.0 - q.0, p.1 - q.1)
                    }
                };
                let local = [m[0], m[1], m[2], m[3], offset.0, offset.1];
                out.extend(ref_contours(
                    f,
                    comp.glyph,
                    &compose(place, &local),
                    depth + 1,
                )?);
            }
            Ok(out)
        }
    }
}

/// the reference outline: glyf by the rules above, CFF / CFF2 through skrifa
fn ref_outline(f: &FontRef<'_>, gid: u16) -> Result<Vec<Vec<Seg>>, RefSkip> {
    let g = GlyphId::new(u32::from(gid));
    if f.table_data(Tag::new(b"glyf")).is_some() {
        return Ok(ref_contours(f, g, &ID, 0)?
            .iter()
            .map(|(c, a)| segments(c).into_iter().map(|s| map_seg(a, s)).collect())
            .collect());
    }
    let mut pen = Pen::default();
    let glyph = f
        .outline_glyphs()
        .get(g)
        .ok_or_else(|| RefSkip::Unreadable("no outline".into()))?;
    glyph
        .draw(
            DrawSettings::unhinted(Size::unscaled(), LocationRef::default()),
            &mut pen,
        )
        .map_err(|e| RefSkip::Unreadable(format!("{e:?}")))?;
    Ok(pen.done())
}

/// hmtx per the OpenType spec: the glyphs past numberOfHMetrics take the last advance (uint16)
fn ref_advance(f: &FontRef<'_>, gid: u16) -> Option<u16> {
    let h = f.hmtx().ok()?;
    let m = h.h_metrics();
    m.get(usize::from(gid)).or(m.last()).map(|x| x.advance())
}

/// The reference cmap lookup, with alice-sfnt's documented policy (the Unicode subtables, platform 0 or
/// 3/1 or 3/10 with format 12 / 13, in record order, the first that maps the code point to a non-zero
/// glyph); each subtable is read by read-fonts.
fn ref_glyph_index(f: &FontRef<'_>, cp: u32) -> Option<u32> {
    let cmap = f.cmap().ok()?;
    for rec in cmap.encoding_records() {
        let (p, e) = (rec.platform_id() as u16, rec.encoding_id());
        let Ok(sub) = rec.subtable(cmap.offset_data()) else {
            continue;
        };
        let format = sub.format();
        let unicode = p == 0 || p == 3 && (e == 1 || e == 10 && (format == 12 || format == 13));
        if !unicode || format == 14 {
            continue;
        }
        if let Some(g) = sub
            .map_codepoint(cp)
            .map(|g| g.to_u32())
            .filter(|&g| g != 0)
        {
            return Some(g);
        }
    }
    None
}

fn font_files() -> Vec<PathBuf> {
    let here = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fonts");
    let mut dirs = vec![here];
    if system_fonts() {
        for d in [
            "/System/Library/Fonts",
            "/Library/Fonts",
            "/usr/share/fonts",
            "C:\\Windows\\Fonts",
        ] {
            dirs.push(PathBuf::from(d));
        }
        if let Ok(extra) = std::env::var("ALICE_SFNT_FONT_DIRS") {
            dirs.extend(
                extra
                    .split(':')
                    .filter(|s| !s.is_empty())
                    .map(PathBuf::from),
            );
        }
    }
    let mut out = Vec::new();
    let mut stack: Vec<PathBuf> = dirs.into_iter().filter(|d| d.is_dir()).collect();
    while let Some(d) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else {
            continue;
        };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else if p
                .extension()
                .and_then(|x| x.to_str())
                .is_some_and(|x| matches!(x.to_ascii_lowercase().as_str(), "ttf" | "otf" | "ttc"))
            {
                out.push(p);
            }
        }
    }
    out.sort();
    out
}

#[derive(Default)]
struct Tally {
    n: Counts,
    differences: Vec<String>,
    skipped: Vec<String>,
}

fn compare_face(name: &str, data: &[u8], index: u32, t: &mut Tally) {
    let Ok(theirs) = FontRef::from_index(data, index) else {
        t.n.ref_cannot_open += 1;
        t.skipped
            .push(format!("{name}#{index}: the reference cannot open it"));
        return;
    };
    let (Ok(head), Ok(maxp)) = (theirs.head(), theirs.maxp()) else {
        // head and maxp are required tables (OpenType spec, "Required tables"); a bitmap-only font with bhed
        // in place of head is not an sfnt outline font, and alice-sfnt must refuse it
        t.n.no_head_or_maxp += 1;
        if Font::parse(data, index).is_ok() {
            t.differences.push(format!(
                "{name}#{index}: no head / maxp, alice-sfnt opened it"
            ));
        }
        return;
    };
    let ours = match Font::parse(data, index) {
        Ok(f) => f,
        Err(e) => {
            t.differences.push(format!(
                "{name}#{index}: the reference opens it, alice-sfnt: {e}"
            ));
            return;
        }
    };
    t.n.faces += 1;
    if ours.units_per_em() != head.units_per_em() || ours.num_glyphs() != maxp.num_glyphs() {
        t.differences
            .push(format!("{name}#{index}: units_per_em / glyph count differ"));
        return;
    }
    let mut diffs = 0;
    let mut note = |t: &mut Tally, s: String| {
        diffs += 1;
        if diffs <= 8 {
            t.differences.push(s);
        }
    };
    for gid in 0..ours.num_glyphs() {
        t.n.glyphs += 1;
        let mut pen = Pen::default();
        let mine = ours.outline(gid, &mut pen);
        match (mine, ref_outline(&theirs, gid)) {
            (Err(e), _) if e.kind == ErrorKind::Unsupported => t.n.unsupported += 1,
            (_, Err(RefSkip::Cubic)) => t.n.ref_glyf_cubic += 1,
            (Err(e), Ok(r)) => {
                if canonical(r).0.is_empty() {
                    t.n.ours_err_ref_empty += 1;
                } else {
                    note(
                        t,
                        format!(
                            "{name}#{index} glyph {gid}: alice-sfnt {e}, the reference drew it"
                        ),
                    );
                }
            }
            (Ok(_), Err(RefSkip::Unreadable(why))) => {
                note(
                    t,
                    format!("{name}#{index} glyph {gid}: alice-sfnt drew it, the reference: {why}"),
                );
            }
            (Err(_), Err(_)) => t.n.both_refuse += 1,
            (Ok(_), Ok(r)) => {
                let (a, la, da) = canonical(pen.done());
                let (b, lb, db) = canonical(r);
                t.n.zero_lines_ours += la;
                t.n.zero_lines_ref += lb;
                t.n.degenerate_ours += da;
                t.n.degenerate_ref += db;
                if !same_shape(&a, &b) {
                    note(t, format!("{name}#{index} glyph {gid}: outlines differ\n  ours {a:?}\n  ref  {b:?}"));
                }
            }
        }
        let adv = ref_advance(&theirs, gid);
        if adv.is_some() && ours.advance(gid).ok() != adv {
            note(
                t,
                format!(
                    "{name}#{index} glyph {gid}: advance {:?} vs {adv:?}",
                    ours.advance(gid)
                ),
            );
        }
    }
    for cp in (0u32..0x1_0000)
        .chain(0x1_0000..0x1_0400)
        .chain(0x2_0000..0x2_0400)
    {
        if char::from_u32(cp).is_none() {
            continue;
        }
        t.n.lookups += 1;
        let a = ours.glyph_index(cp).ok().flatten().map(u32::from);
        let b = ref_glyph_index(&theirs, cp);
        if a != b {
            note(t, format!("{name}#{index} U+{cp:04X}: {a:?} vs {b:?}"));
        }
    }
    if diffs > 8 {
        t.differences
            .push(format!("{name}#{index}: {} more differences", diffs - 8));
    }
}

#[test]
fn outlines_metrics_and_cmap_agree_with_the_reference() {
    let files = font_files();
    let mut t = Tally::default();
    for p in &files {
        let Ok(data) = std::fs::read(p) else { continue };
        let name = p.display().to_string();
        let n = fonts_in(&data).unwrap_or(1).min(64);
        for i in 0..n {
            compare_face(&name, &data, i, &mut t);
        }
    }
    eprintln!("differential: {} files, {:?}", files.len(), t.n);
    eprintln!("ttf-parser baseline (before 2026-12-09): {TTF_PARSER_BASELINE}");
    for s in t.skipped.iter().take(10) {
        eprintln!("skipped: {s}");
    }
    assert!(
        t.n.glyphs > 0 && t.n.faces >= 4,
        "compared {} faces / {} glyphs: nothing to compare",
        t.n.faces,
        t.n.glyphs
    );
    assert!(
        t.differences.is_empty(),
        "{} difference(s):\n{}",
        t.differences.len(),
        t.differences.join("\n")
    );
    if !system_fonts() {
        assert_eq!(
            t.n, COMMITTED,
            "the committed fonts' counts changed: a reader changed"
        );
    }
}

// the reference's points → segments conversion, on hand-built contours (each expected list is written
// from the TrueType rule, not from running the code)
const ON: bool = true;
const OFF: bool = false;

#[test]
fn segments_of_on_curve_points_are_lines_closing_back_to_the_first() {
    let c = [((0.0, 0.0), ON), ((10.0, 0.0), ON), ((10.0, 10.0), ON)];
    assert_eq!(
        segments(&c),
        vec![
            Seg::Line((0.0, 0.0), (10.0, 0.0)),
            Seg::Line((10.0, 0.0), (10.0, 10.0)),
            Seg::Line((10.0, 10.0), (0.0, 0.0)),
        ]
    );
}

#[test]
fn an_off_curve_point_between_two_on_curve_points_is_one_quadratic() {
    let c = [((0.0, 0.0), ON), ((5.0, 10.0), OFF), ((10.0, 0.0), ON)];
    assert_eq!(
        segments(&c),
        vec![
            Seg::Quad((0.0, 0.0), (5.0, 10.0), (10.0, 0.0)),
            Seg::Line((10.0, 0.0), (0.0, 0.0))
        ]
    );
}

#[test]
fn two_off_curve_points_in_a_row_imply_the_on_curve_midpoint() {
    let c = [
        ((0.0, 0.0), ON),
        ((0.0, 10.0), OFF),
        ((10.0, 10.0), OFF),
        ((10.0, 0.0), ON),
    ];
    let s = segments(&c);
    assert!(same_cycle(
        &s,
        &[
            Seg::Quad((0.0, 0.0), (0.0, 10.0), (5.0, 10.0)),
            Seg::Quad((5.0, 10.0), (10.0, 10.0), (10.0, 0.0)),
            Seg::Line((10.0, 0.0), (0.0, 0.0)),
        ]
    ));
}

#[test]
fn a_contour_starting_off_curve_starts_at_the_first_on_curve_point() {
    let c = [((5.0, 10.0), OFF), ((10.0, 0.0), ON), ((0.0, 0.0), ON)];
    assert_eq!(
        segments(&c),
        vec![
            Seg::Line((10.0, 0.0), (0.0, 0.0)),
            Seg::Quad((0.0, 0.0), (5.0, 10.0), (10.0, 0.0))
        ]
    );
}

#[test]
fn a_contour_of_off_curve_points_only_starts_at_the_first_implied_midpoint() {
    let c = [
        ((0.0, 0.0), OFF),
        ((10.0, 0.0), OFF),
        ((10.0, 10.0), OFF),
        ((0.0, 10.0), OFF),
    ];
    assert_eq!(
        segments(&c),
        vec![
            Seg::Quad((5.0, 0.0), (10.0, 0.0), (10.0, 5.0)),
            Seg::Quad((10.0, 5.0), (10.0, 10.0), (5.0, 10.0)),
            Seg::Quad((5.0, 10.0), (0.0, 10.0), (0.0, 5.0)),
            Seg::Quad((0.0, 5.0), (0.0, 0.0), (5.0, 0.0)),
        ]
    );
}

#[test]
fn a_contour_of_one_point_draws_nothing_and_coinciding_points_are_degenerate() {
    assert!(segments(&[((3.0, 4.0), ON)]).is_empty());
    let same = segments(&[((3.0, 4.0), ON), ((3.0, 4.0), ON)]);
    let (kept, lines, degenerate) = canonical(vec![same]);
    assert!(kept.is_empty());
    // the two points give two zero-length lines (there and back), and the contour is one degenerate contour
    assert_eq!((lines, degenerate), (2, 1));
}

#[test]
fn a_closed_contour_is_the_same_shape_from_any_start_and_not_mirrored() {
    let a = segments(&[((0.0, 0.0), ON), ((10.0, 0.0), ON), ((10.0, 10.0), ON)]);
    let mut b = a.clone();
    b.rotate_left(1);
    assert!(same_cycle(&a, &b));
    let reversed = segments(&[((10.0, 10.0), ON), ((10.0, 0.0), ON), ((0.0, 0.0), ON)]);
    assert!(!same_cycle(&a, &reversed));
}
