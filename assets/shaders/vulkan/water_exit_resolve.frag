#version 450

layout(set = 0, binding = 0) uniform sampler2DMS exits;
layout(location = 0) out vec4 depths;

void main() {
    ivec2 pixel = ivec2(gl_FragCoord.xy);
    int samples = textureSamples(exits);
    // Copy before the scene reuses depth. Keep every sample, including
    // gaps: two exits at a step can straddle the same opaque fragment.
    int rows = (samples + 3) / 4;
    int first = (pixel.y % rows) * 4;
    pixel.y /= rows;
    depths = vec4(0.0);
    for (int i = 0; i < min(samples, 4); ++i) {
        depths[i] = texelFetch(exits, pixel, first + i).r;
    }
}
