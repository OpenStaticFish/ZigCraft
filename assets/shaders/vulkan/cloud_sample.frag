#version 450
#extension GL_GOOGLE_include_directive : require
#define CLOUD_SAMPLE
#include "cloud_layer.glsl"
layout(set = 0, binding = 1) uniform sampler2DMS waterDepth;
layout(set = 0, binding = 2) uniform sampler2DMS sceneDepth;

void main() {
    ivec2 pixel = ivec2(gl_FragCoord.xy);
    accumulateCloud(texelFetch(waterDepth, pixel, gl_SampleID).r, texelFetch(sceneDepth, pixel, gl_SampleID).r);
}
