#include "atlas.glsl"

layout(location = 0) in vec3 vColor;
layout(location = 1) flat in vec3 vNormal;
layout(location = 2) in vec2 vTexCoord;
layout(location = 3) flat in int vTileID;
layout(location = 4) in float vDistance;
layout(location = 5) in float vSkyLight;
layout(location = 6) in vec3 vBlockLight;
layout(location = 7) in vec3 vFragPosWorld;
layout(location = 8) in float vViewDepth;
layout(location = 9) in vec4 vClipPos;
layout(location = 10) flat in uint vLava;
layout(location = 11) flat in int vSample;

layout(location = 0) out vec4 FragColor;

layout(set = 0, binding = 0) uniform GlobalUniforms {
    mat4 view_proj;
    mat4 view_proj_prev;
    vec4 cam_pos;
    vec4 sun_dir;
    vec4 sun_color;
    vec4 fog_color;
    vec4 water_projection; // xy = near/far, z = standard, w = valid mirror height
    vec4 params;
    vec4 lighting;
    vec4 render_flags;
    vec4 shadow_params;
    vec4 pbr_params;
    vec4 volumetric_params;
    vec4 viewport_size;
    vec4 lpv_params;
    vec4 lpv_origin;
    vec4 sky_color;
    vec4 sky_ray_offset;
    vec4 horizon_color;
    vec4 water_bottom;
    vec4 water_top;
} global;
#include "stream_edge.glsl"

layout(set = 0, binding = 1) uniform sampler2D uTexture;
layout(set = 0, binding = 14) uniform sampler2D uReflection;
layout(set = 0, binding = 15) uniform sampler2D uSceneDepth;
layout(set = 0, binding = 16) uniform sampler2D uWaterExit;
#include "water_reflection.glsl"

#include "water_surface.glsl"
#include "water_optics.glsl"
#include "water_shore.glsl"

// Lava shares the fluid stream. Keep its original forward-depth shading
// on both sides, independent of water masks, contacts and exit depth.
float lavaDepth() {
    vec2 uv = vClipPos.xy / vClipPos.w * 0.5 + 0.5;
    bool standard = global.water_projection.z > 0.5;
    if (!standard) uv.y = 1.0 - uv.y;
    vec2 planes = standard ? global.water_projection.xy : vec2(0.5, 10000.0);
    float raw = textureLod(uSceneDepth, uv, 0.0).r;
    float z = planes.x * planes.y / (planes.x + raw * (planes.y - planes.x));
    return max(z + vViewDepth, 0.0);
}

void main() {
    vec2 receiverSlope = waterReceiverSlope();
    mat3 grid = waterRayGrid(vFragPosWorld * gl_FragCoord.w);
    float time = global.render_flags.y;

    vec3 base_normal = normalize(vNormal);
    // Keep voxel water top faces lit like a block surface instead of flipping
    // with the camera side; underwater rendering can tune this separately.
    if (base_normal.y < 0.0) {
        base_normal = -base_normal;
    }

    vec3 V = normalize(-vFragPosWorld);
    bool exiting = dot(vNormal, V) < 0.0;
    float eye_distance = length(vFragPosWorld);
    bool lava = vLava != 0u;
    // Only share the underside when all near-plane rays are submerged
    // or all four local columns are empty.
    gl_SampleMask[0] = vSample == 0 ? -1 : 0;
    float bank_distance = 0.0;
    float water_depth = lava ? lavaDepth()
        : waterThickness(exiting, eye_distance, receiverSlope, bank_distance);
    float slot_z = waterReceiverDepth(-vViewDepth, receiverSlope, vSample);
    if (!lava && abs(global.cam_pos.w) > 1.0 && global.water_top != global.water_bottom
        && (!exiting || !waterFullEntry(grid))) gl_SampleMask[0] = 1 << vSample;

    // Use vertical depth for waves, but full ray distance for transmission.
    vec3 water_tex;
    float column = water_depth * abs(V.y);
    if (lava) column *= eye_distance / max(-vViewDepth, 0.001);
    vec3 N = waterSurface(base_normal, time, column, water_tex);

    vec3 L = normalize(global.sun_dir.xyz);
    float NdotL = max(dot(N, L), 0.0);

    float fresnel = waterFresnel(N, V);

    float transmission = waterTransmission(water_depth);
    float foam = lava ? 0.0 : shoreFoam(bank_distance, eye_distance);

    vec3 depth_color = waterTint(transmission);
    const vec3 shallow = vec3(0.20, 0.58, 0.86);
    const vec3 mid = vec3(0.08, 0.34, 0.70);
    const vec3 deep = vec3(0.02, 0.12, 0.42);
    float mass = 0.0;
    float edge = 0.0;
    if (lava) {
        float factor = smoothstep(0.0, 14.0, water_depth);
        mass = max(factor, smoothstep(96.0, 520.0, vDistance));
        edge = 1.0 - smoothstep(0.0, 2.5, water_depth);
        depth_color = mix(shallow, mix(mid, deep, factor), factor);
    }
    vec3 tint = mix(vec3(1.0), clamp(vColor * 1.35, 0.0, 1.0), 0.25);
    float texture_mix = 0.42;
    vec3 waterColor = mix(depth_color, water_tex * depth_color * 1.8, texture_mix) * tint;

    waterColor = mix(waterColor, vec3(0.65, 0.88, 0.82), foam * 0.72);
    if (lava) {
        waterColor = mix(waterColor, shallow * 1.18, edge * 0.18);
        waterColor = mix(waterColor, mix(mid, deep, mass), mass * 0.34);
    }

    float direct_light = NdotL * global.params.w * (1.0 - 0.3);
    float sky_light = vSkyLight * (global.lighting.x + direct_light * 0.5);
    float light_level = max(sky_light, max(vBlockLight.r, max(vBlockLight.g, vBlockLight.b)));
    light_level = clamp(max(light_level, global.lighting.x * 0.55), 0.34, 1.05);

    waterColor *= light_level;

    waterColor = mix(waterColor, waterReflection(N, V, L), fresnel);

    if (global.params.z > 0.5) {
        float rawFog = clamp(1.0 - exp(-vDistance * global.params.y), 0.0, 1.0);
        float fogBlend = max(rawFog * rawFog * 0.65, mass * 0.28);
        waterColor = mix(waterColor, global.fog_color.rgb, fogBlend);
    }

    // Straight-alpha blending transmits the existing terrain and sky.
    float alpha = min(0.97, 1.0 - 0.82 * transmission * (1.0 - 0.35 * fresnel));
    alpha = mix(alpha, 0.78, foam);
    if (lava) {
        alpha = mix(mix(0.66, 0.94, mass), 0.90, fresnel * 0.20);
        alpha = clamp(mix(alpha, 0.56, edge * 0.18), 0.56, 0.96);
    } else if (exiting) {
        // A visible entry already absorbs the full span to this exit. Only
        // take over as that entry clips, or when the ray starts submerged.
        alpha *= waterEntryWeight(waterRayAt(grid, vSample), slot_z, false)
               * smoothstep(0.0, 0.45, eye_distance);
    } else if (slot_z < 2.0 * global.water_projection.x) {
        alpha *= 1.0 - waterEntryWeight(waterRayAt(grid, vSample), slot_z, true);
    }
    // The destination already contains sky, faded terrain and rear clouds.
    if (global.params.z > 0.5) alpha *= 1.0 - streamEdge(vFragPosWorld.xz, global.fog_color.w);

    FragColor = vec4(waterColor, alpha);
}
