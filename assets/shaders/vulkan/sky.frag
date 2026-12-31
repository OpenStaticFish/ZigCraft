#version 450
#extension GL_GOOGLE_include_directive : require

layout(location = 0) in vec3 vWorldDir;
layout(location = 1) flat in int vSample;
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
    vec4 water_projection;
    vec4 params;
    vec4 lighting;
    vec4 render_flags;
    vec4 shadow_params;
    vec4 pbr_params;
    vec4 volumetric_params;
    vec4 viewport_size;
    vec4 lpv_params;
    vec4 lpv_origin;
    vec4 sky_color;
    vec4 sky_ray_offset;
    vec4 horizon_color;
    vec4 water_bottom;
    vec4 water_top;
} global;

#include "sky_background.glsl"

void main() {
    vec3 dir = normalize(vWorldDir);
    float footprint = skyFootprint(dir);
    bool split = global.params.z > 0.5 && global.water_top != global.water_bottom
              && abs(global.horizon_color.w) > 1.0;
    int mask = split ? 1 << vSample : -1;
    if (split) {
        vec4 exits = waterExitDepths(uWaterExit, vSample, int(abs(global.horizon_color.w)));
        if (exits == vec4(0.0)) {
            if (vSample % 4 != 0) discard;
            mask = 15 << vSample;
        }
    }
    gl_SampleMask[0] = mask;
    FragColor = vec4(skyBackground(dir, pc.horizon_color.rgb, pc.sky_color,
        pc.time.z, normalize(pc.sun_dir.xyz), global.sun_color.rgb * pc.params.z,
        pc.params.w, footprint, vSample), 1.0);
}
