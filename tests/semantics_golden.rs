//! Recorded-bit goldens of what the crate computes for fixed inputs (ALICE-Law G4, the pins of
//! [`FONT_SEMANTICS_ID`], G6).
//!
//! Each scenario runs one glyph computation with fixed inputs and records the SHA-256 of every byte it
//! produced, in a stable little-endian layout. The analytic oracles of `tests/outline_raster.rs` and
//! `tests/analytic_oracle.rs` are the independent checks of the values themselves; these goldens pin that the
//! bytes do not move. Every CI leg (debug and release, x86_64 and aarch64, macOS, Windows) must reproduce them
//! bit for bit.

use alice_font::font_dsl::dsl_lookup;
use alice_font::game::{style_glyph, Color4, EffectStack, GameTextStyle, TextEffect};
use alice_font::glyph::{GlyphGenerator, GlyphSdf, GlyphSkeleton};
use alice_font::glyph_dispatcher;
use alice_font::law_stamp::StampedForm;
use alice_font::medial_axis::extract_medial_axis;
use alice_font::outline::heavy;
use alice_font::outline::{pack_outline_for_shader, pack_outline_string, rasterize, OutlineGlyph};
use alice_font::shader::pack_glyph_for_shader;
use alice_font::skeleton_shader::{pack_skeleton_string, skeleton_lookup, SkeletonGlyph};
use alice_font::{MetaFontParams, PenModel};

use sha2::{Digest, Sha256};

fn sha256(bytes: &[u8]) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(bytes);
    h.finalize().into()
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes.iter().fold(String::new(), |mut out, b| {
        let _ = write!(out, "{b:02x}");
        out
    })
}

/// The SHA-256 of `bytes` when it is not `expected`
fn golden_mismatch(bytes: &[u8], expected: &str) -> Option<String> {
    let got = hex(&sha256(bytes));
    (got != expected).then_some(got)
}

/// A scenario that produced nothing compared nothing
fn produced(name: &str, bytes: &[u8]) {
    assert!(!bytes.is_empty(), "{name}: the scenario produced no bytes");
}

fn assert_golden(name: &str, bytes: &[u8], expected: &str) {
    produced(name, bytes);
    if let Some(got) = golden_mismatch(bytes, expected) {
        panic!("{name} golden moved: {got}, recorded {expected}");
    }
}

#[test]
fn checker_rejects_a_wrong_digest() {
    let recorded = hex(&sha256(b"recorded bits"));
    assert_eq!(golden_mismatch(b"recorded bits", &recorded), None);
    assert!(golden_mismatch(b"moved bits", &recorded).is_some());
}

#[test]
#[should_panic(expected = "produced no bytes")]
fn checker_rejects_a_scenario_that_produced_nothing() {
    produced("empty", b"");
}

// ─── serialisation helpers ────────────────────────────────────────────────

fn push_f32(out: &mut Vec<u8>, v: f32) {
    out.extend_from_slice(&v.to_le_bytes());
}

fn sdf_bytes(sdf: &GlyphSdf) -> Vec<u8> {
    let mut out = Vec::with_capacity(sdf.data.len() * 4 + 4);
    for &v in &sdf.data {
        push_f32(&mut out, v);
    }
    push_f32(&mut out, sdf.advance);
    out
}

/// A star with slanted edges and a box it overlaps; rounding at every step shows in the bits.
fn star_over_box() -> OutlineGlyph {
    const STAR: [[f32; 2]; 10] = [
        [0.5, 0.78],
        [0.58, 0.47],
        [0.9, 0.46],
        [0.63, 0.29],
        [0.74, -0.03],
        [0.5, 0.17],
        [0.26, -0.03],
        [0.37, 0.29],
        [0.1, 0.46],
        [0.42, 0.47],
    ];
    const BOX: [f32; 4] = [0.25, 0.0625, 0.75, 0.6875];
    let rect = vec![
        [BOX[0], BOX[1]],
        [BOX[2], BOX[1]],
        [BOX[2], BOX[3]],
        [BOX[0], BOX[3]],
    ];
    OutlineGlyph {
        codepoint: 'x',
        contours: vec![STAR.to_vec(), rect],
        advance: 0.75,
    }
}

// ─── scenarios ────────────────────────────────────────────────────────────

/// Pin 1 — the outline rasteriser's signed distance field for a star over a box.
#[test]
fn raster_sdf_of_a_star_over_a_box() {
    let sdf = rasterize(&star_over_box()).expect("rasterises");
    assert_golden(
        "raster sdf of a star over a box",
        &sdf_bytes(&sdf),
        "ca784b9d637a6a132271d51ccb5ca4f30e0643ee5ca613222aeb49a9813f6dc7",
    );
}

/// Pin 2 — the parametric glyph generator's field for a fixed character and parameters.
#[test]
fn parametric_glyph_sdf() {
    let gen = GlyphGenerator::new(&MetaFontParams::sans_regular());
    let sdf = gen.generate(b'A').unwrap();
    assert_golden(
        "parametric glyph sdf",
        &sdf_bytes(&sdf),
        "58b52eb6783ade233599dbfa6553430b05614d34230c11d61fc096f2530b5a01",
    );
}

/// Pin 10 — every kana this crate draws: the skeleton, the field and its box. The two blocks are walked, so a kana
/// that is added or lost moves the digest as a changed one does.
#[test]
fn kana_skeletons_and_fields() {
    let params = MetaFontParams::sans_regular();
    let mut out = Vec::new();
    let mut drawn = 0;
    for ch in '\u{3040}'..='\u{30ff}' {
        let Some(skeleton) = glyph_dispatcher::skeleton(ch, &params) else {
            continue;
        };
        drawn += 1;
        out.extend_from_slice(&u32::from(ch).to_le_bytes());
        for s in &skeleton.strokes[..skeleton.stroke_count] {
            for p in [s.p0, s.p1, s.p2, s.p3] {
                push_f32(&mut out, p.x);
                push_f32(&mut out, p.y);
            }
        }
        let sdf = glyph_dispatcher::generate(ch, &params).expect("a kana with a skeleton is drawn");
        out.extend_from_slice(&sdf_bytes(&sdf));
        for p in [sdf.bbox_min, sdf.bbox_max] {
            push_f32(&mut out, p.x);
            push_f32(&mut out, p.y);
        }
    }
    assert_eq!(drawn, 165);
    assert_golden(
        "kana skeletons and fields",
        &out,
        "c9be2d04c7e1647700ab97db80b1bfb7b28e4c16c8304a01ea150410cae7e65e",
    );
}

/// The named parameter sets, in the order pin 11 walks them
fn presets() -> [MetaFontParams; 7] {
    [
        MetaFontParams::sans_regular(),
        MetaFontParams::sans_hairline(),
        MetaFontParams::sans_bold(),
        MetaFontParams::serif_regular(),
        MetaFontParams::serif_italic(),
        MetaFontParams::mono_regular(),
        MetaFontParams::display_heavy(),
    ]
}

/// One glyph of pin 11: the preset, the char, the skeleton and the field with its box
fn push_ascii_glyph(
    out: &mut Vec<u8>,
    preset: u32,
    ch: char,
    params: &MetaFontParams,
    skeleton: &GlyphSkeleton,
) {
    out.extend_from_slice(&preset.to_le_bytes());
    out.extend_from_slice(&u32::from(ch).to_le_bytes());
    let strokes = &skeleton.strokes[..skeleton.stroke_count];
    out.extend_from_slice(&u32::try_from(strokes.len()).expect("fits").to_le_bytes());
    for s in strokes {
        for p in [s.p0, s.p1, s.p2, s.p3] {
            push_f32(out, p.x);
            push_f32(out, p.y);
        }
    }
    push_f32(out, skeleton.advance);
    let sdf = GlyphGenerator::new(params).generate_from_skeleton(skeleton);
    out.extend_from_slice(&sdf_bytes(&sdf));
    for p in [sdf.bbox_min, sdf.bbox_max] {
        push_f32(out, p.x);
        push_f32(out, p.y);
    }
}

/// Pin 11 — every printable ASCII char under every named parameter set: the skeleton, the field and its box
/// (pin 2 holds the field of one letter under one set, so a change of any other letter did not move it)
#[test]
fn ascii_skeletons_and_fields() {
    let mut out = Vec::new();
    let mut drawn = 0;
    for (i, params) in (0u32..).zip(presets()) {
        for ch in ' '..='~' {
            let skeleton = glyph_dispatcher::skeleton(ch, &params).expect("printable ASCII");
            push_ascii_glyph(&mut out, i, ch, &params, &skeleton);
            drawn += 1;
        }
    }
    println!("ascii glyphs hashed: {drawn}, bytes {}", out.len());
    assert_eq!(drawn, 7 * 95);
    assert_golden(
        "ascii skeletons and fields",
        &out,
        "0000000000000000000000000000000000000000000000000000000000000001",
    );
}

/// Pin 11 sees one point of one letter: the last end point of `E` moved by one step of its f32
#[test]
fn ascii_bytes_see_one_moved_point() {
    let params = MetaFontParams::sans_regular();
    let skeleton = glyph_dispatcher::skeleton('E', &params).expect("E");
    let mut moved = skeleton;
    let last = &mut moved.strokes[skeleton.stroke_count - 1].p3.x;
    *last = f32::from_bits(last.to_bits() + 1);
    let (mut a, mut b) = (Vec::new(), Vec::new());
    push_ascii_glyph(&mut a, 0, 'E', &params, &skeleton);
    push_ascii_glyph(&mut b, 0, 'E', &params, &moved);
    assert_eq!(a.len(), b.len());
    assert!(golden_mismatch(&b, &hex(&sha256(&a))).is_some());
}

/// Pin 12 — the points of the heavy face: each char, its contours and its advance
#[test]
fn heavy_face_outlines() {
    let (mut out, mut points) = (Vec::new(), 0);
    for ch in heavy::CHARS {
        let g = heavy::outline(ch).expect("a char of the face");
        out.extend_from_slice(&u32::from(ch).to_le_bytes());
        let contours = u32::try_from(g.contours.len()).expect("fits");
        out.extend_from_slice(&contours.to_le_bytes());
        for c in &g.contours {
            out.extend_from_slice(&u32::try_from(c.len()).expect("fits").to_le_bytes());
            for v in c.iter().flatten() {
                push_f32(&mut out, *v);
            }
            points += c.len();
        }
        push_f32(&mut out, g.advance);
    }
    println!("heavy points hashed: {points}, bytes {}", out.len());
    assert_eq!(points, 417);
    assert_golden(
        "heavy face outlines",
        &out,
        "0000000000000000000000000000000000000000000000000000000000000002",
    );
}

/// Appends the body of every string made from the chars `glyph` has, found by asking for every Unicode scalar value:
/// each char alone, then the chars in code point order cut into whole fours and whole fives (a block holds four). Each
/// is preceded by the source, its chars and the body's length. Returns (chars, strings)
fn push_skeleton_strings(
    out: &mut Vec<u8>,
    source: u32,
    glyph: impl Fn(char) -> Option<SkeletonGlyph>,
) -> (usize, usize) {
    let chars: Vec<char> = ('\0'..=char::MAX).filter(|&c| glyph(c).is_some()).collect();
    let mut strings = 0;
    for size in [1, 4, 5] {
        for part in chars.chunks_exact(size) {
            let text: String = part.iter().collect();
            let body = pack_skeleton_string(&text, &glyph)
                .expect("every char has a glyph")
                .stamp_body();
            out.extend_from_slice(&source.to_le_bytes());
            out.extend_from_slice(&u32::try_from(size).expect("fits").to_le_bytes());
            for ch in part {
                out.extend_from_slice(&u32::from(*ch).to_le_bytes());
            }
            out.extend_from_slice(&u32::try_from(body.len()).expect("fits").to_le_bytes());
            out.extend_from_slice(&body);
            strings += 1;
        }
    }
    (chars.len(), strings)
}

/// The strings of both sources: the dispatcher's skeletons under each named parameter set, then the table of
/// `font_dsl`. The counts are read off the tables: 95 ASCII + U+3000 + 165 kana + 333 kanji whose parts all have
/// strokes = 594 chars a set, 70 chars in the table
fn skeleton_strings() -> Vec<u8> {
    let mut out = Vec::new();
    let mut strings = 0;
    for (source, params) in (0u32..).zip(presets()) {
        let made = push_skeleton_strings(&mut out, source, skeleton_lookup(&params));
        assert_eq!(made, (594, 594 + 148 + 118), "parameter set {source}");
        strings += made.1;
    }
    let made = push_skeleton_strings(&mut out, 7, dsl_lookup);
    assert_eq!(made, (70, 70 + 17 + 14), "the table");
    strings += made.1;
    println!("skeleton strings: {strings}, bytes {}", out.len());
    assert_eq!(strings, 6121);
    out
}

/// Pin 13 — the stamped body of the skeleton strings of every char that has a skeleton. `alice_font::law_stamp` reads
/// a skeleton string stamped under an earlier identifier only when that identifier's build gives these bits
#[test]
fn skeleton_string_bodies() {
    assert_golden(
        "skeleton strings",
        &skeleton_strings(),
        "0000000000000000000000000000000000000000000000000000000000000004",
    );
}

/// Pin 3 — the pen half-width over a sweep of stroke angles (the broad-nib model on det-math trig).
#[test]
fn pen_half_width_over_stroke_angles() {
    let pen = PenModel::from_params(&MetaFontParams::sans_regular());
    let mut out = Vec::new();
    for i in 0..=64u32 {
        let angle = (i as f32) / 64.0 * core::f32::consts::TAU;
        push_f32(&mut out, pen.half_width_at_angle(angle));
    }
    assert_golden(
        "pen half width over stroke angles",
        &out,
        "2d080df3a5952ee5c7d6aefc4cff34dc0fb42f5249a5a0b21315ae5ccae11360",
    );
}

/// Pin 4 — the medial axis of a star over a box: each chain's point count then its points.
#[test]
fn medial_axis_of_a_star_over_a_box() {
    let g = star_over_box();
    let chains = extract_medial_axis(&g.contours);
    let mut out = Vec::new();
    out.extend_from_slice(&u32::try_from(chains.len()).unwrap().to_le_bytes());
    for chain in &chains {
        out.extend_from_slice(&u32::try_from(chain.points.len()).unwrap().to_le_bytes());
        for p in &chain.points {
            push_f32(&mut out, p[0]);
            push_f32(&mut out, p[1]);
        }
    }
    assert_golden(
        "medial axis of a star over a box",
        &out,
        "329c51132db22ce2869eb4088b4e616ffee2730db001d2bf47d930c29184d743",
    );
}

/// Pin 5 — the analytical shader payload in its std140 layout for a fixed kanji.
#[test]
fn analytical_shader_payload_std140() {
    let payload = pack_glyph_for_shader('森', &MetaFontParams::sans_regular())
        .expect("the glyph packs for the shader");
    assert_golden(
        "analytical shader payload std140",
        &payload.to_std140_bytes(),
        "1ab0f729b9234d9ababb18e8f51426febf208d155b45a2189f074602fec47f5a",
    );
}

/// Pin 6 — the outline shader payload in its std140 layout for a star over a box.
#[test]
fn outline_shader_payload_std140() {
    let payload =
        pack_outline_for_shader(&star_over_box()).expect("the outline packs for the shader");
    assert_golden(
        "outline shader payload std140",
        &payload.to_std140_bytes(),
        "89aceadec0312cda35ba3cd4ba8887b1adeed1e501e10b57db49b9127be7c6bc",
    );
}

/// Pin 7 — the multi-skeleton string payload in its std140 UBO chunks for a fixed string.
#[test]
fn skeleton_string_payload_std140() {
    let payload = pack_skeleton_string("三", dsl_lookup).expect("the string packs");
    let mut out = Vec::new();
    for chunk in payload.to_std140_ubo_chunks() {
        out.extend_from_slice(&chunk);
    }
    assert_golden(
        "skeleton string payload std140",
        &out,
        "12bc9dac20827a3c9a86d1548d401f977ca844af2da73b3c73550d9a27770134",
    );
}

/// A pentagon over nothing else: one contour of 5 points, so it differs from [`star_over_box`] (2 contours,
/// 14 points) in both counts and an exchange of the two glyphs' data moves every later offset.
fn pentagon() -> OutlineGlyph {
    OutlineGlyph {
        codepoint: 'y',
        contours: vec![vec![
            [0.5, 0.8],
            [0.85, 0.55],
            [0.72, 0.05],
            [0.28, 0.05],
            [0.15, 0.55],
        ]],
        advance: 0.625,
    }
}

/// The text of pin 10: `xy` 241 times, 241 × (14 + 5) = 4,579 points, so the point texture wraps to a second row
const MULTI_OUTLINE_PAIRS: usize = 241;

/// Every byte the multi-outline shaders read for pin 10's text, with `x` and `y` drawn by `lookup`: a header
/// (the text's advance as f32, then the glyph count and the rows of the point, contour and glyph textures as
/// u32), then the three textures row after row (points and glyphs f32, contours i32), all little-endian.
fn multi_outline_bytes(lookup: impl Fn(char) -> Option<OutlineGlyph>) -> Vec<u8> {
    let payload =
        pack_outline_string(&"xy".repeat(MULTI_OUTLINE_PAIRS), lookup).expect("the text packs");
    let tex = payload.to_textures();
    // the textures go out into their parts and back unchanged (the check accepts what the pack writes)
    let back = alice_font::outline::OutlineTextures::from_parts(tex.clone().into_parts())
        .expect("the pack's textures pass the check");
    assert_eq!(back, tex, "the textures round-trip through their parts");
    assert_eq!(
        tex.points_rows(),
        2,
        "the point texture wraps to a second row"
    );
    let mut out = Vec::new();
    push_f32(&mut out, tex.total_advance());
    for n in [
        tex.glyph_count(),
        tex.points_rows(),
        tex.contours_rows(),
        tex.glyphs_rows(),
    ] {
        out.extend_from_slice(&u32::try_from(n).expect("fits").to_le_bytes());
    }
    for &v in tex.points() {
        push_f32(&mut out, v);
    }
    for &v in tex.contours() {
        out.extend_from_slice(&v.to_le_bytes());
    }
    for &v in tex.glyphs() {
        push_f32(&mut out, v);
    }
    out
}

fn star_or_pentagon(c: char) -> Option<OutlineGlyph> {
    match c {
        'x' => Some(star_over_box()),
        'y' => Some(pentagon()),
        _ => None,
    }
}

/// Pin 10 — the outline textures of a text of two different outlines (`xy` repeated, the point texture
/// wrapping to a second row), every byte the multi-outline shaders read ([`multi_outline_bytes`]).
#[test]
fn multi_outline_textures() {
    assert_golden(
        "multi outline textures",
        &multi_outline_bytes(star_or_pentagon),
        "62d7e8c67ea86eadced2e3a9a7d405dd71880f873f53077be2034637393bf832",
    );
}

/// Pin 10 sees which glyph carries which outline: the same text with the two outlines exchanged (a lookup or
/// packing that swaps glyph data) moves the digest, as does a text whose glyphs all carry one outline.
#[test]
fn multi_outline_textures_see_a_glyph_data_swap() {
    let swapped = multi_outline_bytes(|c| match c {
        'x' => Some(pentagon()),
        'y' => Some(star_over_box()),
        _ => None,
    });
    let pinned = hex(&sha256(&multi_outline_bytes(star_or_pentagon)));
    assert!(golden_mismatch(&swapped, &pinned).is_some());
    let same = multi_outline_bytes(|c| match c {
        'x' | 'y' => Some(star_over_box()),
        _ => None,
    });
    assert!(golden_mismatch(&same, &pinned).is_some());
}

/// Pin 9 — the styled raster (outline, shadow, glow and gradient) of the pin-1 field: every pixel's RGBA.
///
/// The style is an input; the mapping from the field and the style to the pixels (the smoothstep, the gradient
/// and the Porter-Duff compositing) is this crate's computation, so moving it moves these bits.
#[test]
fn styled_glyph_pixels() {
    let sdf = rasterize(&star_over_box()).expect("rasterises");
    let mut effects = EffectStack::new();
    effects.push(TextEffect::Outline {
        color: Color4::BLACK,
        width: 0.05,
    });
    effects.push(TextEffect::Shadow {
        color: Color4::new(0.0, 0.0, 0.0, 0.6),
        offset_x: 0.03,
        offset_y: -0.03,
        softness: 0.04,
    });
    effects.push(TextEffect::Glow {
        color: Color4::new(0.0, 1.0, 0.5, 0.8),
        radius: 0.15,
        falloff: 2.0,
    });
    effects.push(TextEffect::Gradient {
        color_top: Color4::new(1.0, 0.9, 0.2, 1.0),
        color_bottom: Color4::new(0.8, 0.1, 0.1, 1.0),
        radial_mix: 0.3,
    });
    let style = GameTextStyle {
        base_color: Color4::WHITE,
        threshold: 0.0,
        aa_width: 0.03,
        effects,
    };
    let styled = style_glyph(&sdf, &style);
    let mut out = Vec::with_capacity(styled.pixels.len() * 16);
    for p in &styled.pixels {
        push_f32(&mut out, p.r);
        push_f32(&mut out, p.g);
        push_f32(&mut out, p.b);
        push_f32(&mut out, p.a);
    }
    assert_golden(
        "styled glyph pixels",
        &out,
        "3eed7265a5fb213b46caa7c3f0fb4e0b5f4ea9beeff5f931ffa1d7e420329aec",
    );
}
