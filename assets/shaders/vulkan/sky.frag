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
    mat3 grid = waterRayGrid(vWorldDir - global.sky_ray_offset.xyz);
    float weight = 0.0;
    int mask = -1;
    if (global.params.z > 0.5 && global.water_top != global.water_bottom && global.fog_color.w > 0.0) {
        int samples = int(abs(global.cam_pos.w));
        bool submerged = waterFullEntry(grid);
        vec4 exits = waterExitDepths(uWaterExit, vSample, samples);
        weight = horizonWater(waterRayAt(grid, vSample), exits[vSample % 4], submerged);
        if (samples > 1) {
            mask = 1 << vSample;
            // All exits before the horizon transition see the same sky.
            // Share only identical weights, never a coverage average.
            if (submerged) {
                int first = vSample - vSample % 4;
                for (int i = 0; i < min(4, samples); ++i) {
                    int slot = first + i;
                    if (slot == vSample) continue;
                    if (horizonExitWeight(waterRayAt(grid, slot), exits[i]) == weight) {
                        if (slot < vSample) discard;
                        mask |= 1 << slot;
                    }
                }
            }
        }
    } else if (vSample != 0) {
        discard;
    }
    gl_SampleMask[0] = mask;
    FragColor = vec4(skyBackground(dir, pc.horizon_color.rgb, pc.sky_color,
        pc.time.z, normalize(pc.sun_dir.xyz), global.sun_color.rgb * pc.params.z,
        pc.params.w, footprint, weight), 1.0);
}
