#version 450
#extension GL_GOOGLE_include_directive : require
#include "cloud_layer.glsl"
layout(set = 0, binding = 1) uniform sampler2D waterDepth;
layout(set = 0, binding = 2) uniform sampler2D sceneDepth;

void main() {
    ivec2 pixel = ivec2(gl_FragCoord.xy);
    accumulateCloud(texelFetch(waterDepth, pixel, 0).r, texelFetch(sceneDepth, pixel, 0).r);
}
