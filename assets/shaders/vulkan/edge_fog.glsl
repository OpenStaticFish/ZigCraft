#include "atmosphere.glsl"
#include "sky_volume.glsl"
#include "stream_edge.glsl"

vec3 edgeFog(vec3 color, vec3 position, float fog) {
    vec3 hazy = mix(color, global.fog_color.rgb, fog);
    float edge = streamEdge(position.xz);
    if (edge <= 0.0) return hazy;
    vec3 dir = normalize(position * gl_FragCoord.w + global.sky_ray_offset.xyz);
    vec3 background = atmosphere(dir, global.fog_color.rgb, global.sky_color,
        global.cam_pos.y, normalize(global.sun_dir.xyz), global.sun_color.rgb * global.params.w);
    return mix(hazy, skyVolume(background, dir), edge);
}
