#include "sky_background.glsl"

// Group slots only when both the bed and the fading background have the
// same optical path. Never depend on which samples survive early depth.
int terrainWaterMask(float view_z, vec2 slope, vec3 dir, bool fading, int index, inout float entry) {
    int samples = int(abs(global.horizon_color.w));
    if (samples == 0 || (entry == 0.0 && !fading)) return index == 0 ? -1 : 0;
    if (!fading && index > 1) return 0;
    int dry = 0;
    int group = 0;
    vec4 ray = horizonRay(dir);
    float weight = 0.0;
    if (fading) {
        float raw = waterExitDepths(uWaterExit, index, samples)[index % 4];
        weight = horizonExitWeight(ray.xyz, ray.w, raw);
    }
    for (int first = 0; first < samples; first += 4) {
        vec4 depths = waterExitDepths(uWaterExit, first, samples);
        for (int i = 0; i < min(samples, 4); ++i) {
            int slot = first + i;
            if (depths[i] > 0.0 && waterViewDepth(depths[i]) <
                waterReceiverDepth(view_z, slope, slot) * 0.99999)
                dry |= 1 << slot;
            if (fading && horizonExitWeight(ray.xyz, ray.w, depths[i]) == weight)
                group |= 1 << slot;
        }
    }
    int allSlots = samples < 32 ? (1 << samples) - 1 : -1;
    if (fading) {
        // The first slot in each group owns the draw even when a different
        // slot is the only one still visible behind a foreground bank.
        if ((dry & (1 << index)) != 0) {
            group &= dry;
            entry = 0.0;
        } else {
            group &= ~dry;
        }
        return findLSB(group) == index ? group : 0;
    }
    if (dry == allSlots || index == 1) {
        entry = 0.0;
        return dry == allSlots && index == 1 ? 0 : dry;
    }
    return allSlots & ~dry;
}

vec3 edgeFog(vec3 color, vec3 position, float fog, vec3 dir, float footprint, int index) {
    vec3 hazy = mix(color, global.fog_color.rgb, fog);
    float edge = streamEdge(position.xz, global.fog_color.w);
    if (edge <= 0.0) return hazy;
    vec3 background = skyBackground(dir, global.horizon_color.rgb, global.sky_color,
        global.cam_pos.y, normalize(global.sun_dir.xyz), global.sun_color.rgb * global.params.w,
        global.sky_ray_offset.w, footprint, index);
    return mix(hazy, background, edge);
}
