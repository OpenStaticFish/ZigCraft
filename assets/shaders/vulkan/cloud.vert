#version 450
#extension GL_GOOGLE_include_directive : require
#include "terrain_vertex.glsl"

layout(location = 0) in vec3 aPos;
layout(location = 1) in uint aColor;
layout(location = 2) in uint aNormal;
layout(location = 3) in uint aBlockLight;

layout(location = 0) out vec3 position;
layout(location = 2) flat out vec3 material;
layout(location = 3) flat out vec3 color;
layout(location = 4) flat out vec3 horizon;
layout(location = 5) flat out vec2 weather;
layout(location = 6) flat out vec4 occlusion;

void main() {
    vec4 world = terrainModel() * vec4(aPos, 1.0);
    gl_Position = terrainClip(global.view_proj, world);
    position = world.xyz;
    occlusion = vec4(global.reserved0.xy, global.params.z * global.fog_color.w, float(gl_InstanceIndex));
    vec3 normal = decodeNormal(aNormal);
    material = decodeColor(aBlockLight);
    vec3 tint = terrainTint(aColor);
    weather = tint.rg;
    horizon = global.fog_color.rgb;
    float facing = max(dot(normal, normalize(global.sun_dir.xyz)), 0.0);
    float light = tint.b + max(-normal.y, 0.0) * 0.18 * material.r;
    vec3 ambient = horizon * vec3(0.78, 0.88, 1.0);
    vec3 direct = global.sun_color.rgb * global.params.w * (0.28 + 0.68 * facing);
    color = (ambient + direct) * light * (1.0 - 0.42 * smoothstep(0.45, 0.85, weather.x));
}
