#version 450
#extension GL_GOOGLE_include_directive : require
layout(location = 0) in vec2 uv;
layout(location = 0) out vec4 FragColor;
layout(set = 0, binding = 0) uniform sampler2DMS cloudColor;
layout(set = 0, binding = 1) uniform sampler2DMS rearColor;
layout(set = 0, binding = 2) uniform sampler2DMS waterDepth;
#define textureSizeCloud textureSize(cloudColor)
#include "cloud_resolve.glsl"

void main() {
    ivec2 pixel = ivec2(uv * vec2(textureSize(cloudColor)));
    FragColor = resolveCloud(texelFetch(cloudColor, pixel, gl_SampleID), pixel, gl_SampleID);
}
