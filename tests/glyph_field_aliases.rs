//! The neutral names of the glyph field contract are the originals: same values, same types

use std::any::TypeId;

use alice_font::glyph::GLYPH_SDF_SIZE;
use alice_font::{
    GlyphField, GlyphFieldRowOrder, GlyphFieldSign, GlyphFieldUnit, GlyphSdf, SdfRowOrder, SdfSign,
    SdfUnit, GLYPH_FIELD_ROW0, GLYPH_FIELD_SIGN, GLYPH_FIELD_SIZE, GLYPH_FIELD_SPREAD_EM,
    GLYPH_FIELD_UNIT, GLYPH_SDF_ROW0, GLYPH_SDF_SIGN, GLYPH_SDF_SPREAD_EM, GLYPH_SDF_UNIT,
};

#[test]
fn each_neutral_value_is_the_original() {
    assert_eq!(GLYPH_FIELD_SIZE, GLYPH_SDF_SIZE);
    assert_eq!(GLYPH_FIELD_SIGN, GLYPH_SDF_SIGN);
    assert_eq!(GLYPH_FIELD_UNIT, GLYPH_SDF_UNIT);
    assert_eq!(GLYPH_FIELD_ROW0, GLYPH_SDF_ROW0);
    assert_eq!(
        GLYPH_FIELD_SPREAD_EM.to_bits(),
        GLYPH_SDF_SPREAD_EM.to_bits()
    );
}

#[test]
fn each_neutral_type_is_the_original() {
    assert_eq!(TypeId::of::<GlyphField>(), TypeId::of::<GlyphSdf>());
    assert_eq!(TypeId::of::<GlyphFieldSign>(), TypeId::of::<SdfSign>());
    assert_eq!(TypeId::of::<GlyphFieldUnit>(), TypeId::of::<SdfUnit>());
    assert_eq!(
        TypeId::of::<GlyphFieldRowOrder>(),
        TypeId::of::<SdfRowOrder>()
    );
}

#[test]
fn the_contract_reads_the_same_under_both_names() {
    // the variants are reachable through the neutral names (what a consumer's assertion spells)
    assert_eq!(GLYPH_FIELD_SIGN, GlyphFieldSign::NegativeInside);
    assert_eq!(GLYPH_FIELD_UNIT, GlyphFieldUnit::Em);
    assert_eq!(GLYPH_FIELD_ROW0, GlyphFieldRowOrder::BottomUp);
}
