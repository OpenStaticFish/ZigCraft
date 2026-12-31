// Distance through the water along this pixel's ray, in blocks. The G-pass
// and water use the same jittered, Y-inverted clip transform and render extent.
float waterThickness(bool exiting, float eye_distance) {
    // On the underside the opaque hit (or sky) is beyond the water.
    if (exiting) return eye_distance;

    // Reference projection and disabled geometry bind a 1x1 white texture.
    // Never fetch outside that binding or mistake it for a shore.
    const float unknown_depth = 4.0;
    if (textureSize(uSceneDepth, 0) != ivec2(global.viewport_size.xy)) return unknown_depth;

    float raw = texelFetch(uSceneDepth, ivec2(gl_FragCoord.xy), 0).r;
    if (raw == 0.0) return 20.0; // Reverse-Z clear: no bottom in sight.
    // A foreground pixel at a partially covered MSAA edge is not a contact.
    if (!(raw > 0.0 && raw < gl_FragCoord.z)) return unknown_depth;

    vec2 planes = global.water_projection.xy;
    float opaque_z = planes.x * planes.y / (planes.x + raw * (planes.y - planes.x));
    float surface_z = -vViewDepth; // clip W, not radial distance
    return max(opaque_z - surface_z, 0.0) * (eye_distance / surface_z);
}

// Only a short ray ending on a bank can leave froth. A one-block-deep
// horizontal bed never qualifies, even when looking straight down.
float shoreFoam(float thickness, float eye_distance, bool exiting) {
    if (exiting || vNormal.y < 0.9 || thickness > 0.42 || eye_distance > 56.0) return 0.0;
    vec2 p = global.cam_pos.xz + vFragPosWorld.xz;
    float patches = sin(dot(p, vec2(3.7, 5.3))) + sin(dot(p, vec2(-7.1, 2.9)));
    float fringe = 1.0 - smoothstep(0.0, 0.28 + 0.07 * patches, thickness);
    return fringe * smoothstep(-0.35, 1.4, patches) * (1.0 - smoothstep(20.0, 56.0, eye_distance));
}
