#version 450
#extension GL_GOOGLE_include_directive : require

layout(push_constant) uniform WaterContact {
    layout(offset = 80) float use_prepass;
} contact;

#include "water_main.glsl"
