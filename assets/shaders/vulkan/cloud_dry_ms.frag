#version 450
#extension GL_GOOGLE_include_directive : require
#define CLOUD_DRY
#include "cloud_layer.glsl"
layout(set = 0, binding = 2) uniform sampler2DMS sceneDepth;

void main() {
    int index = int(occlusion.w);
    gl_SampleMask[0] = 1 << index;
    front = cloudContribution(texelFetch(sceneDepth, ivec2(gl_FragCoord.xy), index).r);
}
