#version 450
#extension GL_GOOGLE_include_directive : require

layout(push_constant) uniform WaterContact {
    layout(offset = 80) float valid;
} contact;
layout(set = 0, binding = 17) uniform sampler2D uOpaqueDepth;

#include "water_main.glsl"
