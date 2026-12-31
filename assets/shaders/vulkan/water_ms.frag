#version 450
#extension GL_GOOGLE_include_directive : require

#define WATER_MS_CONTACT
layout(set = 0, binding = 17) uniform sampler2DMS uOpaqueSamples;

#include "water_main.glsl"
