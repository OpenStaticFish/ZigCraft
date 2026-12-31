#version 450
#extension GL_GOOGLE_include_directive : require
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

layout(location = 0) out vec4 FragColor;

layout(set = 0, binding = 0) uniform GlobalUniforms {
    mat4 view_proj;
    mat4 view_proj_prev;
    vec4 cam_pos;
    vec4 sun_dir;
    vec4 sun_color;
    vec4 fog_color;
    vec4 water_projection; // xy = near/far, z = standard planar projection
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
} global;
#include "stream_edge.glsl"

layout(set = 0, binding = 1) uniform sampler2D uTexture;
layout(set = 0, binding = 9) uniform sampler2D uEnvMap;
layout(set = 0, binding = 14) uniform sampler2D uReflection;
layout(set = 0, binding = 15) uniform sampler2D uSceneDepth;

const float PI = 3.14159265359;
const float WATER_LEVEL = 64.0;
const float F0_WATER = 0.02; // Fresnel reflectance at normal incidence for water (dielectric)

const vec3 WATER_SHALLOW = vec3(0.20, 0.58, 0.86);
const vec3 WATER_MID = vec3(0.08, 0.34, 0.70);
const vec3 WATER_DEEP = vec3(0.02, 0.12, 0.42);
const float WATER_MAX_DEPTH = 14.0;

#include "water_surface.glsl"

vec2 SampleSphericalMap(vec3 v) {
    vec3 n = normalize(v);
    float phi = atan(n.z, n.x);
    float theta = acos(clamp(n.y, -1.0, 1.0));
    vec2 uv;
    uv.x = phi / (2.0 * PI) + 0.5;
    uv.y = theta / PI;
    return uv;
}

float schlickFresnel(float cos_theta, float F0) {
    return F0 + (1.0 - F0) * pow(1.0 - cos_theta, 5.0);
}

float linearizeDepthReverseZ(float depth, float near, float far) {
    return (near * far) / (near + depth * (far - near));
}

void main() {
    float time = global.render_flags.y;

    vec3 base_normal = normalize(vNormal);
    // Keep voxel water top faces lit like a block surface instead of flipping
    // with the camera side; underwater rendering can tune this separately.
    if (base_normal.y < 0.0) {
        base_normal = -base_normal;
    }

    vec3 V = normalize(-vFragPosWorld);

    vec2 screenUV = vClipPos.xy / vClipPos.w * 0.5 + 0.5;
    // vClipPos already includes the Vulkan Y inversion. A planar view mirrors
    // the geometry, so its lookup and the depth lookup share the same UV.
    bool planar = global.water_projection.z > 0.5;
    if (!planar) screenUV.y = 1.0 - screenUV.y;

    float scene_depth_raw = texture(uSceneDepth, screenUV).r;
    vec2 planes = planar ? global.water_projection.xy : vec2(0.5, 10000.0);
    float scene_depth_linear = linearizeDepthReverseZ(scene_depth_raw, planes.x, planes.y);
    float surface_depth = -vViewDepth;
    float water_depth = scene_depth_linear - surface_depth;
    water_depth = max(water_depth, 0.0);

    vec3 water_tex;
    vec3 N = waterSurface(base_normal, time, water_depth, water_tex);

    float NdotV = max(dot(N, V), 0.0);

    vec3 L = normalize(global.sun_dir.xyz);
    float NdotL = max(dot(N, L), 0.0);

    float fresnel = schlickFresnel(NdotV, F0_WATER);
    fresnel = clamp(fresnel * 0.55, 0.01, 0.28);

    vec3 R = reflect(-V, N);
    vec2 envUV = SampleSphericalMap(R);
    vec3 envColor = textureLod(uEnvMap, envUV, 4.0).rgb;

    vec2 reflectUV = screenUV + N.xz * 0.004;
    reflectUV = clamp(reflectUV, 0.001, 0.999);
    vec3 reflectionColor = texture(uReflection, reflectUV).rgb;

    float depth_factor = smoothstep(0.0, 1.0, clamp(water_depth / WATER_MAX_DEPTH, 0.0, 1.0));
    float distance_water_mass = smoothstep(96.0, 520.0, vDistance);
    float water_mass = max(depth_factor, distance_water_mass);
    float edge_depth = 1.0 - smoothstep(0.0, 2.5, water_depth);

    vec3 depth_color = mix(WATER_SHALLOW, mix(WATER_MID, WATER_DEEP, depth_factor), depth_factor);
    vec3 tint = mix(vec3(1.0), clamp(vColor * 1.35, 0.0, 1.0), 0.25);
    float texture_mix = 0.42;
    vec3 waterColor = mix(depth_color, water_tex * depth_color * 1.8, texture_mix) * tint;

    waterColor = mix(waterColor, WATER_SHALLOW * 1.18, edge_depth * 0.18);
    waterColor = mix(waterColor, mix(WATER_MID, WATER_DEEP, water_mass), water_mass * 0.34);

    vec3 reflected = mix(reflectionColor, envColor, 0.45);
    waterColor = mix(waterColor, reflected, fresnel * 0.16);

    float direct_light = NdotL * global.params.w * (1.0 - 0.3);
    float sky_light = vSkyLight * (global.lighting.x + direct_light * 0.5);
    float light_level = max(sky_light, max(vBlockLight.r, max(vBlockLight.g, vBlockLight.b)));
    light_level = clamp(max(light_level, global.lighting.x * 0.55), 0.34, 1.05);

    waterColor *= light_level;

    vec3 H = normalize(V + L);
    float spec = pow(max(dot(N, H), 0.0), 96.0);
    vec3 sun_specular = global.sun_color.rgb * global.params.w * spec * 0.22;

    waterColor += sun_specular;

    if (global.params.z > 0.5) {
        float rawFog = clamp(1.0 - exp(-vDistance * global.params.y), 0.0, 1.0);
        float fogBlend = max(rawFog * rawFog * 0.65, water_mass * 0.28);
        waterColor = mix(waterColor, global.fog_color.rgb, fogBlend);
    }

    float alpha = mix(0.66, 0.94, water_mass);
    alpha = mix(alpha, 0.90, fresnel * 0.20);
    alpha = mix(alpha, 0.56, edge_depth * 0.18);
    alpha = clamp(alpha, 0.56, 0.96);
    // The destination already contains sky, faded terrain and rear clouds.
    if (global.params.z > 0.5) alpha *= 1.0 - streamEdge(vFragPosWorld.xz, global.fog_color.w);

    FragColor = vec4(waterColor, alpha);
}
