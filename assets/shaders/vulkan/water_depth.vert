#version 450
#extension GL_GOOGLE_include_directive : require
#include "terrain_vertex.glsl"
layout(location = 0) in vec3 aPos;
void main() {
    gl_Position = terrainClip(global.view_proj, terrainModel() * vec4(aPos, 1.0));
}
