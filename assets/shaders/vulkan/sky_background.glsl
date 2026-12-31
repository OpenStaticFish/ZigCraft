#include "atmosphere.glsl"
#include "sky_volume.glsl"
#include "solar_body.glsl"
#include "stream_edge.glsl"
#include "water_optics.glsl"

layout(set = 0, binding = 14) uniform sampler2D uWaterExit;

// The nearest outward crossing ends the connected water span, even beyond
// the near-plane columns. Internal steps have no face along a submerged ray.
struct WaterPath {
    float entry;
    float coverage;
};

WaterPath waterPath(vec3 ray, float view_z, vec2 slope, bool horizon) {
    WaterPath path = WaterPath(waterEntryWeight(ray, view_z, false), 1.0);
    if (path.entry == 0.0 || global.horizon_color.w == 0.0) return path;
    int samples = int(abs(global.horizon_color.w));
    float covered = 0.0;
    float dry = 0.0;
    for (int first = 0; first < samples; first += 4) {
        vec4 depths = waterExitDepths(uWaterExit, first, samples);
        for (int i = 0; i < min(samples, 4); ++i) {
            if (!waterSampleCovered(first + i, samples)) continue;
            covered += 1.0;
            if (depths[i] == 0.0) continue;
            float exit_z = waterViewDepth(depths[i]);
            if (horizon) {
                // Fill behind the distant underside before its alpha starts to fade.
                dry += 1.0 - streamEdge(ray.xz * (exit_z / view_z), STREAM_FADE_START * global.fog_color.w);
            } else if (exit_z < waterReceiverDepth(view_z, slope, first + i) * 0.99999) {
                dry += 1.0;
            }
        }
    }
    path.coverage = 1.0 - dry / max(covered, 1.0);
    return path;
}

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

float skyFootprint(vec3 dir) {
    return max(length(dFdx(dir)), length(dFdy(dir)));
}

vec3 skyBackground(vec3 dir, vec3 horizon, vec4 sky, float height, vec3 sun,
                   vec3 radiance, float moonIntensity, float pixelAngle) {
    float clear = sky.w;
    vec3 finalColor = atmosphere(dir, horizon, sky, height, sun, radiance);
    if (moonIntensity < 0.0) return skyVolume(finalColor, dir);
    float sunDot = clamp(dot(dir, sun), -1.0, 1.0);
    finalColor += solarBody(dir, sun, radiance * clear, pixelAngle);

    float moonDisc = smoothstep(0.99924, 0.99948, -sunDot);
    float moonGlow = pow(max(-sunDot, 0.0), 42.0) * 0.12;
    finalColor += vec3(0.76, 0.84, 1.0) * moonIntensity * (moonGlow + 2.8 * moonDisc);
    float night = 1.0 - smoothstep(-0.28, -0.04, sun.y);
    float visibility = night * smoothstep(0.02, 0.24, dir.y) * clear;
    if (visibility > 0.0) {
        finalColor += vec3(stars(dir, pixelAngle) * visibility * (1.0 - moonDisc));
    }

    finalColor = skyVolume(finalColor, dir);

    // The sky and the fading bed must agree where streamed ocean geometry
    // ends. Leave rays that exit through a visible surface to water.frag.
    if (global.water_top != global.water_bottom && global.params.z > 0.5 && global.fog_color.w > 0.0) {
        vec3 ray = dir * (global.fog_color.w / max(length(dir.xz), 0.001));
        float view_z = (global.view_proj * vec4(ray, 0.0)).w;
        WaterPath path = waterPath(ray, view_z, vec2(0.0), true);
        float light_level = clamp(global.lighting.x + global.params.w * 0.25, 0.1, 1.0);
        finalColor = mix(finalColor, waterTint(0.0) * light_level, path.entry * path.coverage);
    }

    // Static sub-code-value dither in approximately display space.
    float noise = skyHash(gl_FragCoord.xy) - 0.5;
    return max(finalColor + sqrt(finalColor) * (noise / 128.0), vec3(0.0));
}
