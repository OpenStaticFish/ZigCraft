#version 450
#extension GL_GOOGLE_include_directive : require
#include "terrain_vertex.glsl"

layout(location = 0) in vec3 aPos;
layout(location = 1) in uint aColor;
layout(location = 2) in uint aNormal;
layout(location = 3) in vec2 aTexCoord;
layout(location = 4) in uint aPackedMeta;
layout(location = 5) in uint aBlockLight;

layout(location = 0) out vec3 vColor;
layout(location = 1) flat out vec3 vNormal;
layout(location = 2) out vec2 vTexCoord;
layout(location = 3) flat out int vTileID;
layout(location = 4) out float vDistance;
layout(location = 5) out float vSkyLight;
layout(location = 6) out vec3 vBlockLight;
layout(location = 7) out vec3 vFragPosWorld;
layout(location = 8) out float vViewDepth;
layout(location = 9) out vec3 vTangent;
layout(location = 10) out vec3 vBitangent;
layout(location = 11) out float vAO;
layout(location = 12) out vec4 vClipPosCurrent;
layout(location = 13) out vec4 vClipPosPrev;
layout(location = 15) out float vCloud;

void main() {
    mat4 model = terrainModel();
    vec4 worldPos = model * vec4(aPos, 1.0);
    gl_Position = terrainClip(global.view_proj, worldPos);
    vClipPosCurrent = gl_Position;
    vClipPosPrev = terrainClip(global.view_proj_prev, worldPos);

    vTileID = int(aPackedMeta & 0xFFFFu);
    terrainBasis(aNormal, vTileID, model, vNormal, vTangent, vBitangent);
    vColor = terrainTint(aColor);
    vTexCoord = aTexCoord;
    vSkyLight = float((aPackedMeta >> 16u) & 0xFFu) / 255.0;
    vAO = float((aPackedMeta >> 24u) & 0xFFu) / 255.0;
    vBlockLight = decodeColor(aBlockLight);
    vCloud = float((aBlockLight >> 24u) & 0xFFu) / 255.0;
    vDistance = length(worldPos.xyz);
    vFragPosWorld = worldPos.xyz;
    // Clip W is positive forward distance with the reverse-Z projection.
    vViewDepth = gl_Position.w;
}
