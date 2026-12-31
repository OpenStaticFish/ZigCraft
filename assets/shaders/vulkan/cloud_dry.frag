#version 450
#extension GL_GOOGLE_include_directive : require
#define CLOUD_DRY
#include "cloud_layer.glsl"
layout(set = 0, binding = 2) uniform sampler2D sceneDepth;

void main() {
    front = cloudContribution(texelFetch(sceneDepth, ivec2(gl_FragCoord.xy), 0).r);
}
