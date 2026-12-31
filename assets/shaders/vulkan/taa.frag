#version 450

layout(location = 0) in vec2 outUV;
layout(location = 0) out vec4 outColor;

layout(set = 0, binding = 0) uniform sampler2D uCurrentHdr;
layout(set = 0, binding = 1) uniform sampler2D uHistory;
layout(set = 0, binding = 2) uniform sampler2D uVelocity;

layout(push_constant) uniform TAAPush {
    ivec2 active_extent;
    float blend_factor;
    float velocity_rejection;
    float reset_history;
} taa;

vec3 sampleHdr(ivec2 pixel) {
    return texelFetch(uCurrentHdr, clamp(pixel, ivec2(0), taa.active_extent - 1), 0).rgb;
}

vec3 rgbToYCoCg(vec3 c) {
    return vec3(
        0.25 * c.r + 0.5 * c.g + 0.25 * c.b,
        0.5 * c.r - 0.5 * c.b,
       -0.25 * c.r + 0.5 * c.g - 0.25 * c.b
    );
}

vec3 yCoCgToRgb(vec3 c) {
    float tmp = c.x - c.z;
    return vec3(tmp + c.y, c.x + c.z, tmp - c.y);
}

vec3 clampToAabb(vec3 color, vec3 aabb_min, vec3 aabb_max) {
    vec3 center = 0.5 * (aabb_max + aabb_min);
    vec3 extents = 0.5 * (aabb_max - aabb_min);
    vec3 offset = color - center;
    vec3 clamped = clamp(abs(offset), vec3(0.0), extents);
    clamped = sign(offset) * clamped;
    return center + clamped;
}

void main() {
    ivec2 pixel = ivec2(gl_FragCoord.xy);
    vec3 current = sampleHdr(pixel);

    if (taa.reset_history > 0.5) {
        outColor = vec4(current, 1.0);
        return;
    }

    // Motion vectors are in normalized scene coordinates, independent of scale.
    vec2 velocity = texelFetch(uVelocity, pixel, 0).rg;
    float speed = length(velocity);
    if (speed > taa.velocity_rejection) {
        outColor = vec4(current, 1.0);
        return;
    }

    vec3 n0 = sampleHdr(pixel + ivec2(-1, -1));
    vec3 n1 = sampleHdr(pixel + ivec2( 0, -1));
    vec3 n2 = sampleHdr(pixel + ivec2( 1, -1));
    vec3 n3 = sampleHdr(pixel + ivec2(-1,  0));
    vec3 n4 = sampleHdr(pixel + ivec2( 1,  0));
    vec3 n5 = sampleHdr(pixel + ivec2(-1,  1));
    vec3 n6 = sampleHdr(pixel + ivec2( 0,  1));
    vec3 n7 = sampleHdr(pixel + ivec2( 1,  1));

    vec3 aabb_min = min(current, min(min(n0, n1), min(n2, n3)));
    aabb_min = min(aabb_min, min(min(n4, n5), min(n6, n7)));
    vec3 aabb_max = max(current, max(max(n0, n1), max(n2, n3)));
    aabb_max = max(aabb_max, max(max(n4, n5), max(n6, n7)));

    vec3 aabb_min_ycocg = rgbToYCoCg(aabb_min);
    vec3 aabb_max_ycocg = rgbToYCoCg(aabb_max);

    // A fixed chroma allowance can preserve the tint of a removed light
    // even when the whole current neighborhood is black.
    float chromaSlack = min(0.0075, max(aabb_max_ycocg.x, 0.0) * 0.125);
    aabb_min_ycocg -= vec3(0.0, chromaSlack, chromaSlack);
    aabb_max_ycocg += vec3(0.0, chromaSlack, chromaSlack);

    vec2 history_uv = outUV - velocity;
    if (history_uv.x < 0.0 || history_uv.x > 1.0 ||
        history_uv.y < 0.0 || history_uv.y > 1.0) {
        outColor = vec4(current, 1.0);
        return;
    }

    // History uses the same active extent as this frame, in a native-sized image.
    vec2 history_pixel = clamp(history_uv * taa.active_extent, vec2(0.5), vec2(taa.active_extent) - 0.5);
    vec3 history = texture(uHistory, history_pixel / vec2(textureSize(uHistory, 0))).rgb;
    vec3 history_ycocg = rgbToYCoCg(history);
    vec3 clamped_ycocg = clampToAabb(history_ycocg, aabb_min_ycocg, aabb_max_ycocg);
    vec3 clamped_history = yCoCgToRgb(clamped_ycocg);

    float blend = taa.blend_factor;
    if (speed > 0.0) {
        blend *= clamp(1.0 - speed / taa.velocity_rejection, 0.2, 1.0);
    }

    vec3 result = mix(current, clamped_history, blend);
    outColor = vec4(result, 1.0);
}
