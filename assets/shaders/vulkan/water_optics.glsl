// Shared by surface fragments and submerged hits with no visible interface.
const float WATER_ABSORPTION = 0.20;
float waterTransmission(float thickness) {
    return exp(-WATER_ABSORPTION * thickness);
}

vec3 waterTint(float transmission) {
    const vec3 shallow = vec3(0.085, 0.48, 0.54);
    const vec3 deep = vec3(0.012, 0.095, 0.245);
    return mix(deep, shallow, transmission);
}

float waterViewDepth(float raw) {
    vec2 planes = global.water_projection.xy;
    return planes.x * planes.y / (planes.x + raw * (planes.y - planes.x));
}

// Only exits on this primitive's samples count. A silhouette can cover
// just the wet half or just the dry half of the same pixel.
vec2 waterExitHit(sampler2D image, ivec2 pixel) {
    vec2 hit = texelFetch(image, pixel, 0).rg;
    if (global.horizon_color.w == 1.0) {
        hit.y = float(hit.x > 0.0);
    } else if (global.horizon_color.w <= 16.0) {
        uint covered = uint(gl_SampleMaskIn[0]);
        uint overlap = uint(hit.y) & covered;
        if (overlap == 0u) return vec2(0.0);
        hit.y = float(bitCount(overlap)) / float(bitCount(covered));
    }
    return hit;
}

// Only use local columns for entry within two near-plane distances.
// A connected step can carry the ray above the first column's top;
// the actual exit, not the opaque endpoint, determines where water ends.
float waterEntryWeight(vec3 ray, float view_z, bool surface) {
    if (global.water_top == global.water_bottom) return 0.0;
    float near_z = global.water_projection.x;
    vec3 step_ray = ray * (near_z / view_z);
    // Parallel rays on a grid plane belong to its positive cell.
    vec3 inv = mix(vec3(-1.0), vec3(1.0), greaterThanEqual(step_ray, vec3(0.0)))
             / max(abs(step_ray), vec3(1e-9));
    vec2 start = -fract(global.cam_pos.xz - 0.5) - 0.5;
    float hit = view_z / near_z;
    float entry = 2.0;
    for (int i = 0; i < 4; ++i) {
        float bottom = global.water_bottom[i];
        float top = global.water_top[i];
        if (bottom >= top) continue;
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
    }
    return 1.0 - smoothstep(1.0, 2.0, entry);
}
