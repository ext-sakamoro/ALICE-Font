//! Stamped forms written by the build before the function identifiers still read.
//!
//! `tests/data/previous-id/` holds what alice-font at 4b50232 wrote (the build whose identifier folded
//! alice-det-math's whole identifier, `210bcb70…`). The files are that build's output, not made here: each
//! carries the identifier computed under the old value, and its body is byte for byte what this build computes.
//! The skeleton string is refused under the identifiers before 0.12.0 (it can hold kana, and 0.12.0 redrew the kana)
//! and reads under the one of 0.12.0.
//! `tests/data/previous-id-3c75/` holds the same four forms written by d591d0e (identifier `3c75cddd…`, before the
//! outline textures were folded): only the identifier differs from what this build writes.
//! `tests/data/previous-id-68aa/` holds five forms written by d6d8e5e (0.11.0, identifier `68aa8928…`, before the kana
//! were folded), the multi-outline form in the layout this build writes among them.
//! `tests/data/previous-id-feab/` holds the same five forms written by d867b81 (0.12.0, identifier `feab51ef…`, before the
//! printable ASCII chars, the heavy face and the skeleton strings were folded); its skeleton string is `あ森A`.
//! The multi-outline form of the two earliest builds is the exception: 0.9.0 moved its chunk layout (24 contours a glyph, tag v2) and 0.10.0
//! moved it again to three data textures (tag v3), so the files of v1 (4b50232) and v2 (d591d0e) still read under
//! their own tags but are refused as the form this build writes.

use alice_font::font_dsl::dsl_lookup;
use alice_font::law_stamp::{read, StampError, StampedForm, HEADER_LEN};
use alice_font::outline::{
    pack_outline_for_shader, pack_outline_string, MultiOutlineGlyphPayload, OutlineGlyph,
    OutlineGlyphPayload,
};
use alice_font::semantics::{FONT_SEMANTICS_ID, PREVIOUS_SEMANTICS_IDS};
use alice_font::shader::{
    pack_glyph_for_shader, pack_string_for_shader, AnalyticalGlyphPayload, MultiGlyphPayload,
};
use alice_font::skeleton_shader::{
    pack_skeleton_string, skeleton_lookup, MultiSkeletonGlyphPayload,
};
use alice_font::MetaFontParams;
use alice_zip::law_id::LawIdHasher;

const OLD: &str = "210bcb70027cfb9415d15c7b752e2c0ee4350965ca8651285dc713af117366fd";
/// The identifier of 0.8.0 / 0.9.0 (d591d0e), before the outline textures were folded
const BEFORE_TEXTURES: &str = "3c75cddd32266ff4e3a2ca00e15883197de3ed8c4f17f8ab0ddb1d22c40d1232";
/// The identifier of 0.10.0 / 0.11.0 (d6d8e5e), before the kana were folded
const BEFORE_KANA: &str = "68aa8928c5797f19583fa6e0eb1d51876e1ae0b5b69fe9d6ef65bd4d09c70a8e";

/// The identifier of 0.12.0 (d867b81), before the printable ASCII chars, the heavy face and the skeleton strings
/// were folded
const BEFORE_ASCII: &str = "feab51ef385de11ef0a1b74e5a418ee49b755e486623900ed2cdc429e8c636b7";

fn unhex(s: &str) -> [u8; 32] {
    let mut out = [0u8; 32];
    for (i, o) in out.iter_mut().enumerate() {
        *o = u8::from_str_radix(&s[2 * i..2 * i + 2], 16).expect("hex digit");
    }
    out
}

fn old_id() -> [u8; 32] {
    unhex(OLD)
}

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
    OutlineGlyph {
        codepoint: 'x',
        contours: vec![
            STAR.to_vec(),
            vec![
                [BOX[0], BOX[1]],
                [BOX[2], BOX[1]],
                [BOX[2], BOX[3]],
                [BOX[0], BOX[3]],
            ],
        ],
        advance: 0.75,
    }
}

fn analytical() -> AnalyticalGlyphPayload {
    pack_glyph_for_shader('森', &MetaFontParams::sans_regular()).expect("packs")
}

/// The files of one earlier build, in the order of [`bodies`]
type Files = [&'static [u8]; 4];

const FILES_210B: Files = [
    include_bytes!("data/previous-id/analytical.bin"),
    include_bytes!("data/previous-id/multi-analytical.bin"),
    include_bytes!("data/previous-id/outline.bin"),
    include_bytes!("data/previous-id/skeleton.bin"),
];

/// What d591d0e (identifier `3c75cddd…`) wrote for the same four forms
const FILES_3C75: Files = [
    include_bytes!("data/previous-id-3c75/analytical.bin"),
    include_bytes!("data/previous-id-3c75/multi-analytical.bin"),
    include_bytes!("data/previous-id-3c75/outline.bin"),
    include_bytes!("data/previous-id-3c75/skeleton.bin"),
];

/// What d6d8e5e (identifier `68aa8928…`) wrote for the same four forms
const FILES_68AA: Files = [
    include_bytes!("data/previous-id-68aa/analytical.bin"),
    include_bytes!("data/previous-id-68aa/multi-analytical.bin"),
    include_bytes!("data/previous-id-68aa/outline.bin"),
    include_bytes!("data/previous-id-68aa/skeleton.bin"),
];

/// What d867b81 (identifier `feab51ef…`) wrote for the same four forms
const FILES_FEAB: Files = [
    include_bytes!("data/previous-id-feab/analytical.bin"),
    include_bytes!("data/previous-id-feab/multi-analytical.bin"),
    include_bytes!("data/previous-id-feab/outline.bin"),
    include_bytes!("data/previous-id-feab/skeleton.bin"),
];

/// (file, the form's tag, the body this build computes) of the forms that can not hold kana
fn forms() -> Vec<(&'static [u8], &'static [u8], Vec<u8>)> {
    forms_of(&FILES_210B)
}

fn forms_of(files: &Files) -> Vec<(&'static [u8], &'static [u8], Vec<u8>)> {
    let sans = MetaFontParams::sans_regular();
    vec![
        (
            files[0],
            <AnalyticalGlyphPayload as StampedForm>::KIND,
            analytical().stamp_body(),
        ),
        (
            files[1],
            <MultiGlyphPayload as StampedForm>::KIND,
            pack_string_for_shader("森林", &sans)
                .expect("packs")
                .stamp_body(),
        ),
        (
            files[2],
            <OutlineGlyphPayload as StampedForm>::KIND,
            pack_outline_for_shader(&star_over_box())
                .expect("packs")
                .stamp_body(),
        ),
    ]
}

#[test]
fn the_old_identifier_is_a_previous_one_and_not_this_one() {
    assert!(PREVIOUS_SEMANTICS_IDS.contains(&old_id()));
    assert_ne!(FONT_SEMANTICS_ID, old_id());
}

#[test]
fn old_stamped_forms_read_and_their_bodies_are_what_this_build_computes() {
    let all = forms();
    assert_eq!(all.len(), 3);
    for (file, kind, body) in all {
        let stored = LawIdHasher::new(kind, &old_id()).bytes(&body).finish();
        assert_eq!(
            file[12..HEADER_LEN],
            stored,
            "the file carries the identifier under the old value"
        );
        let this = LawIdHasher::new(kind, &FONT_SEMANTICS_ID)
            .bytes(&body)
            .finish();
        assert_ne!(stored, this, "the file is not this build's stamp");
        assert_eq!(read(kind, file).expect("reads"), &body[..]);
    }
}

/// The forms d591d0e stamped under `3c75cddd…` still read: the four bodies are byte for byte what this build
/// computes, and only the identifier moved (the outline textures were folded in)
#[test]
fn forms_stamped_before_the_textures_were_folded_still_read() {
    let before = unhex(BEFORE_TEXTURES);
    assert!(PREVIOUS_SEMANTICS_IDS.contains(&before));
    assert_ne!(FONT_SEMANTICS_ID, before);
    for (file, kind, body) in forms_of(&FILES_3C75) {
        let stored = LawIdHasher::new(kind, &before).bytes(&body).finish();
        assert_eq!(
            file[12..HEADER_LEN],
            stored,
            "the file carries the identifier under 3c75cddd"
        );
        assert_eq!(read(kind, file).expect("reads"), &body[..]);
    }
}

/// The forms d6d8e5e stamped under `68aa8928…` still read, the multi-outline one too: their bodies are byte for byte
/// what this build computes, and only the identifier moved (the kana were folded in)
#[test]
fn forms_stamped_before_the_kana_were_folded_still_read() {
    let before = unhex(BEFORE_KANA);
    assert!(PREVIOUS_SEMANTICS_IDS.contains(&before));
    assert_ne!(FONT_SEMANTICS_ID, before);
    let mut all = forms_of(&FILES_68AA);
    all.push((
        include_bytes!("data/previous-id-68aa/multi-outline.bin"),
        <MultiOutlineGlyphPayload as StampedForm>::KIND,
        pack_outline_string("ab", |_ch| Some(star_over_box()))
            .expect("packs")
            .stamp_body(),
    ));
    assert_eq!(all.len(), 4);
    for (file, kind, body) in all {
        let stored = LawIdHasher::new(kind, &before).bytes(&body).finish();
        assert_eq!(
            file[12..HEADER_LEN],
            stored,
            "the file carries the identifier under 68aa8928"
        );
        assert_eq!(read(kind, file).expect("reads"), &body[..]);
    }
}

/// The forms d867b81 stamped under `feab51ef…` still read, the multi-outline one too: their bodies are byte for byte
/// what this build computes, and only the identifier moved (the ASCII chars, the heavy face and the skeleton strings were folded in)
#[test]
fn forms_stamped_by_0_12_0_still_read() {
    let before = unhex(BEFORE_ASCII);
    assert!(PREVIOUS_SEMANTICS_IDS.contains(&before));
    assert_ne!(FONT_SEMANTICS_ID, before);
    let mut all = forms_of(&FILES_FEAB);
    all.push((
        include_bytes!("data/previous-id-feab/multi-outline.bin"),
        <MultiOutlineGlyphPayload as StampedForm>::KIND,
        pack_outline_string("ab", |_ch| Some(star_over_box()))
            .expect("packs")
            .stamp_body(),
    ));
    assert_eq!(all.len(), 4);
    for (file, kind, body) in all {
        let stored = LawIdHasher::new(kind, &before).bytes(&body).finish();
        assert_eq!(
            file[12..HEADER_LEN],
            stored,
            "the file carries the identifier under feab51ef"
        );
        assert_eq!(read(kind, file).expect("reads"), &body[..]);
    }
}

/// The skeleton string d867b81 stamped under `feab51ef…` (a kana, a kanji and a Latin letter) reads: its body is
/// byte for byte what this build computes. With one bit flipped in any byte of its identifier or body it does not
#[test]
fn a_skeleton_string_stamped_by_0_12_0_still_reads() {
    let kind = <MultiSkeletonGlyphPayload as StampedForm>::KIND;
    let before = unhex(BEFORE_ASCII);
    assert!(PREVIOUS_SEMANTICS_IDS.contains(&before));
    assert_ne!(FONT_SEMANTICS_ID, before);
    let sans = MetaFontParams::sans_regular();
    let body = pack_skeleton_string("あ森A", skeleton_lookup(&sans))
        .expect("packs")
        .stamp_body();
    let file = FILES_FEAB[3];
    let stored = LawIdHasher::new(kind, &before).bytes(&body).finish();
    assert_eq!(
        file[12..HEADER_LEN],
        stored,
        "the file carries the identifier under feab51ef"
    );
    assert_eq!(read(kind, file).expect("reads"), &body[..]);
    for at in 12..file.len() {
        let mut changed = file.to_vec();
        changed[at] ^= 1;
        assert!(
            matches!(
                read(kind, &changed),
                Err(StampError::SemanticsMismatch { .. })
            ),
            "byte {at} changed and it read"
        );
    }
    assert_eq!(file.len(), HEADER_LEN + body.len());
}

/// The skeleton strings the builds before that stamped are refused, though this one ("三") holds no kana: the body does
/// not say what it holds. The same body stamped by this build reads.
#[test]
fn skeleton_strings_stamped_before_the_kana_were_redrawn_are_refused() {
    let kind = <MultiSkeletonGlyphPayload as StampedForm>::KIND;
    let payload = pack_skeleton_string("三", dsl_lookup).expect("packs");
    let body = payload.stamp_body();
    for (files, earlier) in [
        (&FILES_210B, OLD),
        (&FILES_3C75, BEFORE_TEXTURES),
        (&FILES_68AA, BEFORE_KANA),
    ] {
        let file = files[3];
        assert_eq!(file[HEADER_LEN..], body[..], "only the identifier differs");
        let stored = LawIdHasher::new(kind, &unhex(earlier))
            .bytes(&body)
            .finish();
        assert_eq!(file[12..HEADER_LEN], stored);
        assert!(matches!(
            read(kind, file),
            Err(StampError::SemanticsMismatch { .. })
        ));
    }
    assert_eq!(read(kind, &payload.stamped()).expect("reads"), &body[..]);
}

#[test]
fn an_old_form_with_a_changed_body_is_refused() {
    for (file, kind, _) in forms() {
        let mut changed = file.to_vec();
        changed[HEADER_LEN] ^= 1;
        assert!(
            matches!(
                read(kind, &changed),
                Err(StampError::SemanticsMismatch { .. })
            ),
            "a changed body read"
        );
    }
}

#[test]
fn an_old_form_read_as_another_form_is_refused() {
    let all = forms();
    let (file, _, _) = all[0];
    let (_, other_kind, _) = all[2];
    assert!(matches!(
        read(other_kind, file),
        Err(StampError::SemanticsMismatch { .. })
    ));
}

#[cfg(feature = "serde")]
#[test]
fn an_old_json_envelope_opens() {
    use alice_font::law_stamp::StampedEnvelope;
    let json = include_str!("data/previous-id/envelope.json");
    let env: StampedEnvelope = serde_json::from_str(json).expect("from json");
    let kind = <AnalyticalGlyphPayload as StampedForm>::KIND;
    assert_eq!(
        env.open(kind).expect("opens"),
        &analytical().stamp_body()[..]
    );
}

/// the multi-outline files 4b50232 wrote (tag v1, 16 contours a glyph) and d591d0e wrote (tag v2, 24 contours a
/// glyph in 4-glyph chunks) read under their own tags, their bodies are not what this build computes (the outline
/// moved to three data textures), and both are refused as this build's form (tag v3)
#[test]
fn the_old_multi_outline_forms_are_refused_as_the_moved_layout() {
    let this = pack_outline_string("ab", |_ch| Some(star_over_box()))
        .expect("packs")
        .stamp_body();
    let kind = <MultiOutlineGlyphPayload as StampedForm>::KIND;
    assert_eq!(kind, b"alice-font/textures/multi-outline/v3");
    let files: [(&[u8], &[u8]); 2] = [
        (
            include_bytes!("data/previous-id/multi-outline.bin"),
            b"alice-font/std140/multi-outline/v1",
        ),
        (
            include_bytes!("data/previous-id/multi-outline-v2.bin"),
            b"alice-font/std140/multi-outline/v2",
        ),
    ];
    for (file, tag) in files {
        let body = read(tag, file).expect("reads under its own tag");
        assert_ne!(body, &this[..]);
        assert_ne!(kind, tag);
        assert!(matches!(
            read(kind, file),
            Err(StampError::SemanticsMismatch { .. })
        ));
    }
    // the v2 file holds the old chunk framing: one chunk of 13,904 bytes for "ab"
    let v2 = read(files[1].1, files[1].0).unwrap();
    assert_eq!(&v2[..4], &1u32.to_be_bytes());
    assert_eq!(&v2[4..12], &13_904u64.to_be_bytes());
}
