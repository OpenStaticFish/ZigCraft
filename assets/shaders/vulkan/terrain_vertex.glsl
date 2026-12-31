// Shared vertex transforms for terrain, geometry and selection. Keep the
// current clip position identical for the depth and color passes.
layout(set = 0, binding = 0) uniform GlobalUniforms {
    mat4 view_proj;
    mat4 view_proj_prev;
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

struct InstanceData {
    mat4 model;
};

layout(set = 0, binding = 5) readonly buffer InstanceBuffer {
    InstanceData instances[];
} instance_buf;

layout(push_constant) uniform ModelUniforms {
    mat4 model;
    vec4 color_override;
} model_data;

vec3 decodeColor(uint c) {
    return vec3(
        float(c & 0xFFu) / 255.0,
        float((c >> 8u) & 0xFFu) / 255.0,
        float((c >> 16u) & 0xFFu) / 255.0
    );
}

vec3 decodeNormal(uint packed) {
    vec2 oct = unpackSnorm2x16(packed);
    float px = oct.x;
    float py = oct.y;
    float pz = 1.0 - abs(px) - abs(py);
    if (pz < 0.0) {
        float orig_px = px;
        px = (1.0 - abs(py)) * (px >= 0.0 ? 1.0 : -1.0);
        py = (1.0 - abs(orig_px)) * (py >= 0.0 ? 1.0 : -1.0);
    }
    return normalize(vec3(px, py, pz));
}

mat4 terrainModel() {
    // Negative selects indirect instances. Direct draws use 1 for
    // preoriented normals and 2 for local normals.
    if (model_data.color_override.w < 0.0) {
        return instance_buf.instances[gl_InstanceIndex].model;
    }
    return model_data.model;
}

vec3 terrainTint(uint color) {
    vec3 tint = model_data.color_override.w < 0.0 ? vec3(1.0) : model_data.color_override.xyz;
    return decodeColor(color) * tint;
}

vec4 terrainClip(mat4 projection, vec4 worldPos) {
    vec4 clip = projection * worldPos;
    clip.y = -clip.y;
    return clip;
}

#include "leaf.glsl"

void terrainBasis(uint packedNormal, int tile, mat4 model, out vec3 normal, out vec3 tangent, out vec3 bitangent) {
    vec3 decodedNormal = decodeNormal(packedNormal);
    normal = decodedNormal;
    vec3 absNormal = abs(decodedNormal);
    if (leafTile(tile)) {
        // Gradients of the folded projection in greedy.rs (scale cancels).
        // Follow increasing U at constant V, including on mirrored faces.
        // OpenGL normal-map green points up, opposite image V.
        const vec3 du = vec3(13.0, -3.0, -11.0);
        const vec3 dv = vec3(4.0, -13.0, 9.0);
        vec3 alongU = normalize(cross(normal, dv));
        tangent = alongU * sign(dot(alongU, du));
        bitangent = cross(normal, alongU);
    } else if (absNormal.y > 0.9) {
        tangent = vec3(1.0, 0.0, 0.0);
        bitangent = vec3(0.0, 0.0, decodedNormal.y > 0.0 ? 1.0 : -1.0);
    } else if (absNormal.x > 0.9) {
        tangent = vec3(0.0, 0.0, decodedNormal.x > 0.0 ? -1.0 : 1.0);
        bitangent = vec3(0.0, 1.0, 0.0);
    } else {
        tangent = vec3(decodedNormal.z > 0.0 ? 1.0 : -1.0, 0.0, 0.0);
        bitangent = vec3(0.0, 1.0, 0.0);
    }

    // Pick the texture axes in local space before rotating the surface.
    // Positions and vectors share the model's linear transform. Normals use
    // its inverse transpose so nonuniformly scaled actors remain perpendicular.
    if (model_data.color_override.w > 1.5) {
        mat3 basis = mat3(model);
        if (abs(determinant(basis)) > 1e-12) {
            normal = normalize(transpose(inverse(basis)) * decodedNormal);
            tangent = normalize(basis * tangent);
            bitangent = normalize(basis * bitangent);
        }
    }
}
