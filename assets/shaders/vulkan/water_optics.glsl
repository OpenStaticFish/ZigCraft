// Shared by surface fragments and submerged hits with no visible interface.
float waterTransmission(float thickness) {
    return exp(-0.20 * thickness);
}

vec3 waterTint(float transmission) {
    const vec3 shallow = vec3(0.085, 0.48, 0.54);
    const vec3 deep = vec3(0.012, 0.095, 0.245);
    return mix(deep, shallow, transmission);
}

// Intersect the local columns in units of near-plane distance. Both passes
// see the same entry, including when it is a side just beyond the near point.
float bedAbsorptionWeight(vec3 ray, float view_z, float near_z, bool surface) {
    if (global.water_top == global.water_bottom) return 0.0;
    vec3 step_ray = ray * (near_z / view_z);
    // Parallel rays on a grid plane belong to its positive cell.
    vec3 inv = mix(vec3(-1.0), vec3(1.0), greaterThanEqual(step_ray, vec3(0.0)))
             / max(abs(step_ray), vec3(1e-9));
    vec2 start = -fract(global.cam_pos.xz - 0.5) - 0.5;
    float hit = view_z / near_z;
    float entry = 2.0;
    float last_wet = 0.0;
    for (int i = 0; i < 4; ++i) {
        float bottom = global.water_bottom[i];
        float top = global.water_top[i];
        if (bottom >= top || (!surface && ray.y >= top)) continue;
        vec2 cell = start + vec2(i & 1, i >> 1);
        vec3 a = vec3(cell.x, bottom, cell.y) * inv;
        vec3 b = vec3(cell.x + 1.0, top, cell.y + 1.0) * inv;
        vec3 lo = min(a, b);
        vec3 hi = max(a, b);
        float enter = max(max(lo.x, lo.y), lo.z);
        float leave = min(min(hi.x, hi.y), hi.z);
        if (leave <= max(1.0, enter)) continue;
        // Fade only the matching interface; never tint an occluder in front.
        if (surface ? abs(enter - hit) > 0.0001 : enter >= hit) continue;
        entry = min(entry, enter);
        last_wet = max(last_wet, leave);
    }
    if (!surface) {
        // An exit into a dry neighbour leaves the wall beyond it untinted.
        // Beyond the sampled footprint assume the last water column continues.
        vec2 edge = max(start * inv.xz, (start + 2.0) * inv.xz);
        float end = min(hit, min(edge.x, edge.y));
        if (last_wet < end * 0.99999) return 0.0;
    }
    return 1.0 - smoothstep(1.0, 2.0, entry);
}
