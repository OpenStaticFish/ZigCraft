// Distance through the water along this pixel's ray, in blocks. The G-pass
// and water use the same jittered, Y-inverted clip transform and render extent.
float waterThickness(bool exiting, float eye_distance, vec2 slope, out float bank_distance) {
    const float open_depth = 20.0;
    bank_distance = open_depth;
    // On the underside the opaque hit (or sky) is beyond the water.
    if (exiting) return eye_distance;

    ivec2 pixel = ivec2(gl_FragCoord.xy);
    float surface_z = -vViewDepth; // clip W, not radial distance
    float ray_scale = eye_distance / surface_z;
    // Missing prepass or a partially covered foreground pixel: moderate
    // absorption, no contact foam. Never fetch outside a dummy binding.
    float thickness = 4.0;
    float bank_raw = 0.0;
    if (textureSize(uSceneDepth, 0) == ivec2(global.viewport_size.xy)) {
        float raw = texelFetch(uSceneDepth, pixel, 0).r;
        if (raw == 0.0) thickness = open_depth;
        if (raw > 0.0 && raw < vClipPos.z / vClipPos.w) {
            bank_raw = raw;
            thickness = max(waterViewDepth(raw) - surface_z, 0.0) * ray_scale;
            bank_distance = thickness;
        }
    }
    int samples = int(abs(global.horizon_color.w));
    float covered = 0.0;
    float shorter = 0.0;
    float transmitted = 0.0;
    for (int first = 0; first < samples; first += 4) {
        vec4 depths = waterExitDepths(uWaterExit, first, samples);
        for (int i = 0; i < min(samples, 4); ++i) {
            if (!waterSampleCovered(first + i, samples)) continue;
            covered += 1.0;
            float raw = depths[i];
            if (raw <= 0.0) continue;
            float entry_z = waterReceiverDepth(surface_z, slope, first + i);
            float exit_z = waterViewDepth(raw);
            if (exit_z <= entry_z) continue;
            float span = (exit_z - entry_z) * ray_scale;
            // A wall beyond the exposed side is dry, even if the gap is
            // shorter than the foam radius. Compare absolute depths since
            // the single-sample bank distance starts at the pixel center.
            if (raw > bank_raw) bank_distance = open_depth;
            if (span < thickness) {
                if (samples == 1) return span;
                shorter += 1.0;
                transmitted += waterTransmission(span);
            }
        }
    }
    // Resolve the covered paths in transmission space, not depth space.
    if (shorter > 0.0) {
        transmitted += (covered - shorter) * waterTransmission(thickness);
        return -log(max(transmitted / covered, 1e-6)) / WATER_ABSORPTION;
    }
    return thickness;
}

// Only a short ray ending on a bank can leave froth. A one-block-deep
// horizontal bed never qualifies, even when looking straight down.
float shoreFoam(float thickness, float eye_distance) {
    if (vNormal.y < 0.9 || thickness > 0.42 || eye_distance > 56.0) return 0.0;
    vec2 p = global.cam_pos.xz + vFragPosWorld.xz;
    float patches = sin(dot(p, vec2(3.7, 5.3))) + sin(dot(p, vec2(-7.1, 2.9)));
    float fringe = 1.0 - smoothstep(0.0, 0.28 + 0.07 * patches, thickness);
    return fringe * smoothstep(-0.35, 1.4, patches) * (1.0 - smoothstep(20.0, 56.0, eye_distance));
}
