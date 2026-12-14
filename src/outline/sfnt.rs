//! Glyph fields from a TrueType / OpenType font file (feature `sfnt`)
//!
//! [`SfntGlyphs`] reads a font with `alice-sfnt`, flattens a char's outline (lines kept, each curve
//! cut into [`FLATTEN_STEPS`] lines, coordinates in em) and builds its field with [`rasterize`]
//! A char the font has no glyph for is [`SfntGlyphError::NotInFont`]: no stand-in shape is made

use alloc::vec::Vec;

use alice_sfnt::{ErrorKind, Font, OutlineSink};

use super::{rasterize, OutlineGlyph, RasterizeError};
use crate::glyph::GlyphSdf;

/// Steps per curve when flattening (4 doubles the worst distance error, 16 does not improve it)
pub const FLATTEN_STEPS: usize = 8;

/// Why [`SfntGlyphs`] built no field
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum SfntGlyphError {
    /// The bytes are not a font this reader reads
    Parse(alice_sfnt::Error),
    /// The font has no glyph for the char
    NotInFont(char),
    /// The font uses a table format this reader does not read (a `cmap` subtable format, an outline format):
    /// for the whole font (`ch` is `None`) or for one char's glyph; not the same as the char being absent
    UnsupportedFormat {
        /// the char whose lookup or outline met the format, `None` when the font as a whole is refused
        ch: Option<char>,
        /// the table or field in the unsupported format
        context: &'static str,
    },
    /// The font's tables for the char's glyph could not be read
    Outline {
        /// the char
        ch: char,
        /// what the reader found
        error: alice_sfnt::Error,
    },
    /// The outline was read but not rasterised
    Raster {
        /// the char
        ch: char,
        /// what the rasteriser refused
        error: RasterizeError,
    },
}

impl core::fmt::Display for SfntGlyphError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Parse(e) => write!(f, "font: {e:?}"),
            Self::NotInFont(c) => write!(f, "{c:?} is not in the font"),
            Self::UnsupportedFormat { ch: None, context } => {
                write!(
                    f,
                    "font: {context} is in a format this reader does not read"
                )
            }
            Self::UnsupportedFormat {
                ch: Some(c),
                context,
            } => write!(
                f,
                "{c:?}: {context} is in a format this reader does not read"
            ),
            Self::Outline { ch, error } => write!(f, "{ch:?}: outline {error:?}"),
            Self::Raster { ch, error } => write!(f, "{ch:?}: raster {error:?}"),
        }
    }
}

/// A parsed font that builds one glyph field per char
#[derive(Clone)]
pub struct SfntGlyphs<'a> {
    font: Font<'a>,
    upem: f32,
}

impl<'a> SfntGlyphs<'a> {
    /// Reads the first font in `bytes` (a collection's font 0)
    ///
    /// # Errors
    /// [`SfntGlyphError::UnsupportedFormat`] (with no char) when a table is in a format this reader does not
    /// read, [`SfntGlyphError::Parse`] when the bytes are not a font
    pub fn parse(bytes: &'a [u8]) -> Result<Self, SfntGlyphError> {
        let font = Font::parse(bytes, 0).map_err(|e| {
            // an unknown sfnt version is the reader's word for bytes that are not a font at all, so it stays a
            // Parse error; any other unsupported table is a font in a format this reader does not read
            if e.kind == ErrorKind::Unsupported && e.context != "sfnt version" {
                SfntGlyphError::UnsupportedFormat {
                    ch: None,
                    context: e.context,
                }
            } else {
                SfntGlyphError::Parse(e)
            }
        })?;
        Ok(Self {
            upem: f32::from(font.units_per_em()),
            font,
        })
    }

    /// The face's weight class (`OS/2` usWeightClass, 400 regular, 700 bold), `None` when the font has no `OS/2`
    ///
    /// # Errors
    /// [`SfntGlyphError::Parse`] when the `OS/2` table ends before the field or holds a value outside 1..=1000
    pub fn weight_class(&self) -> Result<Option<u16>, SfntGlyphError> {
        self.font.weight_class().map_err(SfntGlyphError::Parse)
    }

    /// Whether the font maps `ch` to a glyph
    ///
    /// A cmap that can not be read, or a font with no Unicode subtable this reader reads, answers `false` here;
    /// [`Self::glyph`] and [`Self::outline`] report why ([`SfntGlyphError::UnsupportedFormat`] /
    /// [`SfntGlyphError::Outline`]), so use them when the reason matters.
    #[must_use]
    pub fn has(&self, ch: char) -> bool {
        matches!(self.font.glyph_index(ch as u32), Ok(Some(_)))
    }

    /// The flattened outline of `ch` in em (y up), with its advance
    ///
    /// # Errors
    /// [`SfntGlyphError::NotInFont`], [`SfntGlyphError::UnsupportedFormat`] (the font has no char map this
    /// reader reads, or the glyph's outline is in a format it does not read) or [`SfntGlyphError::Outline`]
    pub fn outline(&self, ch: char) -> Result<OutlineGlyph, SfntGlyphError> {
        let at = |error: alice_sfnt::Error| {
            if error.kind == ErrorKind::Unsupported {
                SfntGlyphError::UnsupportedFormat {
                    ch: Some(ch),
                    context: error.context,
                }
            } else {
                SfntGlyphError::Outline { ch, error }
            }
        };
        if !self.font.has_unicode_cmap() {
            return Err(SfntGlyphError::UnsupportedFormat {
                ch: Some(ch),
                context: "cmap (no Unicode subtable in a format this reader reads)",
            });
        }
        let gid = self
            .font
            .glyph_index(ch as u32)
            .map_err(at)?
            .ok_or(SfntGlyphError::NotInFont(ch))?;
        let mut flat = Flat {
            contours: Vec::new(),
            current: Vec::new(),
            scale: 1.0 / self.upem,
            pen: [0.0; 2],
        };
        self.font.outline(gid, &mut flat).map_err(at)?;
        flat.close();
        let advance = f32::from(self.font.advance(gid).map_err(at)?) / self.upem;
        Ok(OutlineGlyph {
            codepoint: ch,
            contours: flat.contours,
            advance,
        })
    }

    /// The glyph field of `ch`
    ///
    /// # Errors
    /// [`SfntGlyphError::NotInFont`], [`SfntGlyphError::UnsupportedFormat`], [`SfntGlyphError::Outline`] or
    /// [`SfntGlyphError::Raster`]
    pub fn glyph(&self, ch: char) -> Result<GlyphSdf, SfntGlyphError> {
        rasterize(&self.outline(ch)?).map_err(|error| SfntGlyphError::Raster { ch, error })
    }
}

struct Flat {
    contours: Vec<Vec<[f32; 2]>>,
    current: Vec<[f32; 2]>,
    scale: f32,
    pen: [f32; 2],
}

impl OutlineSink for Flat {
    fn move_to(&mut self, x: f32, y: f32) {
        if !self.current.is_empty() {
            self.contours.push(core::mem::take(&mut self.current));
        }
        self.pen = [x * self.scale, y * self.scale];
        self.current.push(self.pen);
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.pen = [x * self.scale, y * self.scale];
        self.current.push(self.pen);
    }
    #[allow(clippy::cast_precision_loss)]
    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        let s = self.scale;
        let (a, b, c) = (self.pen, [x1 * s, y1 * s], [x * s, y * s]);
        for i in 1..=FLATTEN_STEPS {
            let t = i as f32 / FLATTEN_STEPS as f32;
            let u = 1.0 - t;
            self.current.push([
                u * u * a[0] + 2.0 * u * t * b[0] + t * t * c[0],
                u * u * a[1] + 2.0 * u * t * b[1] + t * t * c[1],
            ]);
        }
        self.pen = c;
    }
    #[allow(clippy::cast_precision_loss)]
    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let s = self.scale;
        let (a, b, c, d) = (self.pen, [x1 * s, y1 * s], [x2 * s, y2 * s], [x * s, y * s]);
        for i in 1..=FLATTEN_STEPS {
            let t = i as f32 / FLATTEN_STEPS as f32;
            let u = 1.0 - t;
            let f = |k: usize| {
                u * u * u * a[k]
                    + 3.0 * u * u * t * b[k]
                    + 3.0 * u * t * t * c[k]
                    + t * t * t * d[k]
            };
            self.current.push([f(0), f(1)]);
        }
        self.pen = d;
    }
    fn close(&mut self) {
        if !self.current.is_empty() {
            self.contours.push(core::mem::take(&mut self.current));
        }
    }
}
