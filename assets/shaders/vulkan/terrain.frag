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
layout(location = 9) in vec3 vTangent;
layout(location = 10) in vec3 vBitangent;
layout(location = 11) in float vAO;
layout(location = 12) in vec4 vClipPosCurrent;
layout(location = 13) in vec4 vClipPosPrev;
layout(location = 15) in float vCloud;

layout(location = 0) out vec4 FragColor;

layout(set = 0, binding = 0) uniform GlobalUniforms {
    mat4 view_proj;
    mat4 view_proj_prev; // Previous frame's view-projection for velocity buffer
    vec4 cam_pos;
    vec4 sun_dir;
    vec4 sun_color;
    vec4 fog_color; // linear horizon, horizontal streaming distance
    vec4 water_projection; // z = standard projection, negative w = mirror clip plane
    vec4 params; // x = time, y = fog_density, z = fog_enabled, w = sun_intensity
    vec4 lighting; // x = ambient, y = use_texture, z = pbr_enabled, w = voxel-backed LPV
    vec4 render_flags; // x = atlas tap limit (0 disables mips), z = post effects
    vec4 shadow_params; // x = pcf_samples, y = cascade_blend, z = shadow strength, w = apply to beauty
    vec4 pbr_params; // x = pbr_quality, y = exposure, z = saturation, w = ssao_strength
    vec4 volumetric_params; // x = enabled, y = density, z = steps, w = scattering
    vec4 viewport_size; // xy = width/height, z = terrain debug active, w = terrain debug channel
    vec4 lpv_params; // x = enabled, y = intensity, z = cell_size, w = grid_size
    vec4 lpv_origin; // xyz = world origin
    vec4 sky_color;
    vec4 sky_ray_offset;
    vec4 horizon_color;
    vec4 water_bottom;
    vec4 water_top;
} global;
#include "edge_fog.glsl"

// Constants
const float PI = 3.14159265359;

float saturate(float v) {
    return clamp(v, 0.0, 1.0);
}

const int DEBUG_OFF = 0;
const int DEBUG_SHADOW_FACTOR = 1;
const int DEBUG_CASCADE_INDEX = 2;
const int DEBUG_CASTER_COVERAGE = 3;
const int DEBUG_SEAM_DIAG = 4;
const int DEBUG_TILE_ID = 5;
const int DEBUG_TEX_COLOR = 6;
const int DEBUG_DIRECT_KEY = 7;
const int DEBUG_SKY_FILL = 8;
const int DEBUG_BLOCK_LIGHT = 9;
const int DEBUG_OUTDOOR_FACTOR = 10;
const int DEBUG_SKYLIGHT = 12;
const int DEBUG_AMBIENT_OCCLUSION = 13;
const int DEBUG_LPV = 14;
const int DEBUG_SSAO = 15;
const int DEBUG_BLOCK_FILL = 16;

float skyVisibilityFactor(float skyLight) {
    return smoothstep(0.05, 0.25, clamp(skyLight, 0.0, 1.0));
}

vec3 absoluteWorldPos(vec3 cameraRelativePos) {
    return cameraRelativePos + global.cam_pos.xyz;
}

layout(set = 0, binding = 1) uniform sampler2D uTexture;         // Diffuse/albedo
layout(set = 0, binding = 6) uniform sampler2D uNormalMap;       // Normal map (OpenGL format)
layout(set = 0, binding = 7) uniform sampler2D uRoughnessMap;    // Roughness map
layout(set = 0, binding = 8) uniform sampler2D uDisplacementMap; // Displacement map (unused for now)
layout(set = 0, binding = 9) uniform sampler2D uEnvMap;          // Environment Map (EXR)
layout(set = 0, binding = 10) uniform sampler2D uSSAOMap;       // SSAO Map
layout(set = 0, binding = 11) uniform sampler3D uLPVGrid;       // LPV SH Red channel (4 SH coefficients)
layout(set = 0, binding = 12) uniform sampler3D uLPVGridG;      // LPV SH Green channel
layout(set = 0, binding = 13) uniform sampler3D uLPVGridB;      // LPV SH Blue channel

vec3 sampleTileAverage(AtlasUV uv, vec3 visible) {
    // The final mip holds one alpha-weighted texel per tile. A very
    // sparse mask can round down to zero; keep the visible sample then.
    if (leafTile(vTileID)) {
        int last = textureQueryLevels(uTexture) - 1;
        if (last == 0) return visible;
        vec4 mean = texelFetch(uTexture, ivec2(uv.tile), last);
        return mean.a > 0.0 ? mean.rgb / mean.a : visible;
    }
    vec3 sum = vec3(0.0);
    float weight = 0.0;
    for (int i = 0; i < 4; i++) {
        uv.local = vec2(0.25) + vec2(i % 2, i / 2) * 0.5;
        vec4 texel = atlasPoint(uTexture, uv);
        sum += texel.rgb;
        weight += texel.a;
    }
    if (weight <= 0.001) {
        uv.local = vec2(0.5);
        vec4 center = atlasPoint(uTexture, uv);
        return center.a > 0.0 ? center.rgb / center.a : visible;
    }
    return sum / weight;
}

layout(set = 0, binding = 4) uniform sampler2DArray uShadowMapsRegular;

layout(push_constant) uniform ModelUniforms {
    mat4 model;
    vec4 color_override;
    float dry_samples;
} model_data;

// Poisson Disk for PCF (16-sample)
const vec2 poissonDisk16[16] = vec2[](
    vec2(-0.94201624, -0.39906216),
    vec2(0.94558609, -0.76890725),
    vec2(-0.094184101, -0.92938870),
    vec2(0.34495938, 0.29387760),
    vec2(-0.91588581, 0.45771432),
    vec2(-0.81544232, -0.87912464),
    vec2(0.97484398, 0.75648379),
    vec2(0.44323325, -0.97511554),
    vec2(0.53742981, -0.47373420),
    vec2(-0.26496911, -0.41893023),
    vec2(0.79197514, 0.19090188),
    vec2(-0.24188840, 0.99706507),
    vec2(-0.81409955, 0.91437590),
    vec2(0.19984126, 0.78641367),
    vec2(0.14383161, -0.14100790),
    vec2(-0.63242006, 0.31173663)
);

// 4-sample cross pattern for LOW preset (no noise, no PCSS)
const vec2 pcfCross4[4] = vec2[](
    vec2(-1.0, 0.0),
    vec2(1.0, 0.0),
    vec2(0.0, -1.0),
    vec2(0.0, 1.0)
);

float interleavedGradientNoise(vec2 fragCoord) {
    vec3 magic = vec3(0.06711056, 0.00583715, 52.9829189);
    return fract(magic.z * fract(dot(fragCoord.xy, magic.xy)));
}

vec3 shadowProjCoords(vec3 fragPosWorld, int layer) {
    vec4 fragPosLightSpace = shadows.light_space_matrices[layer] * vec4(fragPosWorld, 1.0);
    vec3 projCoords = fragPosLightSpace.xyz / fragPosLightSpace.w;
    projCoords.xy = projCoords.xy * 0.5 + 0.5;
    return projCoords;
}

bool shadowProjInBounds(vec3 projCoords, float margin) {
    return projCoords.x >= margin && projCoords.x <= 1.0 - margin &&
           projCoords.y >= margin && projCoords.y <= 1.0 - margin &&
           projCoords.z >= 0.0 && projCoords.z <= 1.0;
}

int shadowResolution() {
    return textureSize(uShadowMapsRegular, 0).x;
}

ivec2 shadowTexelCoord(vec2 uv) {
    int resolution = shadowResolution();
    vec2 maxTexel = vec2(float(resolution - 1));
    return ivec2(clamp(floor(uv * float(resolution)), vec2(0.0), maxTexel));
}

float fetchShadowDepthNearest(vec2 uv, int layer) {
    ivec2 texel = shadowTexelCoord(uv);
    return texelFetch(uShadowMapsRegular, ivec3(texel, layer), 0).r;
}

float fetchShadowDepthTexel(ivec2 texel, int layer) {
    int resolution = shadowResolution();
    ivec2 clampedTexel = clamp(texel, ivec2(0), ivec2(resolution - 1));
    return texelFetch(uShadowMapsRegular, ivec3(clampedTexel, layer), 0).r;
}

float hardShadowCompareTexel(ivec2 texel, int layer, float compareDepth) {
    float mapDepth = fetchShadowDepthTexel(texel, layer);
    return compareDepth >= mapDepth ? 0.0 : 1.0;
}

// Unlike a hardware comparison tap, compare each of the four depths against
// the receiver plane at that texel's center, then interpolate visibility.
float planeShadowTap(vec2 receiver, vec2 offset, int layer, float depth, vec2 slope) {
    vec2 tap = receiver + offset;
    vec2 base = floor(tap);
    vec2 weight = fract(tap);
    // Gather at the center of the quad to avoid subtexel rounding selecting
    // a different quad. Reorder to (00, 10, 01, 11).
    vec2 uv = (base + 1.0) * shadows.shadow_params.y;
    vec4 depths = textureGather(uShadowMapsRegular, vec3(uv, float(layer))).wzxy;
    float z00 = depth + dot(base - receiver, slope);
    vec4 plane = z00 + vec4(0.0, slope.x, slope.y, slope.x + slope.y);
    vec4 blocked = vec4(greaterThan(depths, max(plane, vec4(0.0))));
    return mix(mix(blocked.x, blocked.y, weight.x), mix(blocked.z, blocked.w, weight.x), weight.y);
}

float shadowMargin() {
    int tier = int(global.shadow_params.x);
    // Include the half-texel support of each bilinear comparison.
    return shadows.shadow_params.y * (tier <= 1 ? 0.5 : (tier <= 4 ? 2.0 : (tier <= 9 ? 2.5 : 3.0)));
}

int selectShadowCascade(vec3 fragPosWorld, float cascadeDistance) {
    int preferred = cascadeDistance < shadows.cascade_splits[0] ? 0
                  : (cascadeDistance < shadows.cascade_splits[1] ? 1
                  : (cascadeDistance < shadows.cascade_splits[2] ? 2 : 3));
    float margin = shadowMargin();

    if (shadowProjInBounds(shadowProjCoords(fragPosWorld, preferred), margin)) return preferred;

    for (int offset = 1; offset < 4; offset++) {
        int layer = preferred + offset;
        if (layer < 4 && shadowProjInBounds(shadowProjCoords(fragPosWorld, layer), margin)) return layer;
    }

    for (int layer = preferred - 1; layer >= 0; layer--) {
        if (shadowProjInBounds(shadowProjCoords(fragPosWorld, layer), margin)) return layer;
    }
    return preferred;
}

float computeShadowFactor(vec3 projCoords, vec3 face, vec3 N, vec3 L, int layer) {
    int pcfSamples = int(global.shadow_params.x);

    float currentDepth = projCoords.z;
    float worldTexelSize = shadows.shadow_texel_sizes[layer];
    float depthSpan = max(shadows.shadow_depth_spans[layer], 0.0001);
    float uvTexelSize = shadows.shadow_params.y;
    
    // Standard orthographic cascades scale both light axes by 1/radius.
    // Undo that scale and solve N dot delta = 0 in light space. Use the
    // geometric face, never the material normal. Keep archived comparisons.
    float cosine = dot(face, L);
    if (global.water_projection.z > 0.5 && abs(cosine) > 0.001) {
        float radius = 0.5 * worldTexelSize / uvTexelSize;
        vec2 normalXY = (mat3(shadows.light_space_matrices[layer]) * face).xy * radius;
        vec2 slope = -normalXY * (worldTexelSize / (cosine * depthSpan));
        vec2 receiver = projCoords.xy / uvTexelSize - 0.5;
        // Project the device's subpixel rasterization error onto the depth axis.
        float rounding = dot(abs(slope), vec2(shadows.shadow_params.x));
        float depth = currentDepth + 0.02 * worldTexelSize / depthSpan + rounding;
        if (pcfSamples <= 1) {
            ivec2 texel = shadowTexelCoord(projCoords.xy);
            float plane = depth + dot(vec2(texel) - receiver, slope);
            return hardShadowCompareTexel(texel, layer, max(plane, 0.0));
        }
        int count = pcfSamples <= 4 ? 4 : (pcfSamples <= 9 ? 9 : 16);
        float sum = 0.0;
        for (int i = 0; i < count; i++) {
            vec2 offset = count == 4 ? pcfCross4[i] * 1.5 : poissonDisk16[i] * (count == 9 ? 2.0 : 2.5);
            sum += planeShadowTap(receiver, offset, layer, depth, slope);
        }
        return sum / float(count);
    }

    float NdotL = clamp(dot(N, L), 0.001, 1.0);
    float sinTheta = sqrt(1.0 - NdotL * NdotL);
    float tanTheta = sinTheta / NdotL;
    
    // Reverse-Z receiver bias. The shadow sampler uses GREATER_OR_EQUAL, so the
    // receiver reference moves slightly closer to the light (higher depth) to
    // avoid self-shadowing on coplanar surfaces.
    float biasTexels = 0.35 + 0.2 * min(tanTheta, 5.0);
    float bias = worldTexelSize * biasTexels / depthSpan;
    float compareDepth = min(currentDepth + bias, 1.0);

    if (pcfSamples <= 1) {
        return hardShadowCompareTexel(shadowTexelCoord(projCoords.xy), layer, compareDepth);
    }

    if (pcfSamples <= 4) {
        float shadow = 0.0;
        float radius = uvTexelSize * 1.5;
        for (int i = 0; i < 4; i++) {
            shadow += texture(uShadowMaps, vec4(projCoords.xy + pcfCross4[i] * radius, float(layer), compareDepth));
        }
        return 1.0 - (shadow / 4.0);
    }

    int tapCount = pcfSamples <= 9 ? 9 : 16;
    float radius = uvTexelSize * (tapCount == 9 ? 2.0 : 2.5);
    float shadow = 0.0;
    for (int i = 0; i < tapCount; i++) {
        shadow += texture(uShadowMaps, vec4(projCoords.xy + poissonDisk16[i] * radius, float(layer), compareDepth));
    }
    return 1.0 - (shadow / float(tapCount));
}

float computeShadowCascades(vec3 fragPosWorld, vec3 face, vec3 N, vec3 L, float cascadeDistance, int layer) {
    if (global.shadow_params.z <= 0.0) return 0.0;

    vec3 coords = shadowProjCoords(fragPosWorld, layer);
    if (!shadowProjInBounds(coords, shadowMargin())) return 0.0;
    float shadow = computeShadowFactor(coords, face, N, L, layer);
    
    // Cascade blending transition (only when enabled).
    // shadow_params.y is packed as 1.0 (on) or 0.0 (off) from ShadowConfig.cascade_blend.
    if (global.shadow_params.y > 0.0 && layer < 3) {
        float nextSplit = shadows.cascade_splits[layer];
        float blendThreshold = shadows.overlap_starts[layer + 1];
        if (cascadeDistance > blendThreshold && cascadeDistance < nextSplit) {
            vec3 nextCoords = shadowProjCoords(fragPosWorld, layer + 1);
            if (!shadowProjInBounds(nextCoords, shadowMargin())) return shadow;
            float blend = (cascadeDistance - blendThreshold) / (nextSplit - blendThreshold);
            float nextShadow = computeShadowFactor(nextCoords, face, N, L, layer + 1);
            shadow = mix(shadow, nextShadow, clamp(blend, 0.0, 1.0));
        }
    }
    return shadow;
}

// PBR functions
const float MAX_ENV_MIP_LEVEL = 8.0; 
const float SUN_IRRADIANCE = 3.0;
const float SUN_VOLUMETRIC_INTENSITY = 3.0;   
const vec3 IBL_CLAMP = vec3(3.0);             
const float VOLUMETRIC_DENSITY_FACTOR = 0.1;  
const float DIELECTRIC_F0 = 0.04;             
const float COOK_TORRANCE_DENOM_FACTOR = 4.0; 

float DistributionGGX(vec3 N, vec3 H, float roughness) {
    float a = roughness * roughness;
    float a2 = a * a;
    float NdotH = max(dot(N, H), 0.0);
    float NdotH2 = NdotH * NdotH;
    float nom = a2;
    float denom = (NdotH2 * (a2 - 1.0) + 1.0);
    denom = PI * denom * denom;
    return nom / max(denom, 0.001);
}

float GeometrySchlickGGX(float NdotV, float roughness) {
    float r = (roughness + 1.0);
    float k = (r * r) / 8.0;
    float nom = NdotV;
    float denom = NdotV * (1.0 - k) + k;
    return nom / max(denom, 0.001);
}

float GeometrySmith(vec3 N, vec3 V, vec3 L, float roughness) {
    float NdotV = max(dot(N, V), 0.0);
    float NdotL = max(dot(N, L), 0.0);
    float ggx2 = GeometrySchlickGGX(NdotV, roughness);
    float ggx1 = GeometrySchlickGGX(NdotL, roughness);
    return ggx1 * ggx2;
}

vec3 fresnelSchlick(float cosTheta, vec3 F0) {
    return F0 + (1.0 - F0) * pow(clamp(1.0 - cosTheta, 0.0, 1.0), 5.0);
}

vec2 SampleSphericalMap(vec3 v) {
    vec3 n = normalize(v);
    float phi = atan(n.z, n.x);
    float theta = acos(clamp(n.y, -1.0, 1.0));
    vec2 uv;
    uv.x = phi / (2.0 * PI) + 0.5;
    uv.y = theta / PI;
    return uv;
}

vec3 computeIBLAmbient(vec3 N, float roughness) {
    float envMipLevel = roughness * MAX_ENV_MIP_LEVEL;
    vec2 envUV = SampleSphericalMap(normalize(N));
    return textureLod(uEnvMap, envUV, envMipLevel).rgb;
}

// SH L1 constants for irradiance reconstruction
const float LPV_SH_C0 = 0.282095;
const float LPV_SH_C1 = 0.488603;

// Evaluate SH L1 irradiance for a given direction
float evaluateLPVSH(vec4 sh, vec3 dir) {
    return max(0.0, sh.x * LPV_SH_C0 + sh.y * LPV_SH_C1 * dir.x + sh.z * LPV_SH_C1 * dir.y + sh.w * LPV_SH_C1 * dir.z);
}

// Sample the native 3D LPV SH grid and reconstruct directional irradiance using surface normal.
vec3 sampleLPVAtlas(vec3 worldPos, vec3 normal) {
    if (global.lpv_params.x < 0.5) return vec3(0.0);

    float gridSize = max(global.lpv_params.w, 1.0);
    float cellSize = max(global.lpv_params.z, 0.001);
    vec3 local = (worldPos - global.lpv_origin.xyz) / cellSize;

    if (any(lessThan(local, vec3(0.0))) || any(greaterThanEqual(local, vec3(gridSize)))) {
        return vec3(0.0);
    }

    // Injection is at (cell + 0.5), already the hardware texel center.
    vec3 uvw = local / gridSize;

    // Sample 4 SH coefficients per color channel
    vec4 sh_r = texture(uLPVGrid, uvw);
    vec4 sh_g = texture(uLPVGridG, uvw);
    vec4 sh_b = texture(uLPVGridB, uvw);

    // SH encodes travel from source to receiver, opposite the facing normal.
    float irr_r = evaluateLPVSH(sh_r, -normal);
    float irr_g = evaluateLPVSH(sh_g, -normal);
    float irr_b = evaluateLPVSH(sh_b, -normal);

    // Clamp to prevent overexposure from accumulated SH values
    return clamp(vec3(irr_r, irr_g, irr_b) * global.lpv_params.y, vec3(0.0), vec3(2.0));
}

vec3 computeBRDF(vec3 albedo, vec3 N, vec3 V, vec3 L, float roughness) {
    vec3 H = normalize(V + L);
    vec3 F0 = mix(vec3(DIELECTRIC_F0), albedo, 0.0);
    float NDF = DistributionGGX(N, H, roughness);
    float G = GeometrySmith(N, V, L, roughness);
    vec3 F = fresnelSchlick(max(dot(H, V), 0.0), F0);
    vec3 numerator = NDF * G * F;
    float denominator = COOK_TORRANCE_DENOM_FACTOR * max(dot(N, V), 0.0) * max(dot(N, L), 0.0) + 0.001;
    vec3 specular = numerator / denominator;
    vec3 kD = (vec3(1.0) - F);
    return (kD * albedo / PI + specular);
}

float baselineOutdoorFactor(float skyLight) {
    return smoothstep(0.86, 0.98, clamp(skyLight, 0.0, 1.0));
}

struct SurfaceLight {
    vec3 direct;
    vec3 sky;
    vec3 block;
    vec3 bounce;
};

SurfaceLight computeTerrainLighting(vec3 albedo, vec3 N, vec3 V, vec3 L, float roughness,
                                    float totalShadow, float skyVisibility, float ao, float ssao) {
    SurfaceLight light;
    float outdoor = baselineOutdoorFactor(skyVisibility);
    float clear = global.sky_color.w;
    // The BRDF already contains the Lambert 1/pi. Cloud cover spreads the
    // remaining sunlight across the sky instead of keeping a hard key.
    vec3 sun = global.sun_color.rgb * global.params.w * SUN_IRRADIANCE * mix(0.24, 1.0, clear);
    light.direct = computeBRDF(albedo, N, V, L, roughness) * sun
                 * max(dot(N, L), 0.0) * (1.0 - totalShadow) * outdoor;

    // Treat the environment map (white by default) as a directional modifier,
    // not a second white sun. Diffuse light reaches recesses continuously,
    // without the outdoor gate used for direct sun.
    float up = N.y * 0.5 + 0.5;
    vec3 dome = mix(global.horizon_color.rgb, global.sky_color.rgb, 0.35 + 0.4 * up);
    // Compress the daylight range before applying voxel visibility: open
    // night surfaces stay above the AgX toe, sealed rooms still receive zero.
    vec3 fill = vec3(0.23, 0.27, 0.33) * sqrt(saturate(global.lighting.x))
              + dome * mix(0.46, 0.24, clear);
    vec3 environment = min(computeIBLAmbient(N, roughness), IBL_CLAMP);
    float access = skyVisibility * skyVisibility * mix(0.64, 1.0, up);

    // Vertex AO and SSAO often describe the same corner. Limit their combined
    // attenuation and leave the direct term (including highlights) alone.
    vec3 diffuse = albedo * ao * mix(0.45, 1.0, ssao);
    light.sky = diffuse * fill * environment * access;

    // Voxel levels encode distance, not radiance. Shape the peak once so
    // the color ratios survive falloff and even dim amber light stays warm.
    float peak = max(vBlockLight.r, max(vBlockLight.g, vBlockLight.b));
    light.block = diffuse * vBlockLight * (0.45 + 0.36 * peak);
    vec3 bounce = sampleLPVAtlas(absoluteWorldPos(vFragPosWorld), N);
    // Coarse LPV cells can straddle a wall. Only add voxel bounce where
    // the fine, occlusion-aware light field actually reaches the receiver.
    if (global.lighting.w > 0.5) bounce = min(bounce, 0.25 * vBlockLight);
    light.bounce = diffuse * bounce;
    return light;
}

// Henyey-Greenstein Phase Function for Mie Scattering (Phase 4)
float henyeyGreensteinVol(float g, float cosTheta) {
    float g2 = g * g;
    return (1.0 - g2) / (4.0 * PI * pow(max(1.0 + g2 - 2.0 * g * cosTheta, 0.01), 1.5));
}

vec4 computeVolumetric(vec3 rayStart, vec3 rayEnd, float dither) {
    if (global.volumetric_params.x < 0.5) return vec4(0.0, 0.0, 0.0, 1.0);
    vec3 rayDir = rayEnd - rayStart;
    float totalDist = length(rayDir);
    rayDir /= totalDist;
    float maxDist = min(totalDist, 180.0); 
    int steps = 16; 
    float stepSize = maxDist / float(steps);
    float cosTheta = dot(rayDir, normalize(global.sun_dir.xyz));
    float phase = henyeyGreensteinVol(global.volumetric_params.w, cosTheta);
    vec3 sunColor = global.sun_color.rgb * global.params.w * SUN_VOLUMETRIC_INTENSITY / PI;
    vec3 accumulatedScattering = vec3(0.0);
    float transmittance = 1.0;
    float density = global.volumetric_params.y * VOLUMETRIC_DENSITY_FACTOR;
    for (int i = 0; i < steps; i++) {
        float d = (float(i) + dither) * stepSize;
        vec3 p = rayStart + rayDir * d;
        float worldY = p.y + global.cam_pos.y;
        float heightFactor = exp(-max(worldY, 0.0) * 0.05);
        float stepDensity = density * heightFactor;
        if (stepDensity > 0.0001) {
            float shadow = getVolShadow(p, d);
            vec3 stepScattering = sunColor * phase * stepDensity * shadow * stepSize;
            accumulatedScattering += stepScattering * transmittance;
            transmittance *= exp(-stepDensity * stepSize);
            if (transmittance < 0.01) break;
        }
    }
    return vec4(accumulatedScattering, transmittance);
}

void main() {
    vec2 receiverSlope = waterReceiverSlope();
    // Evaluate before divergent branches or cutout discard. Packed lighting
    // normals lose enough precision to tilt a grazing diagonal receiver.
    vec3 plane = cross(dFdx(vFragPosWorld), dFdy(vFragPosWorld));
    vec3 face = plane * inversesqrt(max(dot(plane, plane), 1e-30));
    // The sun and stars need the unjittered pixel footprint even on a
    // partially discarded quad at the stream boundary.
    vec3 skyRay = normalize(vFragPosWorld * gl_FragCoord.w + global.sky_ray_offset.xyz);
    float skyPixel = skyFootprint(skyRay);
    vec3 color;
    float outputAlpha = 1.0;
    const float AO_FADE_DISTANCE = 128.0;
    const float TEXTURE_FADE_START = 32.0;
    const float TEXTURE_FADE_END = 128.0;
    float viewDistance = length(vFragPosWorld);
    float textureDetail = 1.0 - smoothstep(TEXTURE_FADE_START, TEXTURE_FADE_END, viewDistance);

    AtlasUV uv = cutoutUV(vTileID, vTexCoord);

    // Depth testing can hide any subset of this primitive, even when a
    // foreground bank is drawn later. Never average dry and wet samples
    // into one fragment. Only mixed pixels need the second lighting pass.
    float entry = waterEntryWeight(vFragPosWorld, vViewDepth, false);
    int samples = int(abs(global.horizon_color.w));
    // Classify the same slots in both draws, even if early depth rejection
    // changes the invocation's input mask. Raster coverage still intersects
    // the output mask in fixed function.
    int mask = samples > 0 && samples < 32 ? (1 << samples) - 1 : -1;
    int dry = 0;
    if (entry > 0.0 && samples > 0) dry = waterDrySamples(vViewDepth, receiverSlope);
    if (model_data.dry_samples > 0.5) {
        if (dry == 0 || dry == mask) discard;
        mask = dry;
        entry = 0.0;
    } else if (dry == mask) {
        entry = 0.0;
    } else {
        mask &= ~dry;
    }
    gl_SampleMask[0] = mask;
    mask &= gl_SampleMaskIn[0];

    // The mirrored eye is below the water. Don't let the bed or submerged
    // banks occlude the reflected sky and above-water geometry.
    float mirrorPlane = global.water_projection.w;
    if (mirrorPlane < 0.0 && vFragPosWorld.y < mirrorPlane) discard;

    bool isCloud = vCloud > 0.5;
    vec3 N = normalize(vNormal);
    vec4 normalMapSample = vec4(0.5, 0.5, 1.0, 0.0);
    if (!isCloud && global.lighting.z > 0.5 && global.pbr_params.x > 1.5 && textureDetail > 0.2) {
        normalMapSample = atlasSample(uNormalMap, uv, global.render_flags.x);
        vec3 T = normalize(vTangent - N * dot(N, vTangent));
        float handedness = dot(cross(N, T), vBitangent) < 0.0 ? -1.0 : 1.0;
        mat3 TBN = mat3(T, normalize(cross(N, T)) * handedness, N);
        vec3 mappedNormal = normalize(TBN * (normalMapSample.rgb * 2.0 - 1.0));
        N = normalize(mix(N, mappedNormal, textureDetail));
    }

    vec3 L = normalize(global.sun_dir.xyz);
    float skyVisibility = clamp(vSkyLight, 0.0, 1.0);
    float atmosphericVisibility = skyVisibilityFactor(skyVisibility);
    float cascadeDistance = max(vViewDepth, 0.0);
    // Cascade selection projects into up to four shadow maps. Only the
    // cascade diagnostics still need that work when shadow strength is zero.
    bool inspectCascades = global.viewport_size.z > 0.5 &&
        global.viewport_size.w >= DEBUG_CASCADE_INDEX - 0.5 &&
        global.viewport_size.w < DEBUG_SEAM_DIAG + 0.5;
    int layer = 0;
    float shadowFactor = 0.0;
    if (global.shadow_params.z > 0.0 || inspectCascades) {
        layer = selectShadowCascade(vFragPosWorld, cascadeDistance);
        shadowFactor = computeShadowCascades(vFragPosWorld, face, N, L, cascadeDistance, layer);
        shadowFactor *= 1.0 - smoothstep(shadows.fade_params.x, shadows.fade_params.y, cascadeDistance);
        if (isCloud) shadowFactor = 0.0;
    }
    
    float totalShadow = shadowFactor * clamp(global.shadow_params.z, 0.0, 1.0);

    float ssao = 1.0;
    if (global.pbr_params.w > 0.0) {
        ssao = mix(1.0, texture(uSSAOMap, gl_FragCoord.xy / global.viewport_size.xy).r, global.pbr_params.w);
    }
    float ao = mix(1.0, vAO, mix(0.62, 0.05, clamp(viewDistance / AO_FADE_DISTANCE, 0.0, 1.0)));

    vec3 albedo = vColor;
    vec3 texColor = vec3(1.0);
    float roughness = 0.85;
    if (!isCloud && global.lighting.y > 0.5) {
        // Keep the same binary coverage as depth and shadow draws.
        vec4 mask = atlasCutout(uTexture, uv, vTileID);
        outputAlpha = mask.a;
        vec4 diffuse = atlasSample(uTexture, uv, global.render_flags.x);
        vec3 visible = mask.rgb / mask.a;
        texColor = diffuse.a > 0.0 ? diffuse.rgb / diffuse.a : visible;
        albedo = texColor * vColor;
        if (textureDetail < 1.0)
            albedo = mix(sampleTileAverage(uv, visible) * vColor, albedo, textureDetail);
        if (global.lighting.z > 0.5 && global.pbr_params.x > 0.5) {
            roughness = atlasSample(uRoughnessMap, uv, global.render_flags.x).r;
        }
    }
    vec3 V = normalize(-vFragPosWorld);
    SurfaceLight light = computeTerrainLighting(albedo, N, V, L, clamp(roughness, 0.05, 1.0),
                                                totalShadow, skyVisibility, ao, ssao);
    color = light.direct + light.sky + light.block + light.bounce;

    if (global.volumetric_params.x > 0.5) {
        float shaftDither = interleavedGradientNoise(gl_FragCoord.xy + vec2(global.params.x));
        if (atmosphericVisibility > 0.01) {
            vec4 volumetric = computeVolumetric(vec3(0.0), vFragPosWorld, shaftDither);
            volumetric.rgb *= atmosphericVisibility;
            color = color * volumetric.a + volumetric.rgb;
        }
    }

    if (global.params.z > 0.5) {
        float rawFog = clamp(1.0 - exp(-viewDistance * global.params.y), 0.0, 1.0);
        float fogFactor = rawFog * rawFog * 0.72 * atmosphericVisibility;
        color = mirrorPlane < 0.0 ? mix(color, global.fog_color.rgb, fogFactor)
                                  : edgeFog(color, vFragPosWorld, fogFactor, skyRay, skyPixel, mask);
    }

    if (entry > 0.0) {
        float transmission = waterTransmission(viewDistance * entry);
        float light_level = clamp(global.lighting.x + vSkyLight * global.params.w * 0.25, 0.1, 1.0);
        float edge = global.params.z > 0.5 ? streamEdge(vFragPosWorld.xz, global.fog_color.w) : 0.0;
        float absorption = (1.0 - transmission) * (1.0 - edge);
        color = mix(color, waterTint(transmission) * light_level, absorption);
    }

    float debugChannel = global.viewport_size.w;
    if (global.viewport_size.z > 0.5 && debugChannel > 0.5) {
        if (debugChannel < DEBUG_SHADOW_FACTOR + 0.5) {
            color = vec3(clamp(shadowFactor, 0.0, 1.0));
        } else if (debugChannel < DEBUG_CASCADE_INDEX + 0.5) {
            color = (layer == 0) ? vec3(1.0, 0.2, 0.2)
                  : (layer == 1) ? vec3(0.2, 1.0, 0.2)
                  : (layer == 2) ? vec3(0.2, 0.4, 1.0)
                  : vec3(0.8, 0.3, 1.0);
        } else if (debugChannel < DEBUG_CASTER_COVERAGE + 0.5) {
            vec3 projCoords = shadowProjCoords(vFragPosWorld, layer);
            bool inBounds = shadowProjInBounds(projCoords, shadowMargin());
            float mapDepth = inBounds ? fetchShadowDepthNearest(projCoords.xy, layer) : 0.0;
            float fragDepth = projCoords.z;
            float hasCaster = (mapDepth > 0.001) ? 1.0 : 0.0;
            float isInShadow = (mapDepth > fragDepth + 0.0001) ? 1.0 : 0.0;
            color = inBounds ? vec3(hasCaster * 0.3, isInShadow * 0.5 + 0.2, mapDepth) : vec3(1.0, 0.0, 1.0);
        } else if (debugChannel < DEBUG_SEAM_DIAG + 0.5) {
            float nextSplit = shadows.cascade_splits[layer];
            float blendStart = layer < 3 ? shadows.overlap_starts[layer + 1] : nextSplit;
            float distToSplit = abs(cascadeDistance - nextSplit) / max(nextSplit, 0.01);
            float inBlend = (cascadeDistance > blendStart && layer < 3) ? (cascadeDistance - blendStart) / max(nextSplit - blendStart, 0.01) : 0.0;
            float splitLine = 1.0 - smoothstep(0.0, 0.05, distToSplit);
            color = vec3(splitLine, distToSplit * 2.0, clamp(inBlend, 0.0, 1.0));
        } else if (debugChannel < DEBUG_TILE_ID + 0.5) {
            if (vTileID < 0) {
                color = vec3(1.0, 0.0, 1.0);
            } else if (vTileID == 0) {
                color = vec3(1.0, 1.0, 1.0);
            } else {
                float tid = float(vTileID & 255);
                color = vec3(fract(tid * 0.618), fract(tid * 0.381), fract(tid * 0.236));
            }
        } else if (debugChannel < DEBUG_TEX_COLOR + 0.5) {
            if (isCloud || global.lighting.y <= 0.5)
                texColor = atlasColor(uTexture, uv, global.render_flags.x);
            color = texColor;
        } else if (debugChannel < DEBUG_DIRECT_KEY + 0.5) {
            color = light.direct;
        } else if (debugChannel < DEBUG_SKY_FILL + 0.5) {
            color = light.sky;
        } else if (debugChannel < DEBUG_BLOCK_LIGHT + 0.5) {
            color = clamp(vBlockLight, 0.0, 1.0);
        } else if (debugChannel < DEBUG_OUTDOOR_FACTOR + 0.5) {
            color = vec3(baselineOutdoorFactor(skyVisibility));
        } else if (debugChannel < DEBUG_SKYLIGHT + 0.5) {
            color = vec3(clamp(vSkyLight, 0.0, 1.0));
        } else if (debugChannel < DEBUG_AMBIENT_OCCLUSION + 0.5) {
            color = vec3(clamp(vAO, 0.0, 1.0));
        } else if (debugChannel < DEBUG_LPV + 0.5) {
            color = light.bounce;
        } else if (debugChannel < DEBUG_SSAO + 0.5) {
            color = vec3(ssao);
        } else if (debugChannel < DEBUG_BLOCK_FILL + 0.5) {
            color = light.block;
        }
    }

    if (mirrorPlane < 0.0) {
        // Fade opaque hits to the reflected sky in water, not this camera's
        // background. Premultiply coverage for bilinear filtering at edges.
        outputAlpha = global.params.z > 0.5 ? 1.0 - streamEdge(vFragPosWorld.xz, global.fog_color.w) : 1.0;
        color *= outputAlpha;
    }
    FragColor = vec4(color, outputAlpha);
}
