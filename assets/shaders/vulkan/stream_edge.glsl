// Hide only the last roughly one chunk at the default view distance.
const float STREAM_FADE_START = 0.94;

float streamEdge(vec2 horizontal, float endDistance) {
    if (endDistance <= 0.0) return 0.0;
    return smoothstep(STREAM_FADE_START, 1.0, length(horizontal) / endDistance);
}
