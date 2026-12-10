#version 300 es
// ALICE-Font S6.3.3 v0.6.7 — instanced multi-outline fragment shader
//
// vGlyphIdx (flat varying from vertex) で glyph 特定、flat UBO index で
// per-glyph の point / contour 情報を参照、winding number test で
// per-pixel inside/outside 判定。
//
// v0.6.7: MAX_CONTOURS_PER_GLYPH 12 → 16 (護 = 13 contours)。
// 0.9.0: 16 → 24 (疊 20 / 鰻 19 / 鰹 17 / 鱗 17、常用・人名用を含む 3,680 字の実測) 上限を超える glyph は
// Rust 側の pack が Err にし、切って詰めることはない
// The loop below stops at the glyph's own contour count, so a glyph with few contours costs what it did.
//
// UBO layout (Rust `MultiOutlineGlyphPayload::to_std140_ubo_chunks` と一致):
//   - uPoints[768]: 4 glyph × 384 point / 2 per vec4 = flat packed
//   - uContourInfos[96]: 4 × 24 vec4 = per-contour (start_f, count_f, 0, 0)
//     (start = 該当 glyph 内 point index、後で glyphIdx * 384 で offset 加算)
//   - uGlyphMetas[4]: (advance, contour_count_f, x_offset, 0)
//   - uTextMeta: (total_advance, chunk_glyph_count, 0, 0)
//
// Per-fragment cost: the glyph's own points (at most MAX_POINTS_PER_GLYPH = 384): the contour loop breaks at the
// glyph's contour count and each contour's point loop at its point count, so the bounds only size the block.
//
// SPDX-License-Identifier: LicenseRef-Proprietary
// Author: Moroya Sakamoto

precision highp float;

const int MAX_GLYPHS = 4;
const int MAX_POINTS_PER_GLYPH = 384;
const int MAX_CONTOURS_PER_GLYPH = 24;

layout(std140) uniform MultiOutlineBlock {
    vec4 uPoints[MAX_GLYPHS * MAX_POINTS_PER_GLYPH / 2];
    vec4 uContourInfos[MAX_GLYPHS * MAX_CONTOURS_PER_GLYPH];
    vec4 uGlyphMetas[MAX_GLYPHS];
    vec4 uTextMeta;
};

uniform vec2 uCanvasSize; // the viewport's size, pixels
uniform float uYPadding;  // em above and below the glyph box
uniform vec2 uViewOrigin; // the viewport's lower left corner in the framebuffer, pixels (0 for a canvas of its own)
uniform vec4 uFgColor;
uniform vec4 uBgColor;
uniform float uAntiAlias;

flat in int vGlyphIdx;
in vec2 vUV;
out vec4 fragColor;

// Packed vec4 から global index (0..1023) の point (vec2) を取得。
vec2 getPointGlobal(int globalIdx) {
    vec4 packed = uPoints[globalIdx / 2];
    return ((globalIdx & 1) == 0) ? packed.xy : packed.zw;
}

float sdSegment(vec2 p, vec2 a, vec2 b) {
    vec2 ba = b - a;
    vec2 pa = p - a;
    float baLen2 = dot(ba, ba);
    if (baLen2 < 1e-12) {
        return length(pa);
    }
    float t = clamp(dot(pa, ba) / baLen2, 0.0, 1.0);
    return length(pa - ba * t);
}

float cross2d(vec2 a, vec2 b) {
    return a.x * b.y - a.y * b.x;
}

void main() {
    int glyphIdx = vGlyphIdx;
    vec4 meta = uGlyphMetas[glyphIdx];
    // The glyph point of this pixel's centre, by the same expressions a CPU drawing of this shader uses
    // for a pixel centre: the quad's interpolated coordinate is not used, so the value does not depend on
    // where the rasterizer snaps the quad's corners
    float w = uCanvasSize.x;
    float h = uCanvasSize.y;
    vec2 at = gl_FragCoord.xy - uViewOrigin;
    // `at.x` is `col + 0.5`; `h - at.y` is `row + 0.5` with rows counted from the top
    float nx = at.x / w * 2.0 - 1.0;
    float ny = 1.0 - (h - at.y) / h * 2.0;
    float emH = 1.0 + 2.0 * uYPadding;
    float totalAdv = uTextMeta.x;
    float canvasAspect = w / max(h, 1.0);
    float glyphAspect = totalAdv / emH;
    float sX = 1.0;
    float sY = 1.0;
    if (glyphAspect >= canvasAspect) {
        sY = canvasAspect / glyphAspect;
    } else {
        sX = glyphAspect / canvasAspect;
    }
    float v = (ny / sY + 1.0) * 0.5;
    float xEm = (nx / sX + 1.0) * 0.5 * totalAdv;
    float advance = meta.x;
    float u = (xEm - meta.z) / advance;
    // outside this glyph's box: another instance (or nothing) owns the pixel
    if (advance <= 0.0 || u < 0.0 || u >= 1.0 || v < 0.0 || v >= 1.0) {
        discard;
    }
    vec2 p = vec2(u, v * emH - uYPadding);
    int contourCount = int(meta.y);

    // 該当 glyph の point base offset (flat array 内)
    int pointBase = glyphIdx * MAX_POINTS_PER_GLYPH;
    // 該当 glyph の contour info base
    int contourBase = glyphIdx * MAX_CONTOURS_PER_GLYPH;

    int wn = 0;
    float minDist = 1e10;

    for (int c = 0; c < MAX_CONTOURS_PER_GLYPH; c++) {
        if (c >= contourCount) {
            break;
        }
        vec4 info = uContourInfos[contourBase + c];
        int localStart = int(info.x); // glyph 内 point index
        int count = int(info.y);
        if (count < 3) {
            continue;
        }

        vec2 first = getPointGlobal(pointBase + localStart);
        vec2 prev = first;
        for (int i = 1; i < MAX_POINTS_PER_GLYPH; i++) {
            if (i >= count) {
                break;
            }
            vec2 curr = getPointGlobal(pointBase + localStart + i);
            if (prev.y <= p.y) {
                if (curr.y > p.y && cross2d(curr - prev, p - prev) > 0.0) {
                    wn++;
                }
            } else {
                if (curr.y <= p.y && cross2d(curr - prev, p - prev) < 0.0) {
                    wn--;
                }
            }
            minDist = min(minDist, sdSegment(p, prev, curr));
            prev = curr;
        }
        // Close contour
        if (prev.y <= p.y) {
            if (first.y > p.y && cross2d(first - prev, p - prev) > 0.0) {
                wn++;
            }
        } else {
            if (first.y <= p.y && cross2d(first - prev, p - prev) < 0.0) {
                wn--;
            }
        }
        minDist = min(minDist, sdSegment(p, prev, first));
    }

    float sd = (wn != 0) ? -minDist : minDist;
    float coverage = 1.0 - smoothstep(-uAntiAlias, uAntiAlias, sd);
    fragColor = mix(uBgColor, uFgColor, coverage);
}
