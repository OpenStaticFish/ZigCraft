#version 450
#extension GL_GOOGLE_include_directive : require

layout(location = 0) in vec2 uv;
layout(location = 0) out vec4 FragColor;
layout(set = 0, binding = 0) uniform sampler2D cloudColor;
layout(set = 0, binding = 1) uniform sampler2D rearColor;
layout(set = 0, binding = 2) uniform sampler2D waterDepth;
#define textureSizeCloud textureSize(cloudColor, 0)
#include "cloud_resolve.glsl"

void main() {
    ivec2 pixel = ivec2(uv * vec2(textureSizeCloud));
    FragColor = resolveCloud(texelFetch(cloudColor, pixel, 0), pixel, 0);
}
