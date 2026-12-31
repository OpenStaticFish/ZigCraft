#include "stream_edge.glsl"
layout(location = 0) in vec3 position;
layout(location = 2) flat in vec3 material;
layout(location = 3) flat in vec3 color;
layout(location = 4) flat in vec3 horizon;
layout(location = 5) flat in vec2 weather;
// Camera near/far, enabled fog end, fallback sample index.
layout(location = 6) flat in vec4 occlusion;
layout(location = 0) out vec4 front;

vec4 cloudContribution(float depth) {
    float alpha = 1.0;
    if (material.b > 0.25) {
        vec2 opacity = smoothstep(vec2(0.0), vec2(14.0 / 255.0), weather.x - material.rg);
        float edge = length(position.xz) * weather.y;
        alpha = max(opacity.x - opacity.y, 0.0) * (1.0 - smoothstep(0.62, 1.0, edge));
    }
    if (gl_FragCoord.z < depth) {
        // Reconstruct the occluder's horizontal position on this same ray.
        // Reverse-Z depth is zero at the far plane and one at near.
        float viewDepth = occlusion.x * occlusion.y / mix(occlusion.x, occlusion.y, depth);
        alpha *= streamEdge(position.xz * (gl_FragCoord.w * viewDepth), occlusion.z);
    }
    if (alpha <= 0.0) discard;
    float distanceToEye = length(position);
    vec3 shaded = mix(color, horizon, 0.64 * smoothstep(120.0, 760.0, distanceToEye));
    // Share optical thickness between the two boundaries. The far face
    // remains visible from inside as the near one fades before clipping.
    float thickness = -log2(max(1.0 - alpha, 1.0 / 65536.0));
    if (material.b > 0.75) thickness *= 0.5;
    thickness *= smoothstep(0.15, 3.0, distanceToEye);
    return vec4(shaded, 1.0) * thickness;
}

#ifndef CLOUD_DRY
layout(location = 1) out vec4 behind;
void accumulateCloud(float water, float depth) {
    vec4 contribution = cloudContribution(depth);
    bool submerged = gl_FragCoord.z < water;
    front = submerged ? vec4(0.0) : contribution;
    behind = submerged ? contribution : vec4(0.0);
}
#endif
