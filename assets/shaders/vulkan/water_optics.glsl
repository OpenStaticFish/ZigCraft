// Shared by surface fragments and submerged hits with no visible interface.
float waterTransmission(float thickness) {
    return exp(-0.20 * thickness);
}

vec3 waterTint(float transmission) {
    const vec3 shallow = vec3(0.085, 0.48, 0.54);
    const vec3 deep = vec3(0.012, 0.095, 0.245);
    return mix(deep, shallow, transmission);
}

const int WATER_SURFACE = 0;
const int WATER_BED = 1;
const int WATER_HORIZON = 2;

// Intersect the local columns in units of near-plane distance. All passes
// see the same entry, including when it is a side just beyond the near point.
float waterPathWeight(vec3 ray, float view_z, int target) {
    if (global.water_top == global.water_bottom) return 0.0;
    float near_z = global.water_projection.x;
    vec3 step_ray = ray * (near_z / view_z);
    // Parallel rays on a grid plane belong to its positive cell.
    vec3 inv = mix(vec3(-1.0), vec3(1.0), greaterThanEqual(step_ray, vec3(0.0)))
             / max(abs(step_ray), vec3(1e-9));
    vec2 start = -fract(global.cam_pos.xz - 0.5) - 0.5;
    float hit = view_z / near_z;
    float entry = 2.0;
    float last_wet = 0.0;
    float horizon = 1.0;
    for (int i = 0; i < 4; ++i) {
        float bottom = global.water_bottom[i];
        float top = global.water_top[i];
        if (bottom >= top || (target == WATER_BED && ray.y >= top)) continue;
        vec2 cell = start + vec2(i & 1, i >> 1);
        vec3 a = vec3(cell.x, bottom, cell.y) * inv;
        vec3 b = vec3(cell.x + 1.0, top, cell.y + 1.0) * inv;
        vec3 lo = min(a, b);
        vec3 hi = max(a, b);
        float enter = max(max(lo.x, lo.y), lo.z);
        float leave = min(min(hi.x, hi.y), hi.z);
        if (leave <= max(1.0, enter)) continue;
        // Fade only the matching interface; never tint an occluder in front.
        if (target == WATER_SURFACE ? abs(enter - hit) > 0.0001 : enter >= hit) continue;
        entry = min(entry, enter);
        // Fill behind the distant underside before its alpha starts to fade.
        // Fading both at once would leak a bright strip of sky between them.
        if (target == WATER_HORIZON && leave > last_wet && ray.y > 0.0)
            horizon = streamEdge(ray.xz * (top / ray.y), STREAM_FADE_START * global.fog_color.w);
        last_wet = max(last_wet, leave);
    }
    if (target != WATER_SURFACE) {
        // An exit into a dry neighbour leaves the wall beyond it untinted.
        // Beyond the sampled footprint assume the last water column continues.
        vec2 edge = max(start * inv.xz, (start + 2.0) * inv.xz);
        float end = min(hit, min(edge.x, edge.y));
        if (last_wet < end * 0.99999) return 0.0;
    }
    return horizon * (1.0 - smoothstep(1.0, 2.0, entry));
}
