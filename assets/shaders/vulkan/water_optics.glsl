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

// Vulkan standard locations in sixteenths of a pixel, relative to its center.
// Negative counts denote device-specific layouts. Vulkan defines no standard
// pattern above 16x; keep the center estimate for those layouts too.
vec2 waterSampleOffset(int index) {
    const vec2 x4[4] = vec2[4](vec2(-2,-6), vec2(6,-2), vec2(-6,2), vec2(2,6));
    const vec2 x8[8] = vec2[8](
        vec2(1,-3), vec2(-1,3), vec2(5,1), vec2(-3,-5),
        vec2(-5,5), vec2(-7,-1), vec2(3,7), vec2(7,-7));
    const vec2 x16[16] = vec2[16](
        vec2(1,1), vec2(-1,-3), vec2(-3,2), vec2(4,-1),
        vec2(-5,-2), vec2(2,5), vec2(5,3), vec2(3,-5),
        vec2(-2,6), vec2(0,-7), vec2(-4,-6), vec2(-6,4),
        vec2(-8,0), vec2(7,-4), vec2(6,7), vec2(-7,-8));
    switch (int(global.cam_pos.w)) {
        case 2: return vec2(index == 0 ? 0.25 : -0.25);
        case 4: return x4[index] / 16.0;
        case 8: return x8[index] / 16.0;
        case 16: return x16[index] / 16.0;
        default: return vec2(0.0);
    }
}

// Reciprocal clip W is screen-linear and independent of raster depth bias.
// Take derivatives before any divergent material branches or cutout discard.
vec2 waterReceiverSlope() {
    return vec2(dFdx(gl_FragCoord.w), dFdy(gl_FragCoord.w));
}

float waterReceiverDepth(float center_z, vec2 slope, int index) {
    if (global.cam_pos.w <= 1.0) return center_z;
    return 1.0 / max(gl_FragCoord.w + dot(slope, waterSampleOffset(index)), 1e-9);
}

// Camera-relative position divided by clip W is affine in screen space.
// Keep the raster jitter, and evaluate derivatives before divergent branches.
mat3 waterRayGrid(vec3 center) {
    return mat3(dFdx(center), dFdy(center), center);
}

vec3 waterRayAt(mat3 grid, int index) {
    return grid * vec3(waterSampleOffset(index), 1.0);
}

// The four columns extend at least half a block from the eye in X and Z.
// When the entire pixel at the near plane is strictly inside their common
// vertical interval, every sample starts submerged. Avoid four slab tests
// per sample per draw in the interior of a pool.
bool waterFullEntry(mat3 grid) {
    vec3 reach = (abs(grid[2]) + 0.5 * (abs(grid[0]) + abs(grid[1]))) * global.water_projection.x;
    return max(reach.x, reach.z) < 0.4999
        && all(lessThan(global.water_bottom, vec4(-reach.y - 0.0001)))
        && all(greaterThan(global.water_top, vec4(reach.y + 0.0001)));
}

// Each scene row occupies ceil(samples / 4) rows in the exit image.
// A single-sample D32 view uses just the first lane.
vec4 waterExitDepths(sampler2D image, int first, int samples) {
    if (global.horizon_color.w == 0.0) return vec4(0.0);
    ivec2 pixel = ivec2(gl_FragCoord.xy);
    pixel.y = pixel.y * ((samples + 3) / 4) + first / 4;
    return texelFetch(image, pixel, 0);
}

// Only use local columns for entry within two near-plane distances.
// A connected step can carry the ray above the first column's top;
// the actual exit, not the opaque endpoint, determines where water ends.
float waterEntryWeight(vec3 ray, float view_z, bool surface) {
    if (global.water_top == global.water_bottom) return 0.0;
    float near_z = global.water_projection.x;
    vec3 step_ray = ray * near_z;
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
