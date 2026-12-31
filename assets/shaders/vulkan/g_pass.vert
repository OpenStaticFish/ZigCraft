#version 450
#extension GL_GOOGLE_include_directive : require
#include "terrain_vertex.glsl"

layout(location = 0) in vec3 aPos;
layout(location = 1) in uint aNormal;
layout(location = 2) in vec2 aTexCoord;
layout(location = 3) in uint aPackedMeta;

layout(location = 1) flat out vec3 vNormal;
layout(location = 2) out vec2 vTexCoord;
layout(location = 3) flat out int vTileID;
layout(location = 9) out vec3 vTangent;
layout(location = 10) out vec3 vBitangent;
layout(location = 12) out vec4 vClipPosCurrent;
layout(location = 13) out vec4 vClipPosPrev;
layout(location = 14) out vec2 vHorizontal;

void main() {
    mat4 model = terrainModel();
    vec4 worldPos = model * vec4(aPos, 1.0);
    vHorizontal = worldPos.xz;
    gl_Position = terrainClip(global.view_proj, worldPos);
    vClipPosCurrent = gl_Position;
    vClipPosPrev = terrainClip(global.view_proj_prev, worldPos);
    vTileID = int(aPackedMeta & 0xFFFFu);
    terrainBasis(aNormal, vTileID, model, vNormal, vTangent, vBitangent);
    vTexCoord = aTexCoord;
}
