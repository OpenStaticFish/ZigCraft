#version 450
#extension GL_GOOGLE_include_directive : require
#define CLOUD_DRY
#define CLOUD_SAMPLE
#include "cloud_layer.glsl"
layout(set = 0, binding = 2) uniform sampler2DMS sceneDepth;

void main() {
    front = cloudContribution(texelFetch(sceneDepth, ivec2(gl_FragCoord.xy), gl_SampleID).r);
}
