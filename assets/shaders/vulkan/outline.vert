#version 450
#extension GL_GOOGLE_include_directive : require
#include "terrain_vertex.glsl"

layout(location = 0) in vec3 aPos;
layout(location = 1) in uint aColor;
layout(location = 0) out vec3 vColor;

void main() {
    gl_Position = terrainClip(global.view_proj, terrainModel() * vec4(aPos, 1.0));
    vColor = terrainTint(aColor);
}
