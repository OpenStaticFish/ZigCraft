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
    if (samples == 0) return thickness;
    vec4 exits = waterExitDepths(uWaterExit, vSample, samples);
    if (samples > 1) {
        // Open surfaces usually have no exit in any lane. One instance can
        // shade that entire group; keep separate paths wherever a hit exists.
        if (exits == vec4(0.0)) {
            gl_SampleMask[0] = vSample % 4 == 0 ? 15 << vSample : 0;
            return thickness;
        }
        gl_SampleMask[0] = 1 << vSample;
    }
    float raw = exits[vSample % 4];
    if (raw <= 0.0) return thickness;
    float entry_z = waterReceiverDepth(surface_z, slope, vSample);
    float exit_z = waterViewDepth(raw);
    if (exit_z <= entry_z) return thickness;
    // A wall beyond the exposed side is dry, even if the gap is shorter
    // than the foam radius. The opaque hit is still at pixel center.
    if (raw > bank_raw) bank_distance = open_depth;
    return min(thickness, (exit_z - entry_z) * ray_scale);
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
