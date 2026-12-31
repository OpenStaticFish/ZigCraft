// Shared by surface fragments and submerged hits with no visible interface.
float waterTransmission(float thickness) {
    return exp(-0.20 * thickness);
}

vec3 waterTint(float transmission) {
    const vec3 shallow = vec3(0.085, 0.48, 0.54);
    const vec3 deep = vec3(0.012, 0.095, 0.245);
    return mix(deep, shallow, transmission);
}
