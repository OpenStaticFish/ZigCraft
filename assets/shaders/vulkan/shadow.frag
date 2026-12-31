#version 450
#extension GL_GOOGLE_include_directive : require
#include "atlas.glsl"

layout(location = 0) in vec2 vTexCoord;
layout(location = 1) flat in int vTileID;

layout(set = 0, binding = 1) uniform sampler2D uTexture;

const float CUTOUT_ALPHA = 0.1;

void main() {
    AtlasUV uv = atlasUV(vTileID, vTexCoord);
    if (vTileID >= 0 && atlasPoint(uTexture, uv).a < CUTOUT_ALPHA) discard;
}
