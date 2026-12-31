#version 450
#extension GL_GOOGLE_include_directive : require
#define CLOUD_DRY
#include "cloud_layer.glsl"

void main() {
    front = cloudContribution();
}
