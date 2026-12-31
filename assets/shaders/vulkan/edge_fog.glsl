#include "sky_background.glsl"
#include "stream_edge.glsl"

vec3 edgeFog(vec3 color, vec3 position, float fog, vec3 dir, float footprint) {
    vec3 hazy = mix(color, global.fog_color.rgb, fog);
    float edge = streamEdge(position.xz, global.fog_color.w);
    if (edge <= 0.0) return hazy;
    vec3 background = skyBackground(dir, global.horizon_color.rgb, global.sky_color,
        global.cam_pos.y, normalize(global.sun_dir.xyz), global.sun_color.rgb * global.params.w,
        global.sky_ray_offset.w, footprint);
    return mix(hazy, background, edge);
}
