// Linear atmospheric background only. Celestial bodies live in sky_background.glsl.
vec3 atmosphere(vec3 dir, vec3 horizon, vec4 sky, float height, vec3 sun, vec3 radiance) {
    float altitude = smoothstep(96.0, 640.0, height);
    float elevation = max(dir.y, 0.0);
    float depth = mix(2.4, 4.2, sky.w) + altitude;
    float gradient = (1.0 - exp(-depth * elevation)) / (1.0 - exp(-depth));
    vec3 zenith = sky.rgb * (1.0 - 0.24 * altitude * sky.w);
    float forward = clamp(dot(dir, sun), 0.0, 1.0);
    float twilight = 1.0 - smoothstep(0.0, 0.32, abs(sun.y));
    float glow = 0.15 * pow(forward, 12.0) + 0.32 * pow(forward, 96.0);
    float scatter = glow + twilight * forward * forward * (1.0 - gradient);
    return mix(horizon, zenith, gradient)
        + smoothstep(0.0, 0.08, elevation) * radiance * sky.w * scatter;
}
