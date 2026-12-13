#version 300 es
// ALICE-Font 0.10.0 — instanced multi-outline fragment shader
//
// vGlyphIdx (flat varying from the vertex shader) is the glyph's index in the text. The outline is read from
// three data textures (Rust `MultiOutlineGlyphPayload::to_textures`), W = OUTLINE_WIDTH texels a row:
//   - uOutlineGlyphs (RGBA32F): glyph g in texel (g % W, g / W) = (advance, x_offset, first contour, contour count)
//   - uOutlineContours (RG32I): contour c in texel (c % W, c / W) = (first point, point count), text-global
//   - uOutlinePoints (RGBA32F): point i in texel i / 2 (xy even, zw odd), texel t at (t % W, t / W)
// A glyph holds any number of points and contours; the loops stop at the glyph's own counts, so a glyph costs
// its own points. Sampled with texelFetch only (the textures are NEAREST without mipmaps).
//
// SPDX-License-Identifier: LicenseRef-Proprietary
// Author: Moroya Sakamoto

precision highp float;
precision highp int;

const int OUTLINE_WIDTH = 2048;

uniform highp sampler2D uOutlinePoints;
uniform highp isampler2D uOutlineContours;
uniform highp sampler2D uOutlineGlyphs;
uniform float uTotalAdvance; // the text's advance, em
uniform vec2 uCanvasSize; // the viewport's size, pixels
uniform float uYPadding;  // em above and below the glyph box
uniform vec2 uViewOrigin; // the viewport's lower left corner in the framebuffer, pixels (0 for a canvas of its own)
uniform vec4 uFgColor;
uniform vec4 uBgColor;
uniform float uAntiAlias;

flat in int vGlyphIdx;
in vec2 vUV;
out vec4 fragColor;

ivec2 texelOf(int i) {
    return ivec2(i % OUTLINE_WIDTH, i / OUTLINE_WIDTH);
}

// point i of the text
vec2 outlinePoint(int i) {
    vec4 packed = texelFetch(uOutlinePoints, texelOf(i / 2), 0);
    return ((i & 1) == 0) ? packed.xy : packed.zw;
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
    vec4 meta = texelFetch(uOutlineGlyphs, texelOf(glyphIdx), 0);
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
    float totalAdv = uTotalAdvance;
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
    float u = (xEm - meta.y) / advance;
    // outside this glyph's box: another instance (or nothing) owns the pixel
    if (advance <= 0.0 || u < 0.0 || u >= 1.0 || v < 0.0 || v >= 1.0) {
        discard;
    }
    vec2 p = vec2(u, v * emH - uYPadding);
    int firstContour = int(meta.z);
    int contourCount = int(meta.w);

    int wn = 0;
    float minDist = 1e10;

    for (int c = 0; c < contourCount; c++) {
        ivec2 info = texelFetch(uOutlineContours, texelOf(firstContour + c), 0).xy;
        int start = info.x;
        int count = info.y;
        if (count < 3) {
            continue;
        }

        vec2 first = outlinePoint(start);
        vec2 prev = first;
        for (int i = 1; i < count; i++) {
            vec2 curr = outlinePoint(start + i);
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
