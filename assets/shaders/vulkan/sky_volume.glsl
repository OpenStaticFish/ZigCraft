layout(set = 0, binding = 2) uniform ShadowUniforms {
    mat4 light_space_matrices[4];
    vec4 cascade_splits;
    vec4 overlap_starts;
    vec4 shadow_texel_sizes;
    vec4 shadow_depth_spans;
    vec4 shadow_params; // x = rasterization allowance in texels, y = inverse resolution
    vec4 fade_params; // x = fade start, y = configured shadow distance
} shadows;
layout(set = 0, binding = 3) uniform sampler2DArrayShadow uShadowMaps;

float skyHash(vec2 p) {
    p = fract(p * vec2(234.34, 435.345));
    p += dot(p, p + 34.23);
    return fract(p.x * p.y);
}

float getVolShadow(vec3 p, float viewDepth) {
    int layer = 3;
    if (viewDepth < shadows.cascade_splits[0]) layer = 0;
    else if (viewDepth < shadows.cascade_splits[1]) layer = 1;
    else if (viewDepth < shadows.cascade_splits[2]) layer = 2;
    vec4 lightSpacePos = shadows.light_space_matrices[layer] * vec4(p, 1.0);
    vec3 proj = lightSpacePos.xyz / lightSpacePos.w;
    proj.xy = proj.xy * 0.5 + 0.5;
    if (any(lessThan(proj, vec3(0.0))) || any(greaterThan(proj, vec3(1.0)))) return 1.0;
    return textureGrad(uShadowMaps, vec4(proj.xy, float(layer), proj.z + 0.002), vec2(0.0), vec2(0.0));
}

// Identical camera-relative integration and jitter on both sides of the
// stream boundary. Do not use the fading surface as the ray endpoint.
vec3 skyVolume(vec3 background, vec3 dir) {
    if (global.volumetric_params.x < 0.5 || global.render_flags.w >= 0.5 || dir.y <= 0.0)
        return background;
    float cosSun = dot(dir, normalize(global.sun_dir.xyz));
    if (cosSun < -0.3) return background;
    float g = global.volumetric_params.w;
    float phase = (1.0 - g*g) / (12.56637061436 * pow(max(1.0 + g*g - 2.0*g*cosSun, 0.01), 1.5));
    vec3 sunColor = global.sun_color.rgb * global.params.w * 3.0;
    float dither = skyHash(gl_FragCoord.xy + vec2(global.params.x));
    float baseDensity = global.volumetric_params.y * 0.08;
    vec3 scattering = vec3(0.0);
    float transmittance = 1.0;
    const float stepSize = 400.0 / 16.0;
    for (int i = 0; i < 16; i++) {
        float d = (float(i) + dither) * stepSize;
        vec3 p = dir * d;
        float density = baseDensity * exp(-max(p.y + global.cam_pos.y, 0.0) * 0.02);
        if (density <= 1e-4) break;
        scattering += sunColor * getVolShadow(p, d) * phase * density * stepSize * transmittance;
        transmittance *= exp(-density * stepSize);
        if (transmittance < 0.01) break;
    }
    return mix(background, background * transmittance + scattering, smoothstep(0.0, 0.08, dir.y));
}
