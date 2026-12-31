#version 450

layout(location = 0) in vec3 position;
layout(location = 1) flat in vec3 normal;
layout(location = 2) flat in vec3 material;
layout(location = 3) flat in vec3 color;
layout(location = 4) flat in vec3 horizon;
layout(location = 5) flat in vec2 weather;
layout(location = 0) out vec4 accumulated;
layout(location = 1) out vec2 moments;

void main() {
    // Only count entrances to a volume. Flat clouds remain two-sided.
    if (material.b > 0.75 && dot(normal, position) >= 0.0) discard;
    float alpha = 1.0;
    if (material.b > 0.25) {
        vec2 opacity = smoothstep(vec2(0.0), vec2(14.0 / 255.0), weather.x - material.rg);
        float edge = length(position.xz) * weather.y;
        alpha = max(opacity.x - opacity.y, 0.0) * (1.0 - smoothstep(0.62, 1.0, edge));
    }
    if (alpha <= 0.0) discard;
    float distanceToEye = length(position);
    vec3 shaded = mix(color, horizon, 0.64 * smoothstep(120.0, 760.0, distanceToEye));
    // Sum optical thickness for transmittance and use a distance-weighted
    // color/depth estimate. A new face contributes continuously from zero.
    float thickness = -log2(max(1.0 - alpha, 1.0 / 65536.0));
    float weight = thickness / (1.0 + 0.0001 * distanceToEye * distanceToEye);
    accumulated = vec4(shaded * weight, thickness);
    moments = vec2(gl_FragCoord.z * 64.0, 1.0) * weight;
}
