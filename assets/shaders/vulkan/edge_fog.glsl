#include "sky_background.glsl"
#include "stream_edge.glsl"

vec3 edgeFog(vec3 color, vec3 position, float fog) {
    vec3 hazy = mix(color, global.fog_color.rgb, fog);
    float edge = streamEdge(position.xz, global.fog_color.w);
    // Evaluate derivatives before the per-fragment edge branch at night.
    if (global.sun_dir.y >= -0.04 && edge <= 0.0) return hazy;
    vec3 dir = normalize(position * gl_FragCoord.w + global.sky_ray_offset.xyz);
    float footprint = global.sun_dir.y < -0.04 ? starFootprint(dir) : 0.0;
    if (edge <= 0.0) return hazy;
    vec3 background = skyBackground(dir, global.horizon_color.rgb, global.sky_color,
        global.cam_pos.y, normalize(global.sun_dir.xyz), global.sun_color.rgb * global.params.w,
        global.sky_ray_offset.w, footprint);
    return mix(hazy, background, edge);
}
