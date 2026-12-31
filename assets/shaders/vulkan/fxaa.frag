#version 450
// FXAA 3.11 Implementation - Quality Preset 39
// Based on NVIDIA FXAA 3.11 by Timothy Lottes

layout(location = 0) in vec2 inUV;
layout(location = 0) out vec4 outColor;

layout(set = 0, binding = 0) uniform sampler2D uColorBuffer;

layout(push_constant) uniform FXAAParams {
    vec2 texelSize;      // 1.0 / viewport dimensions
    float fxaaSpanMax;   // Maximum edge search span (default: 8.0)
    float fxaaReduceMul; // Reduction multiplier (default: 1.0/8.0)
} params;

#define FXAA_REDUCE_MIN (1.0 / 128.0)

// Compute luminance from RGB using perceptual weights
float luminance(vec3 color) {
    return dot(color, vec3(0.299, 0.587, 0.114));
}

void main() {
    vec2 texelSize = params.texelSize;
    
    // FXAA's input and output extents match. Only the off-center samples
    // along the edge below require bilinear filtering.
    ivec2 p = ivec2(gl_FragCoord.xy);
    ivec2 lo = max(p - 1, ivec2(0));
    ivec2 hi = min(p + 1, textureSize(uColorBuffer, 0) - 1);
    float lumaNW = luminance(texelFetch(uColorBuffer, lo, 0).rgb);
    float lumaNE = luminance(texelFetch(uColorBuffer, ivec2(hi.x, lo.y), 0).rgb);
    float lumaSW = luminance(texelFetch(uColorBuffer, ivec2(lo.x, hi.y), 0).rgb);
    float lumaSE = luminance(texelFetch(uColorBuffer, hi, 0).rgb);
    vec3 rgbM = texelFetch(uColorBuffer, p, 0).rgb;
    float lumaM  = luminance(rgbM);
    
    // Find min/max luminance
    float lumaMin = min(lumaM, min(min(lumaNW, lumaNE), min(lumaSW, lumaSE)));
    float lumaMax = max(lumaM, max(max(lumaNW, lumaNE), max(lumaSW, lumaSE)));
    
    // Compute edge direction
    vec2 dir;
    dir.x = -((lumaNW + lumaNE) - (lumaSW + lumaSE));
    dir.y =  ((lumaNW + lumaSW) - (lumaNE + lumaSE));
    // Gate on approximate perceptual brightness so the absolute floor
    // doesn't reject visible steps in dark scenes. Blend linear RGB below.
    float peak = sqrt(lumaMax);
    float contrast = peak - sqrt(lumaMin);
    if (contrast < max(0.03125, peak * 0.125)) {
        outColor = vec4(rgbM, 1.0);
        return;
    }
    
    // Compute direction reduce factor
    float dirReduce = max(
        (lumaNW + lumaNE + lumaSW + lumaSE) * (0.25 * params.fxaaReduceMul),
        FXAA_REDUCE_MIN
    );
    
    // Scale direction based on intensity
    float rcpDirMin = 1.0 / (min(abs(dir.x), abs(dir.y)) + dirReduce);
    dir = min(vec2(params.fxaaSpanMax), max(vec2(-params.fxaaSpanMax), dir * rcpDirMin)) * texelSize;
    
    // Sample along the edge direction
    vec3 rgbA = 0.5 * (
        texture(uColorBuffer, inUV + dir * (1.0 / 3.0 - 0.5)).rgb +
        texture(uColorBuffer, inUV + dir * (2.0 / 3.0 - 0.5)).rgb
    );
    
    vec3 rgbB = rgbA * 0.5 + 0.25 * (
        texture(uColorBuffer, inUV + dir * -0.5).rgb +
        texture(uColorBuffer, inUV + dir *  0.5).rgb
    );
    
    float lumaB = luminance(rgbB);
    
    // Choose between rgbA and rgbB based on edge detection quality
    vec3 result = (lumaB < lumaMin || lumaB > lumaMax) ? rgbA : rgbB;

    // Opposing diagonals cancel at single-pixel peaks and thin silhouettes.
    // Only blend high-contrast outliers: a straight block edge has just one
    // opposing axial neighbour, and a square corner has two.
    if (contrast > 0.125) {
        vec3 axial = 0.25 * (
            texelFetch(uColorBuffer, ivec2(lo.x, p.y), 0).rgb +
            texelFetch(uColorBuffer, ivec2(hi.x, p.y), 0).rgb +
            texelFetch(uColorBuffer, ivec2(p.x, lo.y), 0).rgb +
            texelFetch(uColorBuffer, ivec2(p.x, hi.y), 0).rgb);
        float outlier = abs(sqrt(luminance(axial)) - sqrt(lumaM)) / contrast;
        result = mix(result, axial, 0.375 * smoothstep(0.5, 1.0, outlier));
    }
    outColor = vec4(result, 1.0);
}
