//! Outline (polygon contour) rendering path — L0 shader API (v0.6.0 S6.3.3)。
//!
//! S6.3.3 milestone: TTF-derived polygon outline を fragment shader が
//! winding number test で per-pixel evaluation する path。既存 stroke+pen
//! envelope path (S6.3.1-b.4) と並列に提供、real font-derived character
//! shapes を law-only shipping (polygon points = 法則) で render 可能に。
//!
//! # L0/L1 分離 design (2026-07-30 制定)
//!
//! - **L0 (このcrate)** = `OutlineGlyph` 型 + `pack_outline_for_shader` +
//!   GLSL shader (`shaders/analytical_outline.{vert,frag}.glsl`)。
//!   data 非依存の shader path infrastructure。
//! - **L1 (outline provider)** = BIZ UDPGothic 等 TTF-derived outline data
//!   の provider (`regular_outline(ch) -> OutlineGlyph` の形)。
//! - **Consumer** = L0 + L1 両方 import、L1 で data 取得 → L0 で shader
//!   pack + render。ALICE-Font 単独では synthetic sample のみ使用可。
//!
//! # runtime texture upload = 0 byte
//!
//! Polygon points (contour list) は uniform buffer 経由の数値、bitmap / atlas
//! / TTF outline binary 一切なし。「データを送るな、法則を送れ」原則遵守。
//!
//! # 使い方
//!
//! ```
//! use alice_font::outline::{OutlineGlyph, pack_outline_for_shader};
//!
//! // Synthetic 三 (3 rectangles) — 実 BIZ UDPGothic data は L1 (outline provider) 経由。
//! let three = OutlineGlyph {
//!     codepoint: '三',
//!     contours: vec![
//!         vec![[0.15, 0.75], [0.85, 0.75], [0.85, 0.85], [0.15, 0.85]],
//!         vec![[0.20, 0.45], [0.80, 0.45], [0.80, 0.55], [0.20, 0.55]],
//!         vec![[0.10, 0.15], [0.90, 0.15], [0.90, 0.25], [0.10, 0.25]],
//!     ],
//!     advance: 1.0,
//! };
//! let payload = pack_outline_for_shader(&three).unwrap();
//! assert_eq!(payload.total_points(), 12);
//! assert_eq!(payload.contour_count(), 3);
//! ```
//!
//! SPDX-License-Identifier: LicenseRef-Proprietary
//! Author: Moroya Sakamoto

extern crate alloc;
use alloc::vec::Vec;

#[cfg(feature = "coverage-reference")]
pub mod coverage_ref;
pub mod lattice;
mod raster;
#[cfg(feature = "sfnt")]
pub mod sfnt;
pub use raster::{
    rasterize, signed_distances, RasterizeError, RASTER_MAX_CONTOURS, RASTER_MAX_PIECES,
    RASTER_MAX_POINTS, TILE_EM_BOTTOM, TILE_EM_LEFT, TILE_EM_RIGHT, TILE_EM_TOP,
};

/// UBO 内 polygon point 最大数 (packed 2/vec4 = 128 vec4 slot、std140 で 2048B)。
pub const OUTLINE_MAX_POINTS: usize = 256;

/// UBO 内 contour 最大数 (各 contour = start/count/0/0 vec4 = 16 slot、std140 256B)。
///
/// v0.6.7: 12 → 16 に拡張 (護 = 13 contour が truncate されていた事案解消)。
/// BIZ UDPGothic 実測で 護 (13) が唯一の 12 超過、16 で完全カバー。
pub const OUTLINE_MAX_CONTOURS: usize = 16;

/// GLSL `layout(std140) uniform OutlineBlock` に対応する fixed-size UBO 総 byte 数。
///
/// - point 領域 (128 vec4 × 16 = 2048B、packed 2 point/vec4)
/// - contour info (16 vec4 × 16 = 256B、std140 alignment に応じて padding)
/// - outline meta vec4 (16B)
///
/// 合計 **2,320 byte** fixed (v0.6.7)。WebGL2 GL_MAX_UNIFORM_BLOCK_SIZE min 16KB 内。
pub const OUTLINE_UBO_SIZE: usize = OUTLINE_POINTS_AREA_SIZE + OUTLINE_CONTOURS_AREA_SIZE + 16;

/// UBO 内 packed point 領域 (2 point/vec4 × 128 vec4 = 2,048B)。
pub const OUTLINE_POINTS_AREA_SIZE: usize = (OUTLINE_MAX_POINTS / 2) * 16;

/// UBO 内 contour info 領域 (v0.6.7: 16 vec4 × 16 = **256B**、was 192B)。
pub const OUTLINE_CONTOURS_AREA_SIZE: usize = OUTLINE_MAX_CONTOURS * 16;

/// TTF-derived polygon outline (data 非依存、法則 shipping)。
///
/// `contours` = 閉じた polygon list。各 contour は最初と最後の点が implicit
/// に接続される (winding number 計算時に close edge を追加)。
/// `contours[i]` が外形、以降は holes (e.g. `田` = 外 + 4 内)。
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct OutlineGlyph {
    /// Unicode codepoint。
    pub codepoint: char,
    /// 各 contour = 閉じた polygon (最初と最後の点は implicit に接続)。
    pub contours: Vec<Vec<[f32; 2]>>,
    /// Advance width (em unit)。
    pub advance: f32,
}

impl OutlineGlyph {
    /// 全 contour の point 総数。
    #[must_use]
    pub fn total_points(&self) -> usize {
        self.contours.iter().map(Vec::len).sum()
    }

    /// Contour 数。
    #[must_use]
    pub fn contour_count(&self) -> usize {
        self.contours.len()
    }

    /// Bounding box `(xmin, ymin, xmax, ymax)`。全 contour 全 point を走査。
    /// 空 outline (contour または point ゼロ) は `(0, 0, 0, 0)` を返す。
    #[must_use]
    pub fn bounding_box(&self) -> [f32; 4] {
        let mut min_x = f32::MAX;
        let mut min_y = f32::MAX;
        let mut max_x = f32::MIN;
        let mut max_y = f32::MIN;
        for contour in &self.contours {
            for &[x, y] in contour {
                if x < min_x {
                    min_x = x;
                }
                if y < min_y {
                    min_y = y;
                }
                if x > max_x {
                    max_x = x;
                }
                if y > max_y {
                    max_y = y;
                }
            }
        }
        if min_x == f32::MAX {
            [0.0, 0.0, 0.0, 0.0]
        } else {
            [min_x, min_y, max_x, max_y]
        }
    }
}

/// Why an outline (or a text of outlines) was not packed for the shader
///
/// A packed payload always holds every point and contour of its glyphs: an outline larger than the shader's
/// per-glyph block is refused here, never cut (before 0.9 the writer dropped the points and contours past the
/// block silently, and dense glyphs were drawn with strokes missing)
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub enum OutlinePackError {
    /// No contour, or fewer than 3 points in all
    Empty,
    /// No char of the text has an outline (the provider gave none)
    NoGlyph,
    /// More points than the shader's per-glyph block holds
    TooManyPoints {
        /// the glyph's char
        ch: char,
        /// its points
        points: usize,
        /// the block's
        max: usize,
    },
    /// More contours than the shader's per-glyph block holds
    TooManyContours {
        /// the glyph's char
        ch: char,
        /// its contours
        contours: usize,
        /// the block's
        max: usize,
    },
    /// The text does not fit in one of the outline textures (nothing is cut)
    TextureFull {
        /// the texture
        which: TextureKind,
        /// what the text needs (points, contours or glyphs)
        needed: usize,
        /// what the texture holds
        max: usize,
    },
    /// The layout does not hold one entry per glyph
    LayoutLength {
        /// glyphs
        glyphs: usize,
        /// layout entries
        layout: usize,
    },
    /// A value the textures could not hold: the text's advance not finite and above 0, a point or a glyph's
    /// advance or offset not finite (the same check [`OutlineTextures::from_parts`] makes)
    Textures(OutlineTextureError),
}

impl core::fmt::Display for OutlinePackError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Empty => write!(f, "the outline has no contour or fewer than 3 points"),
            Self::NoGlyph => write!(f, "no char of the text has an outline"),
            Self::TooManyPoints { ch, points, max } => {
                write!(
                    f,
                    "{ch:?} has {points} points, the shader holds {max} a glyph"
                )
            }
            Self::TooManyContours { ch, contours, max } => {
                write!(
                    f,
                    "{ch:?} has {contours} contours, the shader holds {max} a glyph"
                )
            }
            Self::TextureFull { which, needed, max } => {
                write!(
                    f,
                    "the text needs {needed} {which}, the outline texture holds {max}"
                )
            }
            Self::LayoutLength { glyphs, layout } => {
                write!(f, "{glyphs} glyphs but {layout} layout entries")
            }
            Self::Textures(e) => write!(f, "{e}"),
        }
    }
}

impl core::error::Error for OutlinePackError {}

/// `glyph` within `max_points` points and `max_contours` contours
fn check_limits(
    glyph: &OutlineGlyph,
    max_points: usize,
    max_contours: usize,
) -> Result<(), OutlinePackError> {
    let points = glyph.total_points();
    if points > max_points {
        return Err(OutlinePackError::TooManyPoints {
            ch: glyph.codepoint,
            points,
            max: max_points,
        });
    }
    let contours = glyph.contour_count();
    if contours > max_contours {
        return Err(OutlinePackError::TooManyContours {
            ch: glyph.codepoint,
            contours,
            max: max_contours,
        });
    }
    Ok(())
}

/// Fragment shader ready outline payload。
///
/// `pack_outline_for_shader` が生成、`to_std140_bytes` で UBO 用 byte 列に変換。
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct OutlineGlyphPayload {
    /// 元 OutlineGlyph の参照 (clone、to_std140_bytes で消費)、[`OUTLINE_MAX_POINTS`] / [`OUTLINE_MAX_CONTOURS`] 以内
    glyph: OutlineGlyph,
    /// Bounding box (JS 側 debug + zoom fit 用)。
    bounding_box: [f32; 4],
}

impl OutlineGlyphPayload {
    /// The glyph (within the block's limits)
    #[must_use]
    pub fn glyph(&self) -> &OutlineGlyph {
        &self.glyph
    }

    /// Bounding box `(xmin, ymin, xmax, ymax)`
    #[must_use]
    pub fn bounding_box(&self) -> [f32; 4] {
        self.bounding_box
    }

    #[must_use]
    pub fn total_points(&self) -> usize {
        self.glyph.total_points()
    }

    #[must_use]
    pub fn contour_count(&self) -> usize {
        self.glyph.contour_count()
    }

    /// UBO byte size ([`OUTLINE_UBO_SIZE`] = 2,256 fixed)。
    #[must_use]
    pub fn payload_bytes(&self) -> usize {
        OUTLINE_UBO_SIZE
    }

    /// std140 UBO 用の byte 列を出力 (little-endian、2,256B fixed)。
    ///
    /// Layout (`shaders/analytical_outline.frag.glsl` と bit-exact 一致):
    /// - Offset 0..2,048: `vec4 uPoints[128]` (256 point packed 2 per vec4)
    /// - Offset 2,048..2,240: `vec4 uContourInfo[12]` (start, count, 0, 0 as float × 12)
    /// - Offset 2,240..2,256: `vec4 uOutlineMeta` (contour_count_f, total_points_f, advance, 0)
    #[must_use]
    pub fn to_std140_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(OUTLINE_UBO_SIZE);

        // Section 1: packed points (128 vec4 = 2048B、2 point/vec4)
        // Flatten contours → point list.
        let mut flat_points: Vec<[f32; 2]> = Vec::new();
        // the payload is within OUTLINE_MAX_POINTS (pack_outline_for_shader), so every point is written
        for contour in &self.glyph.contours {
            flat_points.extend_from_slice(contour);
        }
        // Pad to MAX_POINTS with zeros (未使用 slot は 0)。
        while flat_points.len() < OUTLINE_MAX_POINTS {
            flat_points.push([0.0, 0.0]);
        }
        // 2 point per vec4 packed。
        for chunk in flat_points.chunks(2) {
            out.extend_from_slice(&chunk[0][0].to_le_bytes());
            out.extend_from_slice(&chunk[0][1].to_le_bytes());
            out.extend_from_slice(&chunk[1][0].to_le_bytes());
            out.extend_from_slice(&chunk[1][1].to_le_bytes());
        }
        debug_assert_eq!(out.len(), OUTLINE_POINTS_AREA_SIZE);

        // Section 2: contour info (12 vec4 = 192B、per contour: start, count, 0, 0 as f32)
        let mut cursor = 0u32;
        for contour in &self.glyph.contours {
            #[allow(clippy::cast_precision_loss)]
            let start_f = cursor as f32;
            #[allow(clippy::cast_precision_loss)]
            let count_f = contour.len() as f32;
            out.extend_from_slice(&start_f.to_le_bytes());
            out.extend_from_slice(&count_f.to_le_bytes());
            out.extend_from_slice(&0f32.to_le_bytes());
            out.extend_from_slice(&0f32.to_le_bytes());
            #[allow(clippy::cast_possible_truncation)]
            let contour_len_u32 = contour.len() as u32;
            cursor += contour_len_u32;
        }
        // Pad remaining contour slots with zero (16B each)。
        let remaining_slots = OUTLINE_MAX_CONTOURS - self.glyph.contour_count();
        for _ in 0..remaining_slots {
            out.extend_from_slice(&[0u8; 16]);
        }
        debug_assert_eq!(
            out.len(),
            OUTLINE_POINTS_AREA_SIZE + OUTLINE_CONTOURS_AREA_SIZE
        );

        // Section 3: uOutlineMeta vec4 (16B)
        // (contour_count_f, total_points_f, advance, 0)
        #[allow(clippy::cast_precision_loss)]
        let contour_count_f = self.contour_count() as f32;
        #[allow(clippy::cast_precision_loss)]
        let total_points_f = self.total_points() as f32;
        out.extend_from_slice(&contour_count_f.to_le_bytes());
        out.extend_from_slice(&total_points_f.to_le_bytes());
        out.extend_from_slice(&self.glyph.advance.to_le_bytes());
        out.extend_from_slice(&0f32.to_le_bytes());

        debug_assert_eq!(out.len(), OUTLINE_UBO_SIZE);
        out
    }
}

/// Outline を fragment-shader-ready payload に pack。
///
/// # Errors
/// [`OutlinePackError::Empty`] when the outline has no contour or fewer than 3 points,
/// [`OutlinePackError::TooManyPoints`] / [`OutlinePackError::TooManyContours`] past [`OUTLINE_MAX_POINTS`] /
/// [`OUTLINE_MAX_CONTOURS`] (nothing is cut)
pub fn pack_outline_for_shader(
    outline: &OutlineGlyph,
) -> Result<OutlineGlyphPayload, OutlinePackError> {
    // a single glyph drawn alone needs a shape (a text may hold a space: see MultiOutlineGlyphPayload::new)
    if outline.contours.is_empty() || outline.total_points() < 3 {
        return Err(OutlinePackError::Empty);
    }
    check_limits(outline, OUTLINE_MAX_POINTS, OUTLINE_MAX_CONTOURS)?;
    Ok(OutlineGlyphPayload {
        glyph: outline.clone(),
        bounding_box: outline.bounding_box(),
    })
}

// ============================================================================
// Multi-outline text in data textures (0.10.0)
// ============================================================================

/// Width of every outline texture, texels: 2048 is the `MAX_TEXTURE_SIZE` WebGL2 guarantees, so the
/// layout does not depend on the device; a text takes only the rows it needs
pub const OUTLINE_TEXTURE_WIDTH: usize = 2048;

/// Most rows of an outline texture (the guaranteed `MAX_TEXTURE_SIZE`)
pub const OUTLINE_TEXTURE_MAX_ROWS: usize = 2048;

/// Most points of one text: 2 points a texel of the points texture
pub const OUTLINE_TEXTURE_MAX_POINTS: usize = OUTLINE_TEXTURE_WIDTH * OUTLINE_TEXTURE_MAX_ROWS * 2;

/// Most contours of one text: 1 contour a texel of the contours texture
pub const OUTLINE_TEXTURE_MAX_CONTOURS: usize = OUTLINE_TEXTURE_WIDTH * OUTLINE_TEXTURE_MAX_ROWS;

/// Most glyphs of one text: 1 glyph a texel of the glyphs texture
pub const OUTLINE_TEXTURE_MAX_GLYPHS: usize = OUTLINE_TEXTURE_WIDTH * OUTLINE_TEXTURE_MAX_ROWS;

/// Which outline texture a text does not fit in
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextureKind {
    /// `uOutlinePoints` ([`OUTLINE_TEXTURE_MAX_POINTS`])
    Points,
    /// `uOutlineContours` ([`OUTLINE_TEXTURE_MAX_CONTOURS`])
    Contours,
    /// `uOutlineGlyphs` ([`OUTLINE_TEXTURE_MAX_GLYPHS`])
    Glyphs,
}

impl core::fmt::Display for TextureKind {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(match self {
            Self::Points => "points",
            Self::Contours => "contours",
            Self::Glyphs => "glyphs",
        })
    }
}

/// The vertex shader (GLSL ES 3.00, WebGL2) that reads [`MultiOutlineGlyphPayload::to_textures`]: one
/// instance per glyph (`gl_InstanceID` is the glyph's index in the text), the text's em box fitted into the
/// canvas with its aspect kept, each quad grown by a pixel so the fragment shader sees every pixel of the
/// glyph's box
///
/// Uniforms: `uOutlineGlyphs` (`highp sampler2D`, RGBA32F), `uTotalAdvance` (em), `uCanvasSize` (pixels)
/// and `uYPadding` (em above and below the baseline box); attribute `aQuadPos` (the unit quad, -1..1)
pub const MULTI_OUTLINE_VERT_GLSL: &str =
    include_str!("../shaders/analytical_multi_outline.vert.glsl");

/// The fragment shader (GLSL ES 3.00, WebGL2) paired with [`MULTI_OUTLINE_VERT_GLSL`]: the glyph point
/// of each pixel is computed from its centre (`gl_FragCoord` less `uViewOrigin`, the viewport's lower
/// left; uniforms `uCanvasSize`, `uYPadding` and `uTotalAdvance` as for the vertex shader), outside the
/// glyph's box the pixel is discarded; the nonzero winding of the glyph's contours for inside, the nearest
/// segment for the distance, and `1 - smoothstep(-uAntiAlias, uAntiAlias, d)` for the coverage that mixes
/// `uBgColor` to `uFgColor`; the outline is read from `uOutlinePoints` (RGBA32F), `uOutlineContours`
/// (RG32I) and `uOutlineGlyphs` (RGBA32F), all `highp`, sampled with `texelFetch` (no filtering)
pub const MULTI_OUTLINE_FRAG_GLSL: &str =
    include_str!("../shaders/analytical_multi_outline.frag.glsl");

/// 単一 glyph の text layout 内配置情報 (em 座標)。
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[repr(C)]
pub struct OutlineGlyphLayout {
    /// この glyph の左端 x 座標 (em 単位、text 全体 0 起点)。
    pub x_offset: f32,
    /// この glyph の advance (em 単位)。
    pub advance: f32,
}

/// A text of outlines, every glyph whole: the glyphs, where each sits, and the text's advance
///
/// Drawn with one instanced draw from three data textures ([`Self::to_textures`]): a glyph holds any
/// number of points and contours; only the whole text is bounded, by the textures' size
/// ([`OUTLINE_TEXTURE_MAX_POINTS`], [`OUTLINE_TEXTURE_MAX_CONTOURS`], [`OUTLINE_TEXTURE_MAX_GLYPHS`])
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct MultiOutlineGlyphPayload {
    /// 各 glyph の outline (reading order、未登録 char は skip)
    glyphs: Vec<OutlineGlyph>,
    /// 各 glyph の text layout 配置 (glyph と同じ数)。
    layout: Vec<OutlineGlyphLayout>,
    /// Text 全体の advance (em 単位)。
    total_advance: f32,
}

impl MultiOutlineGlyphPayload {
    /// A payload of `glyphs` placed by `layout` (one entry per glyph), `total_advance` em wide
    ///
    /// # Errors
    /// [`OutlinePackError::NoGlyph`] when there is no glyph, [`OutlinePackError::LayoutLength`] when the layout
    /// does not hold one entry per glyph, and [`OutlinePackError::TextureFull`] naming the texture the text
    /// does not fit in (nothing is cut); a glyph without contours (a space) is placed and draws nothing
    pub fn new(
        glyphs: Vec<OutlineGlyph>,
        layout: Vec<OutlineGlyphLayout>,
        total_advance: f32,
    ) -> Result<Self, OutlinePackError> {
        if glyphs.is_empty() {
            return Err(OutlinePackError::NoGlyph);
        }
        if glyphs.len() != layout.len() {
            return Err(OutlinePackError::LayoutLength {
                glyphs: glyphs.len(),
                layout: layout.len(),
            });
        }
        let points: usize = glyphs.iter().map(OutlineGlyph::total_points).sum();
        let contours: usize = glyphs.iter().map(OutlineGlyph::contour_count).sum();
        for (which, needed, max) in [
            (TextureKind::Points, points, OUTLINE_TEXTURE_MAX_POINTS),
            (
                TextureKind::Contours,
                contours,
                OUTLINE_TEXTURE_MAX_CONTOURS,
            ),
            (
                TextureKind::Glyphs,
                glyphs.len(),
                OUTLINE_TEXTURE_MAX_GLYPHS,
            ),
        ] {
            if needed > max {
                return Err(OutlinePackError::TextureFull { which, needed, max });
            }
        }
        // the values the textures hold, by the same checks as [`check_texture_parts`] and at the same
        // indices, so a payload this accepts makes textures `from_parts` accepts
        let values = || -> Result<(), OutlineTextureError> {
            check_total_advance(total_advance)?;
            let mut point = 0usize;
            for (g, (glyph, at)) in glyphs.iter().zip(&layout).enumerate() {
                check_finite(TextureKind::Glyphs, g * 4, at.advance)?;
                check_finite(TextureKind::Glyphs, g * 4 + 1, at.x_offset)?;
                for p in glyph.contours.iter().flatten() {
                    check_finite(TextureKind::Points, point * 2, p[0])?;
                    check_finite(TextureKind::Points, point * 2 + 1, p[1])?;
                    point += 1;
                }
            }
            Ok(())
        };
        values().map_err(OutlinePackError::Textures)?;
        Ok(Self {
            glyphs,
            layout,
            total_advance,
        })
    }

    /// The glyphs, in reading order
    #[must_use]
    pub fn glyphs(&self) -> &[OutlineGlyph] {
        &self.glyphs
    }

    /// Where each glyph sits, one entry per glyph
    #[must_use]
    pub fn layout(&self) -> &[OutlineGlyphLayout] {
        &self.layout
    }

    /// The text's advance, em
    #[must_use]
    pub fn total_advance(&self) -> f32 {
        self.total_advance
    }

    /// How many glyphs (instances of the draw)
    #[must_use]
    pub fn glyph_count(&self) -> usize {
        self.glyphs.len()
    }

    /// Points of the whole text
    #[must_use]
    pub fn total_points(&self) -> usize {
        self.glyphs.iter().map(OutlineGlyph::total_points).sum()
    }

    /// Contours of the whole text
    #[must_use]
    pub fn contour_count(&self) -> usize {
        self.glyphs.iter().map(OutlineGlyph::contour_count).sum()
    }

    /// The three textures the shaders read (see [`OutlineTextures`])
    #[must_use]
    #[allow(
        clippy::cast_precision_loss,
        reason = "contour starts and counts are below 2^23 (the texture limits), exact in f32"
    )]
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_possible_wrap,
        reason = "point indices and counts are below 2^24 (the texture limits), in i32"
    )]
    pub fn to_textures(&self) -> OutlineTextures {
        let w = OUTLINE_TEXTURE_WIDTH;
        let points_rows = self.total_points().div_ceil(2 * w).max(1);
        let contours_rows = self.contour_count().div_ceil(w).max(1);
        let glyphs_rows = self.glyphs.len().div_ceil(w).max(1);
        let mut points = alloc::vec![0f32; points_rows * w * 4];
        let mut contours = alloc::vec![0i32; contours_rows * w * 2];
        let mut glyphs = alloc::vec![0f32; glyphs_rows * w * 4];
        let mut point = 0usize;
        let mut contour = 0usize;
        for (g, (glyph, at)) in self.glyphs.iter().zip(&self.layout).enumerate() {
            let first_contour = contour;
            for c in &glyph.contours {
                contours[contour * 2] = point as i32;
                contours[contour * 2 + 1] = c.len() as i32;
                contour += 1;
                for p in c {
                    points[point * 2] = p[0];
                    points[point * 2 + 1] = p[1];
                    point += 1;
                }
            }
            glyphs[g * 4] = at.advance;
            glyphs[g * 4 + 1] = at.x_offset;
            glyphs[g * 4 + 2] = first_contour as f32;
            glyphs[g * 4 + 3] = glyph.contours.len() as f32;
        }
        let tex = OutlineTextures {
            points,
            contours,
            glyphs,
            points_rows,
            contours_rows,
            glyphs_rows,
            total_advance: self.total_advance,
            glyph_count: self.glyphs.len(),
        };
        // every payload `new` accepts makes textures the one check accepts (the round-trip tests run it in
        // release too)
        debug_assert_eq!(
            check_texture_parts(&tex.clone().into_parts()),
            Ok(()),
            "to_textures made textures the check refuses"
        );
        tex
    }
}

/// The outline of a text in three textures, each [`OUTLINE_TEXTURE_WIDTH`] texels wide and as many rows as
/// the text needs (at least 1), rows from texel 0 (upload with `texImage2D` row 0 first):
///
/// - `uOutlinePoints` (RGBA32F, [`Self::points`]): every point of the text in reading order, 2 a texel
///   (`xy` the even point, `zw` the odd one); point `i` is in texel `i / 2` at
///   `(texel % W, texel / W)`
/// - `uOutlineContours` (RG32I, [`Self::contours`]): contour `c` of the text in texel
///   `(c % W, c / W)` as (first point, point count)
/// - `uOutlineGlyphs` (RGBA32F, [`Self::glyphs`]): glyph `g` in texel `(g % W, g / W)` as
///   (advance, x offset, first contour, contour count); the two counts are integers below 2^23, exact in f32
///
/// Sample with `texelFetch` (no filtering, no mipmaps: `NEAREST`, `TEXTURE_MAX_LEVEL` 0)
#[derive(Debug, Clone, PartialEq)]
pub struct OutlineTextures {
    points: Vec<f32>,
    contours: Vec<i32>,
    glyphs: Vec<f32>,
    points_rows: usize,
    contours_rows: usize,
    glyphs_rows: usize,
    total_advance: f32,
    glyph_count: usize,
}

impl OutlineTextures {
    /// `uOutlinePoints`, RGBA32F, `W x points_rows` texels
    #[must_use]
    pub fn points(&self) -> &[f32] {
        &self.points
    }

    /// `uOutlineContours`, RG32I, `W x contours_rows` texels
    #[must_use]
    pub fn contours(&self) -> &[i32] {
        &self.contours
    }

    /// `uOutlineGlyphs`, RGBA32F, `W x glyphs_rows` texels
    #[must_use]
    pub fn glyphs(&self) -> &[f32] {
        &self.glyphs
    }

    /// Rows of `uOutlinePoints`
    #[must_use]
    pub fn points_rows(&self) -> usize {
        self.points_rows
    }

    /// Rows of `uOutlineContours`
    #[must_use]
    pub fn contours_rows(&self) -> usize {
        self.contours_rows
    }

    /// Rows of `uOutlineGlyphs`
    #[must_use]
    pub fn glyphs_rows(&self) -> usize {
        self.glyphs_rows
    }

    /// The text's advance (`uTotalAdvance`), em
    #[must_use]
    pub fn total_advance(&self) -> f32 {
        self.total_advance
    }

    /// The glyphs of the text (instances of the draw)
    #[must_use]
    pub fn glyph_count(&self) -> usize {
        self.glyph_count
    }

    /// Bytes of the three textures as uploaded (4 bytes a channel)
    #[must_use]
    pub fn byte_len(&self) -> usize {
        4 * (self.points.len() + self.contours.len() + self.glyphs.len())
    }
}

/// The parts of an [`OutlineTextures`], moved out by [`OutlineTextures::into_parts`] and back in by
/// [`OutlineTextures::from_parts`] (by value, nothing is copied): what a reader that got the three textures as
/// bytes (another thread, a buffer) holds before the textures are checked
///
/// The fields are public so a reader can build the parts from its own bytes; a field added later is a breaking
/// change (a new minor version before 1.0). The draw's instance count is [`OutlineTextures::glyph_count`]: a
/// reader keeps no count of its own
#[derive(Debug, Clone, PartialEq)]
pub struct OutlineTextureParts {
    /// `uOutlinePoints`, RGBA32F, `W x points_rows` texels
    pub points: Vec<f32>,
    /// `uOutlineContours`, RG32I, `W x contours_rows` texels
    pub contours: Vec<i32>,
    /// `uOutlineGlyphs`, RGBA32F, `W x glyphs_rows` texels
    pub glyphs: Vec<f32>,
    /// rows of `uOutlinePoints`
    pub points_rows: usize,
    /// rows of `uOutlineContours`
    pub contours_rows: usize,
    /// rows of `uOutlineGlyphs`
    pub glyphs_rows: usize,
    /// the text's advance (`uTotalAdvance`), em
    pub total_advance: f32,
    /// the glyphs of the text (instances of the draw)
    pub glyph_count: usize,
}

/// Why [`OutlineTextures::from_parts`] refused the parts: they are not the textures
/// [`MultiOutlineGlyphPayload::to_textures`] makes, so a shader or [`texture_reference`] reading them could
/// leave the data or loop without bound
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub enum OutlineTextureError {
    /// A texture of no rows, more than [`OUTLINE_TEXTURE_MAX_ROWS`], or one whose size overflows
    Rows {
        /// the texture
        which: TextureKind,
        /// its rows
        rows: usize,
    },
    /// A texture's values are not `rows x W x channels`
    Length {
        /// the texture
        which: TextureKind,
        /// values given
        len: usize,
        /// values its rows hold
        want: usize,
    },
    /// Not the fewest rows that hold the text (the pack writes the fewest, at least 1)
    RowsNotFewest {
        /// the texture
        which: TextureKind,
        /// its rows
        rows: usize,
        /// the fewest that hold the text
        want: usize,
    },
    /// No glyph, or more glyphs than `uOutlineGlyphs` holds
    GlyphCount {
        /// glyphs given
        count: usize,
        /// texels of `uOutlineGlyphs`
        capacity: usize,
    },
    /// The text's advance is not finite and above 0 (the shaders divide by it)
    TotalAdvance(f32),
    /// A glyph's first contour or contour count is not a whole number in `0..2^23` (exact in f32) with the sign
    /// bit clear (`-0.0` is refused: the pack writes `+0.0`)
    GlyphField {
        /// the glyph
        glyph: usize,
        /// the value read
        value: f32,
    },
    /// A glyph's first contour is not where the glyphs before it end (contours overlap, run backwards or
    /// leave a gap)
    GlyphLayout {
        /// the glyph
        glyph: usize,
        /// its first contour
        first: f32,
        /// where the glyphs before it end
        want: usize,
    },
    /// A glyph's contours go past `uOutlineContours`
    GlyphOutOfContours {
        /// the glyph
        glyph: usize,
        /// the end of its contours
        end: u64,
        /// texels of `uOutlineContours`
        capacity: usize,
    },
    /// A contour's first point is not where the contours before it end, or its point count is negative
    ContourLayout {
        /// the contour
        contour: usize,
        /// its first point
        first: i32,
        /// its point count
        count: i32,
        /// where the contours before it end
        want: u64,
    },
    /// A contour's points go past `uOutlinePoints`
    ContourOutOfPoints {
        /// the contour
        contour: usize,
        /// the end of its points
        end: u64,
        /// points `uOutlinePoints` holds
        capacity: usize,
    },
    /// A value the text uses is not finite (a point's coordinate, a glyph's advance or offset)
    NonFinite {
        /// the texture
        which: TextureKind,
        /// the value's index in the texture's data
        index: usize,
    },
    /// A value the text does not use is not 0 (the pack leaves the rest of the last row 0)
    Padding {
        /// the texture
        which: TextureKind,
        /// the value's index in the texture's data
        index: usize,
    },
}

impl core::fmt::Display for OutlineTextureError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Rows { which, rows } => write!(f, "the {which} texture has {rows} rows"),
            Self::Length { which, len, want } => {
                write!(f, "the {which} texture has {len} values, its rows hold {want}")
            }
            Self::RowsNotFewest { which, rows, want } => {
                write!(f, "the {which} texture has {rows} rows, the text needs {want}")
            }
            Self::GlyphCount { count, capacity } => {
                write!(f, "{count} glyphs, the glyphs texture holds {capacity}")
            }
            Self::TotalAdvance(v) => write!(f, "the text's advance is {v}"),
            Self::GlyphField { glyph, value } => {
                write!(f, "glyph {glyph} holds {value} where a contour index or count goes")
            }
            Self::GlyphLayout { glyph, first, want } => {
                write!(f, "glyph {glyph} starts at contour {first}, the glyphs before it end at {want}")
            }
            Self::GlyphOutOfContours { glyph, end, capacity } => {
                write!(f, "glyph {glyph}'s contours end at {end}, the contours texture holds {capacity}")
            }
            Self::ContourLayout { contour, first, count, want } => write!(
                f,
                "contour {contour} starts at point {first} with {count} points, the contours before it end at {want}"
            ),
            Self::ContourOutOfPoints { contour, end, capacity } => {
                write!(f, "contour {contour}'s points end at {end}, the points texture holds {capacity}")
            }
            Self::NonFinite { which, index } => {
                write!(f, "value {index} of the {which} texture is not finite")
            }
            Self::Padding { which, index } => {
                write!(f, "value {index} of the {which} texture is past the text and not 0")
            }
        }
    }
}

impl core::error::Error for OutlineTextureError {}

/// The text's advance: finite and above 0 (the shaders divide by it)
fn check_total_advance(v: f32) -> Result<(), OutlineTextureError> {
    if v.is_finite() && v > 0.0 {
        Ok(())
    } else {
        Err(OutlineTextureError::TotalAdvance(v))
    }
}

/// A value the text uses, at `index` of `which`: finite
fn check_finite(which: TextureKind, index: usize, v: f32) -> Result<(), OutlineTextureError> {
    if v.is_finite() {
        Ok(())
    } else {
        Err(OutlineTextureError::NonFinite { which, index })
    }
}

/// The values a texture of `rows` rows holds, `channels` a texel
fn texture_values(
    which: TextureKind,
    rows: usize,
    channels: usize,
) -> Result<usize, OutlineTextureError> {
    if rows == 0 || rows > OUTLINE_TEXTURE_MAX_ROWS {
        return Err(OutlineTextureError::Rows { which, rows });
    }
    // rows <= 2048 bounds the product by 2048 x 2048 x 4, so a row count that would overflow it (usize::MAX)
    // is refused by the range above, before any multiplication
    Ok(rows * OUTLINE_TEXTURE_WIDTH * channels)
}

/// The one check of the textures' invariants: the parts are exactly what
/// [`MultiOutlineGlyphPayload::to_textures`] writes for some text (glyph by glyph in order, each glyph's
/// contours and each contour's points right after the ones before, the fewest rows, the rest 0), with a
/// finite advance above 0 and finite values
///
/// # Errors
/// The first [`OutlineTextureError`] found
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "glyph fields are checked whole and in 0..2^23 before the casts; counts are checked non-negative"
)]
pub fn check_texture_parts(p: &OutlineTextureParts) -> Result<(), OutlineTextureError> {
    use OutlineTextureError as E;
    let w = OUTLINE_TEXTURE_WIDTH;
    let wants = [
        (TextureKind::Points, p.points_rows, 4, p.points.len()),
        (TextureKind::Contours, p.contours_rows, 2, p.contours.len()),
        (TextureKind::Glyphs, p.glyphs_rows, 4, p.glyphs.len()),
    ];
    for (which, rows, channels, len) in wants {
        let want = texture_values(which, rows, channels)?;
        if len != want {
            return Err(E::Length { which, len, want });
        }
    }
    let glyph_capacity = p.glyphs_rows * w;
    if p.glyph_count == 0 || p.glyph_count > glyph_capacity {
        return Err(E::GlyphCount {
            count: p.glyph_count,
            capacity: glyph_capacity,
        });
    }
    check_total_advance(p.total_advance)?;
    // 2^23: the largest whole number range exact in f32
    const EXACT: f32 = 8_388_608.0;
    // a whole number in 0..2^23 with the sign bit clear: to_textures writes +0.0, never -0.0
    let whole = |v: f32| {
        v.is_finite() && v.is_sign_positive() && (0.0..EXACT).contains(&v) && (v as u32) as f32 == v
    };
    let contour_capacity = p.contours_rows * w;
    let mut contours = 0usize;
    for g in 0..p.glyph_count {
        let t = &p.glyphs[g * 4..g * 4 + 4];
        for (k, &v) in t[..2].iter().enumerate() {
            check_finite(TextureKind::Glyphs, g * 4 + k, v)?;
        }
        for v in [t[2], t[3]] {
            if !whole(v) {
                return Err(E::GlyphField { glyph: g, value: v });
            }
        }
        if t[2] as usize != contours {
            return Err(E::GlyphLayout {
                glyph: g,
                first: t[2],
                want: contours,
            });
        }
        let end = contours as u64 + t[3] as u64;
        if end > contour_capacity as u64 {
            return Err(E::GlyphOutOfContours {
                glyph: g,
                end,
                capacity: contour_capacity,
            });
        }
        contours = end as usize;
    }
    let point_capacity = p.points_rows * w * 2;
    let mut points = 0u64;
    for c in 0..contours {
        let (first, count) = (p.contours[c * 2], p.contours[c * 2 + 1]);
        if count < 0 || i64::from(first) != points as i64 {
            return Err(E::ContourLayout {
                contour: c,
                first,
                count,
                want: points,
            });
        }
        let end = points + count as u64;
        if end > point_capacity as u64 {
            return Err(E::ContourOutOfPoints {
                contour: c,
                end,
                capacity: point_capacity,
            });
        }
        points = end;
    }
    let points = points as usize;
    for (k, &v) in p.points[..points * 2].iter().enumerate() {
        check_finite(TextureKind::Points, k, v)?;
    }
    let fewest = [
        (
            TextureKind::Points,
            p.points_rows,
            points.div_ceil(2 * w).max(1),
        ),
        (
            TextureKind::Contours,
            p.contours_rows,
            contours.div_ceil(w).max(1),
        ),
        (
            TextureKind::Glyphs,
            p.glyphs_rows,
            p.glyph_count.div_ceil(w).max(1),
        ),
    ];
    for (which, rows, want) in fewest {
        if rows != want {
            return Err(E::RowsNotFewest { which, rows, want });
        }
    }
    for (which, data, used) in [
        (TextureKind::Points, &p.points, points * 2),
        (TextureKind::Glyphs, &p.glyphs, p.glyph_count * 4),
    ] {
        if let Some(k) = data[used..].iter().position(|v| v.to_bits() != 0) {
            return Err(E::Padding {
                which,
                index: used + k,
            });
        }
    }
    if let Some(k) = p.contours[contours * 2..].iter().position(|&v| v != 0) {
        return Err(E::Padding {
            which: TextureKind::Contours,
            index: contours * 2 + k,
        });
    }
    Ok(())
}

impl OutlineTextures {
    /// The textures' parts, moved out (nothing is copied)
    #[must_use]
    pub fn into_parts(self) -> OutlineTextureParts {
        OutlineTextureParts {
            points: self.points,
            contours: self.contours,
            glyphs: self.glyphs,
            points_rows: self.points_rows,
            contours_rows: self.contours_rows,
            glyphs_rows: self.glyphs_rows,
            total_advance: self.total_advance,
            glyph_count: self.glyph_count,
        }
    }

    /// The textures from their parts, moved in (nothing is copied) once [`check_texture_parts`] passes
    ///
    /// # Errors
    /// The first [`OutlineTextureError`] the check finds
    pub fn from_parts(parts: OutlineTextureParts) -> Result<Self, OutlineTextureError> {
        check_texture_parts(&parts)?;
        Ok(Self {
            points: parts.points,
            contours: parts.contours,
            glyphs: parts.glyphs,
            points_rows: parts.points_rows,
            contours_rows: parts.contours_rows,
            glyphs_rows: parts.glyphs_rows,
            total_advance: parts.total_advance,
            glyph_count: parts.glyph_count,
        })
    }
}

/// The outline evaluation of [`MULTI_OUTLINE_FRAG_GLSL`] on the CPU, reading the textures by the shader's
/// own index arithmetic: what the shader computes for a point of a glyph's box, so a drawing of the shader
/// can be checked against a pack-independent reference ([`rasterize`]) without a GPU
pub mod texture_reference {
    use super::{OutlineTextures, OUTLINE_TEXTURE_WIDTH};
    use crate::law_float::{law_clamp_f32, law_min_f32};

    fn texel_f(data: &[f32], channels: usize, index: usize) -> &[f32] {
        // texel (index % W, index / W) of a W-wide texture stored row after row
        let (x, y) = (index % OUTLINE_TEXTURE_WIDTH, index / OUTLINE_TEXTURE_WIDTH);
        let at = (y * OUTLINE_TEXTURE_WIDTH + x) * channels;
        &data[at..at + channels]
    }

    /// Point `i` of the text (the shader's `outlinePoint`)
    #[must_use]
    pub fn point(tex: &OutlineTextures, i: usize) -> [f32; 2] {
        let t = texel_f(&tex.points, 4, i / 2);
        if i.is_multiple_of(2) {
            [t[0], t[1]]
        } else {
            [t[2], t[3]]
        }
    }

    /// Contour `c` of the text as (first point, point count) (the shader's `outlineContour`)
    #[must_use]
    #[allow(clippy::cast_sign_loss, reason = "the pack writes non-negative values")]
    pub fn contour(tex: &OutlineTextures, c: usize) -> (usize, usize) {
        let (x, y) = (c % OUTLINE_TEXTURE_WIDTH, c / OUTLINE_TEXTURE_WIDTH);
        let at = (y * OUTLINE_TEXTURE_WIDTH + x) * 2;
        (tex.contours[at] as usize, tex.contours[at + 1] as usize)
    }

    /// Glyph `g` as (advance, x offset, first contour, contour count) (the shader's `outlineGlyph`)
    #[must_use]
    pub fn glyph(tex: &OutlineTextures, g: usize) -> [f32; 4] {
        let t = texel_f(&tex.glyphs, 4, g);
        [t[0], t[1], t[2], t[3]]
    }

    fn segment_distance(p: [f32; 2], a: [f32; 2], b: [f32; 2]) -> f32 {
        let (bx, by) = (b[0] - a[0], b[1] - a[1]);
        let (px, py) = (p[0] - a[0], p[1] - a[1]);
        let len2 = bx * bx + by * by;
        if len2 < 1e-12 {
            return alice_det_math::ops::sqrt(px * px + py * py);
        }
        let t = law_clamp_f32((px * bx + py * by) / len2, 0.0, 1.0);
        let (dx, dy) = (px - bx * t, py - by * t);
        alice_det_math::ops::sqrt(dx * dx + dy * dy)
    }

    fn cross(a: [f32; 2], b: [f32; 2]) -> f32 {
        a[0] * b[1] - a[1] * b[0]
    }

    /// The signed distance the fragment shader computes at glyph-box point `p` of glyph `g`: the nearest
    /// segment of the glyph's contours, negative where the nonzero winding number is not 0 (contours of
    /// fewer than 3 points are skipped, as in the shader)
    #[must_use]
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "the counts are integers below 2^23 written by the pack, exact in f32"
    )]
    pub fn signed_distance(tex: &OutlineTextures, g: usize, p: [f32; 2]) -> f32 {
        let meta = glyph(tex, g);
        let (first_contour, contours) = (meta[2] as usize, meta[3] as usize);
        let mut winding = 0i32;
        let mut nearest = 1e10f32;
        for c in first_contour..first_contour + contours {
            let (start, count) = contour(tex, c);
            if count < 3 {
                continue;
            }
            let first = point(tex, start);
            let mut prev = first;
            for i in 1..=count {
                let curr = if i == count {
                    first
                } else {
                    point(tex, start + i)
                };
                let edge = [curr[0] - prev[0], curr[1] - prev[1]];
                let rel = [p[0] - prev[0], p[1] - prev[1]];
                if prev[1] <= p[1] {
                    if curr[1] > p[1] && cross(edge, rel) > 0.0 {
                        winding += 1;
                    }
                } else if curr[1] <= p[1] && cross(edge, rel) < 0.0 {
                    winding -= 1;
                }
                nearest = law_min_f32(nearest, segment_distance(p, prev, curr));
                prev = curr;
            }
        }
        if winding != 0 {
            -nearest
        } else {
            nearest
        }
    }
}

/// Text (複数文字) を outline `MultiOutlineGlyphPayload` に pack。
///
/// `provider` は char ごとに outline を返す callback (synthetic sample や
/// outline provider 経由の BIZ UDPGothic data 等、L0 は data 非依存)。
///
/// A char the provider gives no outline for is left out (the caller counts what is missing).
///
/// # Errors
/// [`OutlinePackError::NoGlyph`] when no char of the text has an outline; a text past the outline textures
/// ([`OUTLINE_TEXTURE_MAX_POINTS`] / [`OUTLINE_TEXTURE_MAX_CONTOURS`] / [`OUTLINE_TEXTURE_MAX_GLYPHS`]) as
/// [`OutlinePackError::TextureFull`] (nothing is cut; a glyph has no limit of its own); a space (no contours)
/// is placed and draws nothing
pub fn pack_outline_string(
    text: &str,
    provider: impl Fn(char) -> Option<OutlineGlyph>,
) -> Result<MultiOutlineGlyphPayload, OutlinePackError> {
    let mut glyphs = Vec::new();
    let mut layout = Vec::new();
    let mut cursor = 0.0f32;
    for ch in text.chars() {
        if let Some(outline) = provider(ch) {
            let advance = outline.advance;
            layout.push(OutlineGlyphLayout {
                x_offset: cursor,
                advance,
            });
            cursor += advance;
            glyphs.push(outline);
        }
    }
    MultiOutlineGlyphPayload::new(glyphs, layout, cursor)
}

#[cfg(test)]
mod tests {
    use super::*;
    extern crate alloc;
    use alloc::vec;

    fn sample_three() -> OutlineGlyph {
        // 三 = 3 horizontal rectangles (synthetic sample、not BIZ UDPGothic)。
        OutlineGlyph {
            codepoint: '三',
            contours: vec![
                vec![[0.15, 0.75], [0.85, 0.75], [0.85, 0.85], [0.15, 0.85]],
                vec![[0.20, 0.45], [0.80, 0.45], [0.80, 0.55], [0.20, 0.55]],
                vec![[0.10, 0.15], [0.90, 0.15], [0.90, 0.25], [0.10, 0.25]],
            ],
            advance: 1.0,
        }
    }

    #[test]
    fn ubo_size_constant_is_2320_bytes() {
        // v0.6.7: MAX_CONTOURS 12→16 で CONTOURS_AREA 192→256 → total 2,256→2,320
        assert_eq!(OUTLINE_UBO_SIZE, 2_320);
        assert_eq!(OUTLINE_POINTS_AREA_SIZE, 2_048);
        assert_eq!(OUTLINE_CONTOURS_AREA_SIZE, 256);
    }

    #[test]
    fn ubo_fits_in_16kb_webgl2_min_spec() {
        const _: () = assert!(
            OUTLINE_UBO_SIZE <= 16 * 1024,
            "OUTLINE_UBO_SIZE > 16 KB WebGL2 min"
        );
    }

    #[test]
    fn outline_glyph_total_points_and_contour_count() {
        let three = sample_three();
        assert_eq!(three.total_points(), 12);
        assert_eq!(three.contour_count(), 3);
    }

    #[test]
    fn outline_glyph_bounding_box() {
        let three = sample_three();
        let bb = three.bounding_box();
        assert_eq!(bb, [0.10, 0.15, 0.90, 0.85]);
    }

    #[test]
    fn pack_outline_synthetic_three_succeeds() {
        let three = sample_three();
        let payload = pack_outline_for_shader(&three).unwrap();
        assert_eq!(payload.total_points(), 12);
        assert_eq!(payload.contour_count(), 3);
        assert_eq!(payload.payload_bytes(), OUTLINE_UBO_SIZE);
    }

    #[test]
    fn pack_outline_empty_returns_none() {
        let empty = OutlineGlyph {
            codepoint: '?',
            contours: vec![],
            advance: 1.0,
        };
        assert_eq!(
            pack_outline_for_shader(&empty),
            Err(OutlinePackError::Empty)
        );
    }

    #[test]
    fn pack_outline_too_few_points_returns_none() {
        let tiny = OutlineGlyph {
            codepoint: '?',
            contours: vec![vec![[0.0, 0.0], [1.0, 0.0]]], // 2 points < 3
            advance: 1.0,
        };
        assert_eq!(pack_outline_for_shader(&tiny), Err(OutlinePackError::Empty));
    }

    #[test]
    fn std140_bytes_size_is_fixed_2320() {
        // v0.6.7: MAX_CONTOURS 12→16 で total 2,256 → 2,320
        let payload = pack_outline_for_shader(&sample_three()).unwrap();
        let bytes = payload.to_std140_bytes();
        assert_eq!(bytes.len(), OUTLINE_UBO_SIZE);
        assert_eq!(bytes.len(), 2_320);
    }

    #[test]
    fn std140_first_point_bit_exact() {
        // 三 の最初の point (contour 0 point 0) = (0.15, 0.75)、offset 0..8。
        let payload = pack_outline_for_shader(&sample_three()).unwrap();
        let bytes = payload.to_std140_bytes();
        assert_eq!(&bytes[0..4], &0.15f32.to_le_bytes());
        assert_eq!(&bytes[4..8], &0.75f32.to_le_bytes());
        // 2 point per vec4: 次 point (contour 0 point 1) = (0.85, 0.75) at offset 8..16
        assert_eq!(&bytes[8..12], &0.85f32.to_le_bytes());
        assert_eq!(&bytes[12..16], &0.75f32.to_le_bytes());
    }

    #[test]
    fn std140_contour_info_encodes_start_and_count() {
        // 三: contour 0 = 4 pt (start=0), contour 1 = 4 pt (start=4), contour 2 = 4 pt (start=8)。
        let payload = pack_outline_for_shader(&sample_three()).unwrap();
        let bytes = payload.to_std140_bytes();
        // Contour info area: offset 2048..
        // Contour 0: (0, 4, 0, 0)
        assert_eq!(&bytes[2048..2052], &0.0f32.to_le_bytes());
        assert_eq!(&bytes[2052..2056], &4.0f32.to_le_bytes());
        // Contour 1: (4, 4, 0, 0)
        assert_eq!(&bytes[2064..2068], &4.0f32.to_le_bytes());
        assert_eq!(&bytes[2068..2072], &4.0f32.to_le_bytes());
        // Contour 2: (8, 4, 0, 0)
        assert_eq!(&bytes[2080..2084], &8.0f32.to_le_bytes());
        assert_eq!(&bytes[2084..2088], &4.0f32.to_le_bytes());
    }

    #[test]
    fn std140_meta_encodes_contour_count_total_points_advance() {
        // v0.6.7: uOutlineMeta at offset 2304..2320 (was 2240..2256)
        let payload = pack_outline_for_shader(&sample_three()).unwrap();
        let bytes = payload.to_std140_bytes();
        assert_eq!(&bytes[2304..2308], &3.0f32.to_le_bytes()); // contour_count
        assert_eq!(&bytes[2308..2312], &12.0f32.to_le_bytes()); // total_points
        assert_eq!(&bytes[2312..2316], &1.0f32.to_le_bytes()); // advance
        assert_eq!(&bytes[2316..2320], &0.0f32.to_le_bytes()); // padding
    }

    // ------------------------------------------------------------------------
    // v0.6.1 (S6.3.3 Multi-outline) tests
    // ------------------------------------------------------------------------

    fn sample_ten() -> OutlineGlyph {
        OutlineGlyph {
            codepoint: '十',
            contours: vec![
                vec![[0.10, 0.45], [0.90, 0.45], [0.90, 0.55], [0.10, 0.55]],
                vec![[0.45, 0.10], [0.55, 0.10], [0.55, 0.90], [0.45, 0.90]],
            ],
            advance: 1.0,
        }
    }

    #[test]
    fn pack_outline_string_empty_text_returns_none() {
        let provider = |_: char| None::<OutlineGlyph>;
        assert_eq!(
            pack_outline_string("", provider),
            Err(OutlinePackError::NoGlyph)
        );
    }

    #[test]
    fn pack_outline_string_layout_is_cumulative() {
        let three = sample_three();
        let ten = sample_ten();
        let provider = move |c: char| match c {
            '三' => Some(three.clone()),
            '十' => Some(ten.clone()),
            _ => None,
        };
        let text = pack_outline_string("三十三", provider).unwrap();
        assert_eq!(text.glyph_count(), 3);
        assert_eq!(text.layout[0].x_offset, 0.0);
        assert_eq!(text.layout[1].x_offset, 1.0);
        assert_eq!(text.layout[2].x_offset, 2.0);
        assert!((text.total_advance - 3.0).abs() < 1e-6);
    }

    /// oracle: the layout stated on [`OutlineTextures`], written out by hand for 三 (3 contours of 4
    /// points) then 十 (2 contours of 4 points): points in text order 2 a texel, contours as (first point
    /// text-global, count), glyphs as (advance, x offset, first contour, contour count)
    #[test]
    fn the_textures_hold_the_text_in_the_stated_layout() {
        let three = sample_three();
        let ten = sample_ten();
        let text = pack_outline_string("三十", |c| match c {
            '三' => Some(three.clone()),
            '十' => Some(ten.clone()),
            _ => None,
        })
        .unwrap();
        let tex = text.to_textures();
        assert_eq!(
            (tex.points_rows(), tex.contours_rows(), tex.glyphs_rows()),
            (1, 1, 1)
        );
        let flat: Vec<[f32; 2]> = three
            .contours
            .iter()
            .chain(&ten.contours)
            .flatten()
            .copied()
            .collect();
        assert_eq!(flat.len(), 20);
        for (i, p) in flat.iter().enumerate() {
            assert_eq!(&tex.points()[2 * i..2 * i + 2], p, "point {i}");
        }
        assert!(tex.points()[40..].iter().all(|&x| x == 0.0));
        assert_eq!(&tex.contours()[..10], &[0, 4, 4, 4, 8, 4, 12, 4, 16, 4]);
        assert_eq!(
            &tex.glyphs()[..8],
            &[1.0, 0.0, 0.0, 3.0, 1.0, 1.0, 3.0, 2.0]
        );
        assert_eq!(tex.total_advance(), 2.0);
        assert_eq!(tex.glyph_count(), 2);
        assert_eq!(tex.byte_len(), 4 * OUTLINE_TEXTURE_WIDTH * (4 + 2 + 4));
    }

    /// the shaders read the textures the pack writes: the same width, highp samplers in every stage (the
    /// vertex stage's sampler2D defaults to lowp in GLSL ES 3.00), texelFetch only, and no uniform block
    /// left from the per-glyph layout (the lattice shaders read the same textures)
    #[test]
    fn shipped_shader_text_matches_the_texture_layout() {
        for src in [
            MULTI_OUTLINE_VERT_GLSL,
            MULTI_OUTLINE_FRAG_GLSL,
            lattice::LATTICE_OUTLINE_VERT_GLSL,
            lattice::LATTICE_OUTLINE_FRAG_GLSL,
        ] {
            assert!(src.starts_with("#version 300 es"));
            assert!(src.contains(&alloc::format!(
                "const int OUTLINE_WIDTH = {OUTLINE_TEXTURE_WIDTH};"
            )));
            assert!(src.contains("uniform highp sampler2D uOutlineGlyphs;"));
            assert!(src.contains("uniform float uTotalAdvance;"));
            assert!(src.contains("precision highp int;"));
            for gone in [
                "MultiOutlineBlock",
                "MAX_POINTS_PER_GLYPH",
                "MAX_CONTOURS_PER_GLYPH",
                "texture(",
            ] {
                assert!(!src.contains(gone), "{gone}");
            }
        }
        for src in [MULTI_OUTLINE_FRAG_GLSL, lattice::LATTICE_OUTLINE_FRAG_GLSL] {
            assert!(src.contains("uniform highp sampler2D uOutlinePoints;"));
            assert!(src.contains("uniform highp isampler2D uOutlineContours;"));
        }
        assert!(MULTI_OUTLINE_VERT_GLSL.contains("gl_InstanceID"));
        assert!(MULTI_OUTLINE_FRAG_GLSL.contains("smoothstep(-uAntiAlias, uAntiAlias, sd)"));
        // the glyph point comes from the pixel's centre, not from the interpolated quad coordinate
        // (interpolation from snapped corners moved the anti-aliased edges by up to 11/255 where a glyph's
        // box falls between pixels)
        assert!(MULTI_OUTLINE_FRAG_GLSL.contains("gl_FragCoord.xy - uViewOrigin"));
        assert!(!MULTI_OUTLINE_FRAG_GLSL.contains("vec2 p = vUV"));
        assert!(MULTI_OUTLINE_FRAG_GLSL.contains("discard"));
    }

    /// a glyph of `contours` square contours of `per` points each (a small ring per contour, side by side)
    fn ring_glyph(ch: char, contours: usize, per: usize) -> OutlineGlyph {
        #[allow(clippy::cast_precision_loss)]
        let contours = (0..contours)
            .map(|c| {
                let x0 = 0.01 + 0.03 * (c % 30) as f32;
                (0..per)
                    .map(|k| {
                        let a = core::f32::consts::TAU * k as f32 / per as f32;
                        [x0 + 0.01 * a.cos(), 0.5 + 0.01 * a.sin()]
                    })
                    .collect()
            })
            .collect();
        OutlineGlyph {
            codepoint: ch,
            contours,
            advance: 1.0,
        }
    }

    /// a glyph past the old per-glyph block (384 points, 24 contours) is packed whole: its last point and
    /// its last contour are in the textures where the layout puts them
    #[test]
    fn a_glyph_past_the_old_block_is_packed_whole() {
        let big = ring_glyph('☃', 26, 60); // 1560 points, 26 contours
        let tex = pack_outline_string("☃", |_| Some(big.clone()))
            .expect("packs")
            .to_textures();
        let last = big.contours[25][59];
        assert_eq!(&tex.points()[2 * 1559..2 * 1560], &last);
        assert_eq!(&tex.contours()[2 * 25..2 * 26], &[25 * 60, 60]);
        assert_eq!(&tex.glyphs()[..4], &[1.0, 0.0, 0.0, 26.0]);
    }

    /// a payload is made only with one layout entry per glyph
    #[test]
    fn a_payload_needs_one_layout_entry_per_glyph() {
        let g = sample_three();
        assert_eq!(
            MultiOutlineGlyphPayload::new(
                vec![g.clone(), g],
                vec![OutlineGlyphLayout {
                    x_offset: 0.0,
                    advance: 1.0
                }],
                2.0
            ),
            Err(OutlinePackError::LayoutLength {
                glyphs: 2,
                layout: 1
            })
        );
        assert_eq!(
            MultiOutlineGlyphPayload::new(Vec::new(), Vec::new(), 0.0),
            Err(OutlinePackError::NoGlyph)
        );
    }

    /// the single-glyph payload refuses a glyph past its own contour block (16): a glyph of 17 contours would
    /// underflow the padding of to_std140_bytes if it were let through
    #[test]
    fn the_single_glyph_payload_refuses_contours_past_its_block() {
        let g = ring_glyph('疊', OUTLINE_MAX_CONTOURS + 1, 4);
        assert_eq!(
            pack_outline_for_shader(&g),
            Err(OutlinePackError::TooManyContours {
                ch: '疊',
                contours: OUTLINE_MAX_CONTOURS + 1,
                max: OUTLINE_MAX_CONTOURS,
            })
        );
        let at = ring_glyph('疊', OUTLINE_MAX_CONTOURS, 4);
        assert_eq!(
            pack_outline_for_shader(&at).map(|p| p.to_std140_bytes().len()),
            Ok(OUTLINE_UBO_SIZE)
        );
    }

    /// a text with a space packs: the space (no contours) advances and draws nothing (0.9.0 first refused it as
    /// Empty, which broke every paragraph with a space); its glyph texel holds 0 contours
    #[test]
    fn a_text_with_a_space_packs() {
        let three = sample_three();
        let space = OutlineGlyph {
            codepoint: ' ',
            contours: vec![],
            advance: 0.25,
        };
        let text = pack_outline_string("三 三", |c| {
            if c == ' ' {
                Some(space.clone())
            } else {
                Some(three.clone())
            }
        })
        .expect("a space packs");
        assert_eq!(text.glyph_count(), 3);
        assert_eq!(text.glyphs()[1].contour_count(), 0);
        assert!((text.total_advance() - 2.25).abs() < 1e-6);
        let tex = text.to_textures();
        assert_eq!(&tex.glyphs()[4..8], &[0.25, 1.0, 3.0, 0.0]);
        assert_eq!(&tex.glyphs()[8..12], &[1.0, 1.25, 3.0, 3.0]);
    }
}
