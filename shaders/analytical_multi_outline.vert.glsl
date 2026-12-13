#version 300 es
// ALICE-Font 0.10.0 — instanced multi-outline vertex shader
//
// One instance per glyph of the text: gl_InstanceID is the glyph's index in the text, its advance and x
// offset are read from uOutlineGlyphs (texel (g % W, g / W)). The text's em box (uTotalAdvance wide,
// 1 + 2 uYPadding high) is fitted into the canvas keeping its aspect; descenders and ascenders are covered by
// expanding vUV.y to [-uYPadding, 1 + uYPadding].
//
// Texture layout: Rust `MultiOutlineGlyphPayload::to_textures` (W = OUTLINE_WIDTH texels a row).
// The vertex stage's sampler2D defaults to lowp in GLSL ES 3.00: every sampler here is declared highp.
//
// SPDX-License-Identifier: LicenseRef-Proprietary
// Author: Moroya Sakamoto

precision highp float;
precision highp int;

const int OUTLINE_WIDTH = 2048;

uniform highp sampler2D uOutlineGlyphs; // RGBA32F: (advance, x_offset, first contour, contour count)
uniform float uTotalAdvance;            // the text's advance, em
uniform vec2 uCanvasSize;               // pixel dimensions (W, H)
uniform float uYPadding;                // em above and below the glyph box

in vec2 aQuadPos;
flat out int vGlyphIdx;
out vec2 vUV;

void main() {
    int idx = gl_InstanceID;
    vec4 meta = texelFetch(uOutlineGlyphs, ivec2(idx % OUTLINE_WIDTH, idx / OUTLINE_WIDTH), 0);
    float advance = meta.x;
    float xOff = meta.y;
    float totalAdv = uTotalAdvance;

    vec2 uv = aQuadPos * 0.5 + 0.5;
    vGlyphIdx = idx;
    vUV = vec2(uv.x, uv.y * (1.0 + 2.0 * uYPadding) - uYPadding);

    float glyphEmH = 1.0 + 2.0 * uYPadding;
    float canvasAspect = uCanvasSize.x / max(uCanvasSize.y, 1.0);
    float glyphAspect = totalAdv / glyphEmH;

    float sX;
    float sY;
    if (glyphAspect >= canvasAspect) {
        sX = 1.0;
        sY = canvasAspect / glyphAspect;
    } else {
        sX = glyphAspect / canvasAspect;
        sY = 1.0;
    }

    float emX = ((xOff + uv.x * advance) / totalAdv) * 2.0 - 1.0;
    float emY = aQuadPos.y;
    // The quad only picks which glyph a pixel is evaluated for: it is grown by one pixel on every side, so
    // a pixel whose centre is on the glyph box's edge is always rasterized by this instance (the fragment
    // shader computes the glyph point from the pixel's centre and discards outside the box)
    vec2 grow = aQuadPos * (2.0 / max(uCanvasSize, vec2(1.0)));
    gl_Position = vec4(emX * sX + grow.x, emY * sY + grow.y, 0.0, 1.0);
}
