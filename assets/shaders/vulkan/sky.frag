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

layout(set = 0, binding = 2) uniform ShadowUniforms {
    mat4 light_space_matrices[4];
    vec4 cascade_splits;
    vec4 overlap_starts;
    vec4 shadow_texel_sizes;
    vec4 shadow_depth_spans;
    vec4 shadow_params;
    vec4 fade_params;
} shadows;

layout(set = 0, binding = 3) uniform sampler2DArrayShadow uShadowMaps;



const float PI = 3.14159265359;

float saturate(float v) {
    return clamp(v, 0.0, 1.0);
}

// Henyey-Greenstein Phase Function for Mie Scattering (Phase 4)
float henyeyGreenstein(float g, float cosTheta) {
    float g2 = g * g;
    return (1.0 - g2) / (4.0 * PI * pow(max(1.0 + g2 - 2.0 * g * cosTheta, 0.01), 1.5));
}

// Simple shadow sampler for volumetric points, optimized
float getVolShadow(vec3 p, float viewDepth) {
    int layer = 3; // Sky is far, but raymarched points can be near
    if (viewDepth < shadows.cascade_splits[0]) layer = 0;
    else if (viewDepth < shadows.cascade_splits[1]) layer = 1;
    else if (viewDepth < shadows.cascade_splits[2]) layer = 2;

    vec4 lightSpacePos = shadows.light_space_matrices[layer] * vec4(p, 1.0);
    vec3 proj = lightSpacePos.xyz / lightSpacePos.w;
    proj.xy = proj.xy * 0.5 + 0.5;
    
    if (proj.x < 0.0 || proj.x > 1.0 || proj.y < 0.0 || proj.y > 1.0 || proj.z < 0.0 || proj.z > 1.0) return 1.0;
    
    return texture(uShadowMaps, vec4(proj.xy, float(layer), proj.z + 0.002));
}

// Raymarched God Rays (Phase 4)
// Energy-conserving volumetric lighting with transmittance for sky
vec4 calculateVolumetric(vec3 rayStart, vec3 rayDir, float dither) {
    if (global.volumetric_params.x < 0.5) return vec4(0.0, 0.0, 0.0, 1.0);
    
    float cosSun = dot(rayDir, normalize(global.sun_dir.xyz));
    // Optimization: Skip volumetric if looking away from sun (conservative threshold)
    if (cosSun < -0.3) return vec4(0.0, 0.0, 0.0, 1.0);
    
    float maxDist = 400.0; 
    int steps = 16; 
    float stepSize = maxDist / float(steps);
    
    float phase = henyeyGreenstein(global.volumetric_params.w, cosSun);
    
    // Use the actual sun color for scattering
    vec3 sunColor = global.sun_color.rgb * global.params.w * 3.0; // Boost scattering
    vec3 accumulatedScattering = vec3(0.0);
    float transmittance = 1.0;
    float baseDensity = global.volumetric_params.y * 0.08; // Slightly lower for sky
    
    for (int i = 0; i < steps; i++) {
        float d = (float(i) + dither) * stepSize;
        vec3 p = rayStart + rayDir * d;
        // Fix: Use absolute world height for density falloff
        float worldY = p.y + global.cam_pos.y;
        float heightFactor = exp(-max(worldY, 0.0) * 0.02); // Slower falloff for sky rays
        float density = baseDensity * heightFactor;
        
        if (density > 1e-4) {
            float shadow = getVolShadow(p, d);
            vec3 stepScattering = sunColor * shadow * phase * density * stepSize;
            
            accumulatedScattering += stepScattering * transmittance;
            transmittance *= exp(-density * stepSize);
            
            // Optimization: Early exit if fully occluded
            if (transmittance < 0.01) break;
        }
    }
    
    // No hard mix at the end, the density falloff should handle the transition naturally
    
    return vec4(accumulatedScattering, transmittance);
}

float hash21(vec2 p) {
    p = fract(p * vec2(234.34, 435.345));
    p += dot(p, p + 34.23);
    return fract(p.x * p.y);
}

vec2 hash22(vec2 p) {
    float n = hash21(p);
    return vec2(n, hash21(p + n));
}

float starCell(vec2 grid, vec2 cell, float scale, float footprint) {
    float seed = hash21(cell);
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
    float haze = smoothstep(0.0, 0.08, dir.y);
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

    if (global.volumetric_params.x > 0.5 && global.render_flags.w < 0.5) {
        float dither = hash21(gl_FragCoord.xy + vec2(global.params.x));
        // Use camera-relative origin (0,0,0) for raymarching start
        vec4 volumetric = calculateVolumetric(vec3(0.0), dir, dither);
        // Apply transmittance to sky color and add scattered light
        finalColor = mix(finalColor, finalColor * volumetric.a + volumetric.rgb, haze);
    }

    // Static sub-code-value dither in approximately display space.
    float noise = hash21(gl_FragCoord.xy) - 0.5;
    FragColor = vec4(max(finalColor + sqrt(finalColor) * (noise / 128.0), vec3(0.0)), 1.0);
}
