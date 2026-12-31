// Distance through the water along this pixel's ray, in blocks. The G-pass
// and water use the same jittered, Y-inverted clip transform and render extent.
float waterThickness(bool exiting, float eye_distance, out float bank_distance) {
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
    if (textureSize(uSceneDepth, 0) == ivec2(global.viewport_size.xy)) {
        float raw = texelFetch(uSceneDepth, pixel, 0).r;
        if (raw == 0.0) thickness = open_depth;
        if (raw > 0.0 && raw < gl_FragCoord.z) {
            thickness = max(waterViewDepth(raw) - surface_z, 0.0) * ray_scale;
            bank_distance = thickness;
        }
    }
    if (global.horizon_color.w > 0.0) {
        vec2 hit = waterExitHit(uWaterExit, pixel);
        float raw = hit.x;
        if (raw > 0.0 && raw < gl_FragCoord.z) {
            float span = max(waterViewDepth(raw) - surface_z, 0.0) * ray_scale;
            // A wall beyond the exposed side is dry, even if the gap is
            // shorter than the foam radius. Only a nearer bank can foam.
            if (span < bank_distance) bank_distance = open_depth;
            // Resolve partial silhouettes in transmission space. Never
            // turn an uncertain water/air edge into a bright bank.
            if (hit.y < 1.0 && span < thickness) {
                float t = mix(waterTransmission(thickness), waterTransmission(span), hit.y);
                return -log(max(t, 1e-6)) / WATER_ABSORPTION;
            }
            thickness = min(thickness, span);
        }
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
