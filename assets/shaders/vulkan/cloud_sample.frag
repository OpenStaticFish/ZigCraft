#version 450
#extension GL_GOOGLE_include_directive : require
#include "cloud_layer.glsl"
layout(set = 0, binding = 1) uniform sampler2DMS waterDepth;

void main() {
    accumulateCloud(texelFetch(waterDepth, ivec2(gl_FragCoord.xy), gl_SampleID).r);
}
