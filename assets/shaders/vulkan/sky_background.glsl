#include "atmosphere.glsl"
#include "sky_volume.glsl"

vec2 skyHash22(vec2 p) {
    float n = skyHash(p);
    return vec2(n, skyHash(p + n));
}

float starCell(vec2 grid, vec2 cell, float scale, float footprint) {
    float seed = skyHash(cell);
    if (seed <= 0.91) return 0.0;
    vec2 center = 0.22 + 0.56 * skyHash22(cell + 17.0);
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

float starFootprint(vec3 dir) {
    return max(length(dFdx(dir)), length(dFdy(dir)));
}

vec3 skyBackground(vec3 dir, vec3 horizon, vec4 sky, float height, vec3 sun,
                   vec3 radiance, float moonIntensity, float pixelAngle) {
    float clear = sky.w;
    vec3 finalColor = atmosphere(dir, horizon, sky, height, sun, radiance);
    if (moonIntensity < 0.0) return skyVolume(finalColor, dir);
    float sunDot = clamp(dot(dir, sun), -1.0, 1.0);
    vec3 sunlight = radiance * clear;
    finalColor += solarBody(sunDot, sunlight);

    float moonDisc = smoothstep(0.99924, 0.99948, -sunDot);
    float moonGlow = pow(max(-sunDot, 0.0), 42.0) * 0.12;
    finalColor += vec3(0.76, 0.84, 1.0) * moonIntensity * (moonGlow + 2.8 * moonDisc);
    float night = 1.0 - smoothstep(-0.28, -0.04, sun.y);
    float visibility = night * smoothstep(0.02, 0.24, dir.y) * clear;
    if (visibility > 0.0) {
        finalColor += vec3(stars(dir, pixelAngle) * visibility * (1.0 - moonDisc));
    }

    finalColor = skyVolume(finalColor, dir);

    // Static sub-code-value dither in approximately display space.
    float noise = skyHash(gl_FragCoord.xy) - 0.5;
    return max(finalColor + sqrt(finalColor) * (noise / 128.0), vec3(0.0));
}
