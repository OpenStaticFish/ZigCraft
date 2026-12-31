const float WAVE_PI = 3.14159265359;

// Integer cycles per 1024 blocks and per 512 simulation seconds make both
// wraps continuous. Reduce the camera origin, never the interpolated position:
// derivatives must see a continuous plane even at negative chunk boundaries.
float wavePhase(vec2 p, float seconds, vec2 cycles, float rate) {
    return (2.0 * WAVE_PI) * (dot(p, cycles) / 1024.0 - seconds * (rate / 512.0));
}

float waveSlope(float phase) {
    // Suppress unresolved frequencies before they alias at grazing angles.
    return cos(phase) * (1.0 - smoothstep(0.7, WAVE_PI, fwidth(phase)));
}

vec3 waterMaterial(vec2 p) {
    // Straight RGB from the pack's fluid tile. Rotate and stretch the two
    // footprints independently; neither restarts at a greedy quad edge.
    AtlasUV a = atlasUV(vTileID, mat2(167, -47, 53, 103) * p / 1024.0);
    AtlasUV b = atlasUV(vTileID, mat2(97, 251, -173, 139) * p / 1024.0);
    float taps = min(global.render_flags.x, 2.0);
    vec3 color = mix(atlasSample(uTexture, a, taps).rgb, atlasSample(uTexture, b, taps).rgb, 0.43);
    // Without mipmaps, fade unresolved detail to a stable estimate of the
    // pack color from four fixed base-level points within this tile.
    if (taps == 0.0 || textureQueryLevels(uTexture) == 1) {
        float span = max(length(b.dx), length(b.dy)) * float(textureSize(uTexture, 0).x) / 16.0;
        const vec2 points[4] = vec2[](vec2(0.17, 0.36), vec2(0.41, 0.81),
                                     vec2(0.62, 0.14), vec2(0.86, 0.59));
        vec3 stable = vec3(0.0);
        for (int i = 0; i < 4; ++i) {
            b.local = points[i];
            stable += atlasPoint(uTexture, b).rgb;
        }
        color = mix(color, stable * 0.25, smoothstep(0.6, 2.0, span));
    }
    return color;
}

vec3 waterSurface(vec3 face, float seconds, float depth, out vec3 material) {
    vec3 origin = mod(global.cam_pos.xyz + 512.0, 1024.0) - 512.0;
    vec3 world = vFragPosWorld + origin;
    vec2 p = world.xz;
    // Project the depth gap onto the vertical so looking along a shallow
    // shelf doesn't turn it into open sea. Side walls retain their normals.
    float column = depth * abs(vFragPosWorld.y) / max(-vViewDepth, 0.001);
    float swell = smoothstep(1.0, 7.0, column);
    float strength = mix(0.18, 1.0, swell) * face.y;

    float a = wavePhase(p, seconds, vec2(57, 23), 113.0);
    float b = wavePhase(p, seconds, vec2(83, -51), 151.0);
    float c = wavePhase(p, seconds, vec2(-31, 149), 193.0);
    vec2 bend = vec2(sin(a) + sin(c), sin(b) - sin(a));
    vec2 slope = vec2(0.064, 0.026) * waveSlope(a)
               + vec2(0.040, -0.025) * waveSlope(b)
               + vec2(-0.007, 0.034) * waveSlope(c);

    // Shorter wind ripples bend with the swell instead of crossing it in
    // straight bands. Keep the warp independent of screen-space depth.
    vec2 q = p + 0.47 * bend;
    vec2 ripple = vec2(0.027, 0.024) * waveSlope(wavePhase(q, seconds, vec2(247, 221), 289.0))
                + vec2(0.031, 0.012) * waveSlope(wavePhase(q, seconds, vec2(517, 201), 351.0))
                + vec2(0.018, -0.021) * waveSlope(wavePhase(q, seconds, vec2(566, -643), 443.0))
                + vec2(0.021, 0.008) * waveSlope(wavePhase(q, seconds, vec2(1343, 507), 577.0));

    vec2 plane = face.y > 0.5 ? p : vec2(world.x + world.z, world.y);
    material = waterMaterial(plane + 0.12 * bend * face.y);
    // Break up the diffuse surface outside the sun's reflection as well.
    // Weight the windward facets more strongly on short waves.
    float relief = dot(slope + 1.8 * ripple, vec2(3.2, 1.4));
    material *= 1.0 + strength * clamp(relief, -0.75, 0.75);
    slope = (slope + ripple) * strength;
    return normalize(face - vec3(slope.x, 0.0, slope.y));
}
