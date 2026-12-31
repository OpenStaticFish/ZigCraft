#version 450
#extension GL_GOOGLE_include_directive : require
#include "atlas.glsl"

layout(location = 1) flat in vec3 vNormal;
layout(location = 2) in vec2 vTexCoord;
layout(location = 3) flat in int vTileID;
layout(location = 9) in vec3 vTangent;
layout(location = 10) in vec3 vBitangent;
layout(location = 12) in vec4 vClipPosCurrent;
layout(location = 13) in vec4 vClipPosPrev;
layout(location = 14) in vec2 vHorizontal;

layout(location = 0) out vec3 outNormal;
layout(location = 1) out vec2 outVelocity;

layout(set = 0, binding = 1) uniform sampler2D uTexture;
layout(set = 0, binding = 6) uniform sampler2D uNormalMap;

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
    vec4 lpv_params;
    vec4 lpv_origin;
} global;
#include "stream_edge.glsl"

void main() {
    vec3 N = normalize(vNormal);
    AtlasUV uv = atlasUV(vTileID, vTexCoord);
    if (atlasPoint(uTexture, uv).a < 0.1) discard;

    if (global.lighting.z > 0.5 && global.pbr_params.x > 1.5) {
        vec3 normalMapValue = atlasSample(uNormalMap, uv, global.render_flags.x).rgb * 2.0 - 1.0;
        mat3 TBN = mat3(normalize(vTangent), normalize(vBitangent), N);
        N = normalize(TBN * normalMapValue);
    }

    // Convert normal from [-1, 1] to [0, 1] for storage in UNORM texture
    outNormal = N * 0.5 + 0.5;
    
    // Calculate velocity (screen-space motion vectors)
    vec2 ndcCurrent = vClipPosCurrent.xy / vClipPosCurrent.w;
    vec2 ndcPrev = vClipPosPrev.xy / vClipPosPrev.w;
    
    // Velocity in NDC space [-2, 2] -> store as is for RG16F texture
    // Divide by 2 to get UV-space velocity [-1, 1]
    outVelocity = (ndcCurrent - ndcPrev) * 0.5;
    // Fully faded terrain uses the same stationary history sample as sky.
    if (global.params.z > 0.5) outVelocity *= 1.0 - streamEdge(vHorizontal, global.fog_color.w);
}
