float streamEdge(vec2 horizontal) {
    if (global.fog_color.w <= 0.0) return 0.0;
    return smoothstep(0.58, 1.0, length(horizontal) / global.fog_color.w);
}
