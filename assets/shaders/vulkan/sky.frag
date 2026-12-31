#version 450
#extension GL_GOOGLE_include_directive : require
#include "atmosphere.glsl"

layout(location = 0) in vec3 vWorldDir;
layout(location = 0) out vec4 FragColor;

layout(push_constant) uniform SkyPC {
    vec4 cam_forward;
    vec4 cam_right;
    vec4 cam_up;
    vec4 sun_dir;
    vec4 sky_color; // linear zenith, clear-sky transmission
    vec4 horizon_color;
    vec4 params; // aspect, tanHalfFov, sunIntensity, moonIntensity
    vec4 time;
} pc;

layout(set = 0, binding = 0) uniform GlobalUniforms {
    mat4 view_proj;
    mat4 view_proj_prev; // Previous frame's view-projection for velocity buffer
    vec4 cam_pos;
    vec4 sun_dir;
    vec4 sun_color;
    vec4 fog_color;
    vec4 reserved0;
    vec4 params;
    vec4 lighting;
    vec4 render_flags;
    vec4 shadow_params;
    vec4 pbr_params;
    vec4 volumetric_params;
    vec4 viewport_size;
} global;

#include "sky_volume.glsl"

vec2 hash22(vec2 p) {
    float n = skyHash(p);
    return vec2(n, skyHash(p + n));
}

float starCell(vec2 grid, vec2 cell, float scale, float footprint) {
    float seed = skyHash(cell);
    if (seed <= 0.91) return 0.0;
    vec2 center = 0.22 + 0.56 * hash22(cell + 17.0);
    float radius = scale * mix(0.0011, 0.0026, seed);
    float width = max(radius, footprint);
    float point = 1.0 - smoothstep(0.0, width, length(grid - cell - center));
    return point * smoothstep(0.91, 1.0, seed) * radius / width;
}

float stars(vec3 dir, float pixelAngle) {
    // Stereographic from below: no longitude seam or pinch at the zenith.
    float scale = 55.0 / (1.0 + dir.y);
    vec2 grid = dir.xz * scale;
    float footprint = pixelAngle * scale * 1.25;
    if (footprint <= 0.22) return starCell(grid, floor(grid), scale, footprint);
    // Include every cell whose inset center could touch the filter. Fade
    // unresolved detail to a constant before the search exceeds 7x7.
    float width = min(footprint, 3.0);
    vec2 lo = floor(grid - width + 0.22);
    vec2 hi = floor(grid + width - 0.22);
    float sum = 0.0;
    for (float y = lo.y; y <= hi.y; y++)
        for (float x = lo.x; x <= hi.x; x++)
            sum += starCell(grid, vec2(x, y), scale, width);
    return mix(sum, 0.0003 * scale, smoothstep(2.0, 3.0, footprint));
}

// Sole solar body contribution. Replace this return with zero for an
// external sphere; forward scattering below remains part of the atmosphere.
vec3 solarBody(float alignment, vec3 radiance) {
    return smoothstep(0.99910, 0.99978, alignment) * radiance * 2.2;
}

void main() {
    vec3 dir = normalize(vWorldDir);

    float clear = pc.sky_color.w;
    vec3 sun = normalize(pc.sun_dir.xyz);
    vec3 finalColor = atmosphere(dir, pc.horizon_color.rgb, pc.sky_color,
        pc.time.z, sun, global.sun_color.rgb * pc.params.z);
    float sunDot = clamp(dot(dir, sun), -1.0, 1.0);
    vec3 sunlight = global.sun_color.rgb * pc.params.z * clear;
    finalColor += solarBody(sunDot, sunlight);

    float moonDisc = smoothstep(0.99924, 0.99948, -sunDot);
    float moonGlow = pow(max(-sunDot, 0.0), 42.0) * 0.12;
    finalColor += vec3(0.76, 0.84, 1.0) * pc.params.w * (moonGlow + 2.8 * moonDisc);
    float pixelAngle = max(length(dFdx(dir)), length(dFdy(dir)));
    float night = 1.0 - smoothstep(-0.28, -0.04, pc.sun_dir.y);
    float visibility = night * smoothstep(0.02, 0.24, dir.y) * clear;
    if (visibility > 0.0) {
        finalColor += vec3(stars(dir, pixelAngle) * visibility * (1.0 - moonDisc));
    }

    finalColor = skyVolume(finalColor, dir);

    // Static sub-code-value dither in approximately display space.
    float noise = skyHash(gl_FragCoord.xy) - 0.5;
    FragColor = vec4(max(finalColor + sqrt(finalColor) * (noise / 128.0), vec3(0.0)), 1.0);
}
