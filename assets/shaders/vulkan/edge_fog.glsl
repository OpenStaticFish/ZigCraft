#include "sky_background.glsl"

// Weight the bed and its fading background independently. A visible exit
// before the bed does not imply a fully dry horizon at the stream limit.
vec2 terrainWaterWeights(mat3 grid, float view_z, vec2 slope, bool submerged,
                         bool fading, int slot, float raw) {
    vec3 ray = waterRayAt(grid, slot);
    float z = waterReceiverDepth(view_z, slope, slot);
    float entry = submerged ? 1.0 : waterEntryWeight(ray, z, false);
    if (raw > 0.0 && waterViewDepth(raw) < z * 0.99999) entry = 0.0;
    return vec2(entry, fading ? horizonWater(ray, raw, submerged) : 0.0);
}

// The lowest slot in each equal-weight group owns that result, independent
// of raster coverage, early depth rejection or the order of opaque draws.
int terrainWaterMask(mat3 grid, float view_z, vec2 slope, bool fading, int index, out vec2 weights) {
    weights = vec2(0.0);
    if (global.water_top == global.water_bottom) return -1;
    int samples = int(abs(global.cam_pos.w));
    bool submerged = waterFullEntry(grid);
    // Before stream fade, a fully submerged pixel has at most two results.
    // Reject later draws before loading the exit image or evaluating rays.
    if (submerged && !fading && index > 1) return 0;
    vec4 exits = waterExitDepths(uWaterExit, index, samples);
    if (submerged && samples <= 4 && exits == vec4(0.0)) {
        weights = vec2(1.0);
        return index == 0 ? -1 : 0;
    }
    if (submerged && !fading) {
        int dry = 0;
        for (int first = 0; first < samples; first += 4) {
            vec4 depths = samples <= 4 ? exits : waterExitDepths(uWaterExit, first, samples);
            for (int i = 0; i < min(samples, 4); ++i) {
                int slot = first + i;
                if (depths[i] > 0.0 && waterViewDepth(depths[i]) <
                    waterReceiverDepth(view_z, slope, slot) * 0.99999)
                    dry |= 1 << slot;
            }
        }
        int allSlots = samples < 32 ? (1 << samples) - 1 : -1;
        if (dry == allSlots) return index == 0 ? dry : 0;
        if (index == 1) return dry;
        weights.x = 1.0;
        return allSlots & ~dry;
    }
    weights = terrainWaterWeights(grid, view_z, slope, submerged, fading, index, exits[index % 4]);
    if (samples <= 1) return -1;
    int group = 1 << index;
    for (int first = 0; first < samples; first += 4) {
        vec4 depths = samples <= 4 ? exits : waterExitDepths(uWaterExit, first, samples);
        for (int i = 0; i < min(samples, 4); ++i) {
            int slot = first + i;
            if (slot == index) continue;
            if (terrainWaterWeights(grid, view_z, slope, submerged, fading, slot, depths[i]) == weights) {
                if (slot < index) return 0;
                group |= 1 << slot;
            }
        }
    }
    return group;
}

vec3 edgeFog(vec3 color, vec3 position, float fog, vec3 dir, float footprint, float weight) {
    vec3 hazy = mix(color, global.fog_color.rgb, fog);
    float edge = streamEdge(position.xz, global.fog_color.w);
    if (edge <= 0.0) return hazy;
    vec3 background = skyBackground(dir, global.horizon_color.rgb, global.sky_color,
        global.cam_pos.y, normalize(global.sun_dir.xyz), global.sun_color.rgb * global.params.w,
        global.sky_ray_offset.w, footprint, weight);
    return mix(hazy, background, edge);
}
