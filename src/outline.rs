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
pub mod curves;
pub mod lattice;
mod raster;
#[cfg(feature = "sfnt")]
pub mod sfnt;
pub mod union;
mod union_check;
pub use raster::{
    rasterize, RasterizeError, RASTER_MAX_CONTOURS, RASTER_MAX_PIECES, RASTER_MAX_POINTS,
    TILE_EM_BOTTOM, TILE_EM_LEFT, TILE_EM_RIGHT, TILE_EM_TOP,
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
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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
    /// The layout does not hold one entry per glyph
    LayoutLength {
        /// glyphs
        glyphs: usize,
        /// layout entries
        layout: usize,
    },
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
            Self::LayoutLength { glyphs, layout } => {
                write!(f, "{glyphs} glyphs but {layout} layout entries")
            }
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
// S6.3.3 (v0.6.1) — Multi-outline instanced rendering (chunk 分割)
// ============================================================================

/// 1 chunk に pack できる最大 outline glyph 数 (WebGL2 16KB UBO min 内)。
///
/// v0.6.3: 6 → 4 に削減 (per-glyph point 数を 1.5 倍 256 → 384 にしたため、
/// UBO fit 維持)。BIZ UDPGothic 実測で 議/感/務/義/海 等 300-400 pt の
/// 複雑 kanji が 384 cap 内に収まり truncation artifact 解消。
pub const MULTI_OUTLINE_MAX_GLYPHS: usize = 4;

/// Multi-outline UBO の per-glyph 最大 point 数。
///
/// v0.6.3: 256 → 384 に拡張 (BIZ UDPGothic complex kanji 実測結果反映)。
/// 感 (371) / 議 (366) / 務 (355) / 義 (320) / 海 (299) が 384 cap 内に
/// 収まり、全 measured 常用 kanji が truncate なしで完全描画可能。
pub const MULTI_OUTLINE_MAX_POINTS_PER_GLYPH: usize = 384;

/// Multi-outline UBO の per-glyph 最大 contour 数。
///
/// v0.6.7: 12 → 16 に拡張 (護 = 13 contour が truncate されていた事案解消)。
/// 0.9.0: 16 → 24 (BIZ UDPGothic の常用・人名用を含む 3,680 字で 疊 20 / 鰻 19 / 鰹 17 / 鱗 17 が 16 を超え、
/// 超えた contour は描かれていなかった) UBO CONTOURS_AREA は 1,024 → 1,536B、total UBO は 13,904B
/// (WebGL2 の最小 16,384B 以内) shader は glyph の実際の contour 数で loop を抜けるので、普通の字の費用は変わらない
pub const MULTI_OUTLINE_MAX_CONTOURS_PER_GLYPH: usize = 24;

/// Multi-outline UBO 内 points area 総 byte 数。
///
/// v0.6.3: 4 glyph × 384 point × 8B (packed 2/vec4) = **12,288B**
/// (=6 × 256 と同一、glyph/point tradeoff で 総量は偶然一致)。
pub const MULTI_OUTLINE_POINTS_AREA_SIZE: usize =
    (MULTI_OUTLINE_MAX_GLYPHS * MULTI_OUTLINE_MAX_POINTS_PER_GLYPH / 2) * 16;

/// Multi-outline UBO 内 contour infos area (flat 4 × 24 vec4 = 96 vec4 = **1,536B**、0.9.0)。
pub const MULTI_OUTLINE_CONTOURS_AREA_SIZE: usize =
    MULTI_OUTLINE_MAX_GLYPHS * MULTI_OUTLINE_MAX_CONTOURS_PER_GLYPH * 16;

/// Multi-outline UBO 内 glyph metas area (4 vec4 = **64B**)。
pub const MULTI_OUTLINE_METAS_AREA_SIZE: usize = MULTI_OUTLINE_MAX_GLYPHS * 16;

/// Multi-outline UBO 総 byte 数 (fixed per chunk = **13,904B**、0.9.0)。
///
/// 0.9.0 layout (`shaders/analytical_multi_outline.frag.glsl` と bit-exact 一致):
/// - Offset 0..12,288: `vec4 uPoints[768]` (flat 4 glyph × 384 point packed 2/vec4)
/// - Offset 12,288..13,824: `vec4 uContourInfos[96]` (flat 4 × 24 contour info)
/// - Offset 13,824..13,888: `vec4 uGlyphMetas[4]` (advance, contour_count, x_offset, 0)
/// - Offset 13,888..13,904: `vec4 uTextMeta` (total_advance, chunk_glyph_count, 0, 0)
///
/// 13,904 / 16,384 (WebGL2 min UBO) = 84.9% 使用、safe headroom 2,480B。
pub const MULTI_OUTLINE_UBO_SIZE: usize = MULTI_OUTLINE_POINTS_AREA_SIZE
    + MULTI_OUTLINE_CONTOURS_AREA_SIZE
    + MULTI_OUTLINE_METAS_AREA_SIZE
    + 16;

/// The vertex shader (GLSL ES 3.00, WebGL2) that reads [`MultiOutlineGlyphPayload::to_std140_ubo_chunks`]:
/// one instance per glyph, the text's em box fitted into the canvas with its aspect kept, each quad grown
/// by a pixel so the fragment shader sees every pixel of the glyph's box
///
/// Uniforms: the `MultiOutlineBlock` block, `uCanvasSize` (pixels) and `uYPadding` (em above and
/// below the baseline box); attribute `aQuadPos` (the unit quad, -1..1)
pub const MULTI_OUTLINE_VERT_GLSL: &str =
    include_str!("../shaders/analytical_multi_outline.vert.glsl");

/// The fragment shader (GLSL ES 3.00, WebGL2) paired with [`MULTI_OUTLINE_VERT_GLSL`]: the glyph point
/// of each pixel is computed from its centre (`gl_FragCoord` less `uViewOrigin`, the viewport's lower
/// left; uniforms `uCanvasSize` and `uYPadding` as for the vertex shader), outside the glyph's box the
/// pixel is discarded; the nonzero
/// winding of the glyph's contours for inside, the nearest segment for the distance, and
/// `1 - smoothstep(-uAntiAlias, uAntiAlias, d)` for the coverage that mixes `uBgColor` to `uFgColor`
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

/// Multi-glyph outline text payload (v0.6.1 S6.3.3)。
///
/// Instanced rendering + chunk 分割で任意長 text 対応。1 chunk = 最大
/// [`MULTI_OUTLINE_MAX_GLYPHS`] (4) glyph、超過分は次 chunk へ。
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct MultiOutlineGlyphPayload {
    /// 各 glyph の outline (reading order、未登録 char は skip)、各 glyph は per-glyph block の上限以内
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
    /// does not hold one entry per glyph, and the first glyph past [`MULTI_OUTLINE_MAX_POINTS_PER_GLYPH`] /
    /// [`MULTI_OUTLINE_MAX_CONTOURS_PER_GLYPH`] as [`OutlinePackError`] (nothing is cut); a glyph without contours
    /// (a space) is placed and draws nothing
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
        for g in &glyphs {
            check_limits(
                g,
                MULTI_OUTLINE_MAX_POINTS_PER_GLYPH,
                MULTI_OUTLINE_MAX_CONTOURS_PER_GLYPH,
            )?;
        }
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

    /// Each glyph's placement (one entry per glyph)
    #[must_use]
    pub fn layout(&self) -> &[OutlineGlyphLayout] {
        &self.layout
    }

    /// The text's advance (em)
    #[must_use]
    pub fn total_advance(&self) -> f32 {
        self.total_advance
    }

    /// Glyph 数。
    #[must_use]
    pub fn glyph_count(&self) -> usize {
        self.glyphs.len()
    }

    /// Chunk 数 (`ceil(glyph_count / MULTI_OUTLINE_MAX_GLYPHS)`)。
    #[must_use]
    pub fn chunk_count(&self) -> usize {
        self.glyphs.len().div_ceil(MULTI_OUTLINE_MAX_GLYPHS)
    }

    /// std140 UBO chunks 生成 (each = 9,872 byte fixed)。
    ///
    /// Flat layout (`shaders/analytical_multi_outline.frag.glsl` と一致):
    /// - Section 1: 全 glyph の全 point (flat)
    /// - Section 2: 全 glyph の全 contour info (flat)
    /// - Section 3: per-glyph meta (advance, contour_count, x_offset, 0)
    /// - Section 4: uTextMeta (total_advance, chunk_glyph_count, 0, 0)
    #[must_use]
    pub fn to_std140_ubo_chunks(&self) -> Vec<Vec<u8>> {
        let n_chunks = self.chunk_count();
        let mut chunks = Vec::with_capacity(n_chunks);
        for chunk_idx in 0..n_chunks {
            let start = chunk_idx * MULTI_OUTLINE_MAX_GLYPHS;
            let end = (start + MULTI_OUTLINE_MAX_GLYPHS).min(self.glyphs.len());
            let chunk_glyph_count = end - start;
            let mut out = Vec::with_capacity(MULTI_OUTLINE_UBO_SIZE);

            // ---------- Section 1: points (8 glyph × 128 point、flat packed 2/vec4) ----------
            for i in start..end {
                write_glyph_points_padded(&mut out, &self.glyphs[i]);
            }
            // 未使用 glyph slot は zero-fill (128 point × 8B = 1024B / glyph)
            for _ in chunk_glyph_count..MULTI_OUTLINE_MAX_GLYPHS {
                out.extend_from_slice(&[0u8; MULTI_OUTLINE_MAX_POINTS_PER_GLYPH * 8]);
            }
            debug_assert_eq!(out.len(), MULTI_OUTLINE_POINTS_AREA_SIZE);

            // ---------- Section 2: contour infos (8 × 12 vec4、flat) ----------
            for i in start..end {
                write_glyph_contour_infos_padded(&mut out, &self.glyphs[i]);
            }
            for _ in chunk_glyph_count..MULTI_OUTLINE_MAX_GLYPHS {
                out.extend_from_slice(&[0u8; MULTI_OUTLINE_MAX_CONTOURS_PER_GLYPH * 16]);
            }
            debug_assert_eq!(
                out.len(),
                MULTI_OUTLINE_POINTS_AREA_SIZE + MULTI_OUTLINE_CONTOURS_AREA_SIZE
            );

            // ---------- Section 3: per-glyph meta (advance, contour_count, x_offset, 0) ----------
            for i in start..end {
                let glyph = &self.glyphs[i];
                let layout = self.layout[i];
                out.extend_from_slice(&layout.advance.to_le_bytes());
                #[allow(clippy::cast_precision_loss)]
                let contour_count_f = glyph.contour_count() as f32;
                out.extend_from_slice(&contour_count_f.to_le_bytes());
                out.extend_from_slice(&layout.x_offset.to_le_bytes());
                out.extend_from_slice(&0f32.to_le_bytes());
            }
            for _ in chunk_glyph_count..MULTI_OUTLINE_MAX_GLYPHS {
                out.extend_from_slice(&[0u8; 16]);
            }
            debug_assert_eq!(
                out.len(),
                MULTI_OUTLINE_POINTS_AREA_SIZE
                    + MULTI_OUTLINE_CONTOURS_AREA_SIZE
                    + MULTI_OUTLINE_METAS_AREA_SIZE
            );

            // ---------- Section 4: uTextMeta ----------
            out.extend_from_slice(&self.total_advance.to_le_bytes());
            #[allow(clippy::cast_precision_loss)]
            let count_f = chunk_glyph_count as f32;
            out.extend_from_slice(&count_f.to_le_bytes());
            out.extend_from_slice(&0f32.to_le_bytes());
            out.extend_from_slice(&0f32.to_le_bytes());

            debug_assert_eq!(out.len(), MULTI_OUTLINE_UBO_SIZE);
            chunks.push(out);
        }
        chunks
    }
}

/// Write per-glyph point section (padded to `MULTI_OUTLINE_MAX_POINTS_PER_GLYPH`、
/// 2 point/vec4 packed = 128 point × 8B = 1,024B)。
fn write_glyph_points_padded(out: &mut Vec<u8>, glyph: &OutlineGlyph) {
    // the payload's glyphs are within the block (MultiOutlineGlyphPayload::new), so every point is written
    let mut flat_points: Vec<[f32; 2]> = Vec::new();
    for contour in &glyph.contours {
        flat_points.extend_from_slice(contour);
    }
    while flat_points.len() < MULTI_OUTLINE_MAX_POINTS_PER_GLYPH {
        flat_points.push([0.0, 0.0]);
    }
    for chunk in flat_points.chunks(2) {
        out.extend_from_slice(&chunk[0][0].to_le_bytes());
        out.extend_from_slice(&chunk[0][1].to_le_bytes());
        out.extend_from_slice(&chunk[1][0].to_le_bytes());
        out.extend_from_slice(&chunk[1][1].to_le_bytes());
    }
}

/// Write per-glyph contour info section (padded to `MULTI_OUTLINE_MAX_CONTOURS_PER_GLYPH`
/// = 12 vec4 = 192B、per contour: start_f, count_f, 0, 0)。
fn write_glyph_contour_infos_padded(out: &mut Vec<u8>, glyph: &OutlineGlyph) {
    // within the block (MultiOutlineGlyphPayload::new): every contour is written whole
    let mut cursor = 0u32;
    let mut written = 0;
    for contour in &glyph.contours {
        #[allow(clippy::cast_precision_loss)]
        let start_f = cursor as f32;
        #[allow(clippy::cast_precision_loss)]
        let count_f = contour.len() as f32;
        out.extend_from_slice(&start_f.to_le_bytes());
        out.extend_from_slice(&count_f.to_le_bytes());
        out.extend_from_slice(&0f32.to_le_bytes());
        out.extend_from_slice(&0f32.to_le_bytes());
        #[allow(clippy::cast_possible_truncation)]
        let contour_u32 = contour.len() as u32;
        cursor += contour_u32;
        written += 1;
    }
    for _ in written..MULTI_OUTLINE_MAX_CONTOURS_PER_GLYPH {
        out.extend_from_slice(&[0u8; 16]);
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
/// [`OutlinePackError::NoGlyph`] when no char of the text has an outline; a glyph past the per-glyph block
/// ([`MULTI_OUTLINE_MAX_POINTS_PER_GLYPH`] / [`MULTI_OUTLINE_MAX_CONTOURS_PER_GLYPH`]) as [`OutlinePackError`]
/// (nothing is cut: fit such a glyph to the block first); a space (no contours) is placed and draws nothing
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
    fn multi_outline_ubo_size_is_fixed_13904_bytes() {
        // 0.9.0: 4 glyph × 384 pt × 8B + 4 × 24 × 16 + 4 × 16 + 16 = 13,904
        assert_eq!(MULTI_OUTLINE_UBO_SIZE, 12_288 + 1_536 + 64 + 16);
        assert_eq!(MULTI_OUTLINE_UBO_SIZE, 13_904);
    }

    #[test]
    fn multi_outline_ubo_fits_in_16kb_webgl2_min_spec() {
        const _: () = assert!(
            MULTI_OUTLINE_UBO_SIZE <= 16 * 1024,
            "MULTI_OUTLINE_UBO_SIZE > 16 KB webgl2 min"
        );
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
        assert_eq!(text.chunk_count(), 1);
        assert_eq!(text.layout[0].x_offset, 0.0);
        assert_eq!(text.layout[1].x_offset, 1.0);
        assert_eq!(text.layout[2].x_offset, 2.0);
        assert!((text.total_advance - 3.0).abs() < 1e-6);
    }

    #[test]
    fn multi_outline_ubo_chunk_size_is_fixed() {
        let three = sample_three();
        let provider = |_: char| Some(three.clone());
        let text = pack_outline_string("三三三", provider).unwrap();
        let chunks = text.to_std140_ubo_chunks();
        assert_eq!(chunks.len(), 1);
        assert_eq!(chunks[0].len(), MULTI_OUTLINE_UBO_SIZE);
    }

    #[test]
    fn multi_outline_5_glyphs_splits_to_2_chunks() {
        // v0.6.3: MAX_GLYPHS=4 → 5 chars で 4+1 split。
        let three = sample_three();
        let provider = |_: char| Some(three.clone());
        let text = pack_outline_string("三三三三三", provider).unwrap();
        assert_eq!(text.glyph_count(), 5);
        assert_eq!(text.chunk_count(), 2);
        let chunks = text.to_std140_ubo_chunks();
        assert_eq!(chunks.len(), 2);
        for c in &chunks {
            assert_eq!(c.len(), MULTI_OUTLINE_UBO_SIZE);
        }
    }

    #[test]
    fn multi_outline_4_glyphs_still_single_chunk() {
        // v0.6.3: MAX_GLYPHS=4 境界値、ちょうど 1 chunk 満載。
        let three = sample_three();
        let provider = |_: char| Some(three.clone());
        let text = pack_outline_string("三三三三", provider).unwrap();
        assert_eq!(text.glyph_count(), 4);
        assert_eq!(text.chunk_count(), 1);
    }

    #[test]
    fn multi_outline_first_glyph_points_bit_exact() {
        let three = sample_three();
        let provider = |_: char| Some(three.clone());
        let text = pack_outline_string("三", provider).unwrap();
        let chunk = &text.to_std140_ubo_chunks()[0];
        // First point of first glyph = (0.15, 0.75) at offset 0..8
        assert_eq!(&chunk[0..4], &0.15f32.to_le_bytes());
        assert_eq!(&chunk[4..8], &0.75f32.to_le_bytes());
    }

    #[test]
    fn multi_outline_per_glyph_meta_encodes_advance_contour_count_xoffset() {
        let three = sample_three();
        let ten = sample_ten();
        let provider = move |c: char| match c {
            '三' => Some(three.clone()),
            '十' => Some(ten.clone()),
            _ => None,
        };
        let text = pack_outline_string("三十", provider).unwrap();
        let chunk = &text.to_std140_ubo_chunks()[0];
        // 0.9.0: uGlyphMetas at offset 12,288 + 1,536 = 13,824
        let meta_area = MULTI_OUTLINE_POINTS_AREA_SIZE + MULTI_OUTLINE_CONTOURS_AREA_SIZE;
        assert_eq!(meta_area, 13_824);
        // Glyph 0 (三): advance=1.0, contour_count=3, x_offset=0.0
        assert_eq!(&chunk[meta_area..meta_area + 4], &1.0f32.to_le_bytes());
        assert_eq!(&chunk[meta_area + 4..meta_area + 8], &3.0f32.to_le_bytes());
        assert_eq!(&chunk[meta_area + 8..meta_area + 12], &0.0f32.to_le_bytes());
        // Glyph 1 (十): advance=1.0, contour_count=2, x_offset=1.0 (+16)
        assert_eq!(
            &chunk[meta_area + 16..meta_area + 20],
            &1.0f32.to_le_bytes()
        );
        assert_eq!(
            &chunk[meta_area + 20..meta_area + 24],
            &2.0f32.to_le_bytes()
        );
        assert_eq!(
            &chunk[meta_area + 24..meta_area + 28],
            &1.0f32.to_le_bytes()
        );
    }

    #[test]
    fn multi_outline_utext_meta_encodes_total_advance_and_glyph_count() {
        let three = sample_three();
        let provider = |_: char| Some(three.clone());
        let text = pack_outline_string("三三三", provider).unwrap();
        let chunk = &text.to_std140_ubo_chunks()[0];
        let tm = MULTI_OUTLINE_POINTS_AREA_SIZE
            + MULTI_OUTLINE_CONTOURS_AREA_SIZE
            + MULTI_OUTLINE_METAS_AREA_SIZE;
        assert_eq!(tm, 13_888);
        assert_eq!(&chunk[tm..tm + 4], &3.0f32.to_le_bytes()); // total_advance
        assert_eq!(&chunk[tm + 4..tm + 8], &3.0f32.to_le_bytes()); // chunk_glyph_count
    }

    #[test]
    fn shipped_shader_text_matches_the_ubo_layout() {
        // the lattice shaders read the same block, so their sizes are the same constants (a lattice const left
        // behind would size the block differently from the bytes)
        for src in [
            MULTI_OUTLINE_VERT_GLSL,
            MULTI_OUTLINE_FRAG_GLSL,
            lattice::LATTICE_OUTLINE_VERT_GLSL,
            lattice::LATTICE_OUTLINE_FRAG_GLSL,
        ] {
            assert!(src.starts_with("#version 300 es"));
            assert!(src.contains("layout(std140) uniform MultiOutlineBlock"));
            assert!(src.contains(&alloc::format!(
                "const int MAX_GLYPHS = {MULTI_OUTLINE_MAX_GLYPHS};"
            )));
            assert!(src.contains(&alloc::format!(
                "const int MAX_POINTS_PER_GLYPH = {MULTI_OUTLINE_MAX_POINTS_PER_GLYPH};"
            )));
            assert!(src.contains(&alloc::format!(
                "const int MAX_CONTOURS_PER_GLYPH = {MULTI_OUTLINE_MAX_CONTOURS_PER_GLYPH};"
            )));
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

    /// a glyph past the per-glyph points is refused with its count, never cut (before 0.9.0 the points past
    /// 384 were dropped and the glyph drawn with strokes missing)
    #[test]
    fn a_glyph_past_the_points_is_refused_not_cut() {
        let over = ring_glyph('機', 4, 97); // 388 points
        assert_eq!(
            pack_outline_string("機", |_| Some(over.clone())),
            Err(OutlinePackError::TooManyPoints {
                ch: '機',
                points: 388,
                max: MULTI_OUTLINE_MAX_POINTS_PER_GLYPH,
            })
        );
        // the same in the single-glyph payload, against its own block
        let single_over = ring_glyph('機', 2, OUTLINE_MAX_POINTS / 2 + 1);
        assert!(matches!(
            pack_outline_for_shader(&single_over),
            Err(OutlinePackError::TooManyPoints { ch: '機', .. })
        ));
    }

    /// 24 contours a glyph pack whole (疊 has 20); the 25th is refused
    #[test]
    fn twenty_four_contours_pack_and_twenty_five_are_refused() {
        let at = ring_glyph('疊', MULTI_OUTLINE_MAX_CONTOURS_PER_GLYPH, 8);
        let text = pack_outline_string("疊", |_| Some(at.clone())).expect("24 contours fit");
        let chunk = &text.to_std140_ubo_chunks()[0];
        assert_eq!(chunk.len(), MULTI_OUTLINE_UBO_SIZE);
        // every contour is written: the last one starts at 23 x 8 and holds 8 points
        let last = MULTI_OUTLINE_POINTS_AREA_SIZE + 16 * (MULTI_OUTLINE_MAX_CONTOURS_PER_GLYPH - 1);
        assert_eq!(&chunk[last..last + 4], &(8.0f32 * 23.0).to_le_bytes());
        assert_eq!(&chunk[last + 4..last + 8], &8.0f32.to_le_bytes());
        let meta = MULTI_OUTLINE_POINTS_AREA_SIZE + MULTI_OUTLINE_CONTOURS_AREA_SIZE;
        assert_eq!(&chunk[meta + 4..meta + 8], &24.0f32.to_le_bytes());
        let over = ring_glyph('疊', MULTI_OUTLINE_MAX_CONTOURS_PER_GLYPH + 1, 8);
        assert_eq!(
            pack_outline_string("疊", |_| Some(over.clone())),
            Err(OutlinePackError::TooManyContours {
                ch: '疊',
                contours: 25,
                max: MULTI_OUTLINE_MAX_CONTOURS_PER_GLYPH,
            })
        );
    }

    /// a glyph at exactly the block's points is written whole: its last point is in the chunk
    #[test]
    fn a_glyph_at_the_points_is_written_whole() {
        let full = ring_glyph('満', 3, MULTI_OUTLINE_MAX_POINTS_PER_GLYPH / 3);
        assert_eq!(full.total_points(), MULTI_OUTLINE_MAX_POINTS_PER_GLYPH);
        let text = pack_outline_string("満", |_| Some(full.clone())).expect("fits");
        let chunk = &text.to_std140_ubo_chunks()[0];
        let last = full.contours[2][full.contours[2].len() - 1];
        let at = (MULTI_OUTLINE_MAX_POINTS_PER_GLYPH - 1) * 8;
        assert_eq!(&chunk[at..at + 4], &last[0].to_le_bytes());
        assert_eq!(&chunk[at + 4..at + 8], &last[1].to_le_bytes());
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

    /// the single-glyph payload refuses a glyph past its own contour block (16), never the multi block's (24): a
    /// glyph of 17 contours would underflow the padding of to_std140_bytes if it were let through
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
    /// Empty, which broke every paragraph with a space)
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
        let chunk = &text.to_std140_ubo_chunks()[0];
        let meta = MULTI_OUTLINE_POINTS_AREA_SIZE + MULTI_OUTLINE_CONTOURS_AREA_SIZE;
        assert_eq!(&chunk[meta + 16 + 4..meta + 16 + 8], &0.0f32.to_le_bytes());
    }
}
