float streamEdge(vec2 horizontal, float endDistance) {
    if (endDistance <= 0.0) return 0.0;
    return smoothstep(0.58, 1.0, length(horizontal) / endDistance);
}
