#version 450
#extension GL_GOOGLE_include_directive : require
#define CLOUD_DRY
#include "cloud_layer.glsl"
layout(set = 0, binding = 2) uniform sampler2DMS sceneDepth;

void main() {
    int index = int(occlusion.w);
    // Vulkan standard sample locations relative to the pixel center. Both
    // reverse Z and the world ray per unit clip W are screen-linear.
    const vec2 offsets[4] = vec2[4](vec2(-1, -3), vec2(3, -1), vec2(-3, 1), vec2(1, 3));
    vec2 offset = textureSamples(sceneDepth) == 2
        ? vec2(index == 0 ? 0.25 : -0.25) : offsets[index] / 8.0;
    vec4 plane = vec4(position * gl_FragCoord.w, gl_FragCoord.z);
    vec4 atSample = plane + dFdx(plane) * offset.x + dFdy(plane) * offset.y;
    gl_SampleMask[0] = 1 << index;
    float depth = texelFetch(sceneDepth, ivec2(gl_FragCoord.xy), index).r;
    front = cloudContribution(depth, atSample.w, atSample.xyz, atSample.xyz * viewDepth(atSample.w));
}
