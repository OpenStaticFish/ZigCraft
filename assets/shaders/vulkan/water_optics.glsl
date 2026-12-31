// Shared by surface fragments and submerged hits with no visible interface.
float waterTransmission(float thickness) {
    return exp(-0.20 * thickness);
}

vec3 waterTint(float transmission) {
    const vec3 shallow = vec3(0.085, 0.48, 0.54);
    const vec3 deep = vec3(0.012, 0.095, 0.245);
    return mix(deep, shallow, transmission);
}

// Choose the pool at this ray's near point, not necessarily the eye's cell.
// The same factor transfers absorption to the bed before the interface clips.
// This also works when the surface has no depth texture to reconstruct from.
float bedAbsorptionWeight(vec3 ray, float view_z, float near_z, bool surface) {
    if (global.water_top == global.water_bottom) return 0.0;
    vec3 near_point = ray * (near_z / view_z);
    // camera_water starts at floor(eye - 0.5), including negative coordinates.
    vec2 local_eye = fract(global.cam_pos.xz - 0.5) + 0.5;
    vec2 cell = floor(local_eye + near_point.xz);
    if (any(lessThan(cell, vec2(0.0))) || any(greaterThan(cell, vec2(1.0)))) return 0.0;
    int index = int(cell.x + 2.0 * cell.y);
    float bottom = global.water_bottom[index];
    float top = global.water_top[index];
    if (bottom >= top || near_point.y < bottom) return 0.0;
    if (surface ? abs(ray.y - top) > 0.00001 : ray.y >= top) return 0.0;
    if (near_point.y <= top) return 1.0;
    // The near point is above the surface but a little farther along this
    // ray the water starts. Fade over one near-plane distance in view space.
    if (near_point.y >= 0.0) return 0.0;
    return 1.0 - smoothstep(1.0, 2.0, top / near_point.y);
}
