#version 450
#extension GL_GOOGLE_include_directive : require
#include "terrain_vertex.glsl"
layout(location = 0) in vec3 aPos;
layout(location = 1) in uint aNormal;
layout(location = 2) in uint aBlockLight;

void main() {
    vec4 position = terrainModel() * vec4(aPos, 1.0);
    // Match water.frag's exit test. Each planar voxel face has one outward
    // normal; collapse entry faces outside the clip volume before rasterizing.
    bool lava = (aBlockLight & (1u << 24)) != 0u; // Vertex::LAVA_FLAG
    gl_Position = !lava && dot(decodeNormal(aNormal), position.xyz) > 0.0
        ? terrainClip(global.view_proj, position)
        : vec4(0.0, 0.0, -1.0, 1.0);
}
