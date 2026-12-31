#version 450
#extension GL_GOOGLE_include_directive : require
#include "cloud_layer.glsl"
layout(set = 0, binding = 1) uniform sampler2DMS waterDepth;
layout(push_constant) uniform Coverage { layout(offset = 80) int index; } pc;

void main() {
    gl_SampleMask[0] = 1 << pc.index;
    accumulateCloud(texelFetch(waterDepth, ivec2(gl_FragCoord.xy), pc.index).r);
}
