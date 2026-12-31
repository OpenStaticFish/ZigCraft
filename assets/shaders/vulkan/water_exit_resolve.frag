#version 450

layout(set = 0, binding = 0) uniform sampler2DMS exits;
layout(location = 0) out vec2 depthCoverage;

void main() {
    ivec2 pixel = ivec2(gl_FragCoord.xy);
    int samples = textureSamples(exits);
    float nearest = 0.0;
    uint mask = 0u;
    int hits = 0;
    for (int i = 0; i < samples; ++i) {
        float raw = texelFetch(exits, pixel, i).r;
        // Reverse Z: never average an exit with a gap or a farther face.
        nearest = max(nearest, raw);
        if (raw > 0.0) {
            if (samples <= 16) mask |= 1u << i;
            else ++hits;
        }
    }
    // Store an exact integer in float32 for all game settings. Backend-only
    // 32x/64x modes exceed its mantissa and retain whole-pixel coverage.
    depthCoverage = vec2(nearest, samples <= 16 ? float(mask) : float(hits) / float(samples));
}
