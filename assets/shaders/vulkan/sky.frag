#version 450
#extension GL_GOOGLE_include_directive : require

layout(location = 0) in vec3 vWorldDir;
layout(location = 0) out vec4 FragColor;

layout(push_constant) uniform SkyPC {
    vec4 cam_forward;
    vec4 cam_right;
    vec4 cam_up;
    vec4 sun_dir;
    vec4 sky_color; // linear zenith, clear-sky transmission
    vec4 horizon_color;
    vec4 params; // aspect, tanHalfFov, sunIntensity, moonIntensity
    vec4 time;
} pc;

layout(set = 0, binding = 0) uniform GlobalUniforms {
    mat4 view_proj;
    mat4 view_proj_prev;
    vec4 cam_pos;
    vec4 sun_dir;
    vec4 sun_color;
    vec4 fog_color;
    vec4 reserved0;
    vec4 params;
    vec4 lighting;
    vec4 render_flags;
    vec4 shadow_params;
    vec4 pbr_params;
    vec4 volumetric_params;
    vec4 viewport_size;
} global;

#include "sky_background.glsl"

void main() {
    vec3 dir = normalize(vWorldDir);
    FragColor = vec4(skyBackground(dir, pc.horizon_color.rgb, pc.sky_color,
        pc.time.z, normalize(pc.sun_dir.xyz), global.sun_color.rgb * pc.params.z,
        pc.params.w, starFootprint(dir)), 1.0);
}
