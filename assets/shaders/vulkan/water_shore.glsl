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
    int samples = int(abs(global.horizon_color.w));
    float entry_z = waterReceiverDepth(surface_z, slope, vSample);
    // Missing or unreliable depth: moderate absorption, no contact foam.
    float thickness = 4.0;
    float bank_raw = 0.0;
#ifdef WATER_MS_CONTACT
    // The read-only scene attachment includes the depth-tested opaque and
    // entity samples. A center hit is not evidence of coverage at this slot.
    float opaque = texelFetch(uOpaqueSamples, pixel, vSample).r;
    gl_SampleMask[0] = 1 << vSample;
#else
    float opaque = contact.use_prepass > 0.5 ? texelFetch(uSceneDepth, pixel, 0).r : -1.0;
#endif
    if (opaque == 0.0) thickness = open_depth;
    if (opaque > 0.0) {
        float bank_z = waterViewDepth(opaque);
        if (bank_z > entry_z) {
            bank_raw = opaque;
            thickness = (bank_z - entry_z) * ray_scale;
            bank_distance = thickness;
        }
    }
    if (samples == 0) return thickness;
    vec4 exits = waterExitDepths(uWaterExit, vSample, samples);
#ifndef WATER_MS_CONTACT
    if (samples > 1) {
        // Without opaque depth, empty exit slots have identical paths.
        if (exits == vec4(0.0)) {
            gl_SampleMask[0] = vSample % 4 == 0 ? 15 << vSample : 0;
            return thickness;
        }
        gl_SampleMask[0] = 1 << vSample;
    }
#endif
    float raw = exits[vSample % 4];
    if (raw <= 0.0) return thickness;
    float exit_z = waterViewDepth(raw);
    if (exit_z <= entry_z) return thickness;
    // A wall beyond the exposed side is dry, even if the gap is shorter
    // than the foam radius.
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
