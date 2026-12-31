// The eye is the origin and the center is one unit down the light direction.
// Radius / distance = sin(3 degrees), independent of camera position and far Z.
vec3 solarBody(vec3 ray, vec3 sun, vec3 sunlight, float pixelAngle) {
    const float radius = 0.052336;
    float along = dot(ray, sun);
    if (along <= 0.0 || ray.y < -pixelAngle) return vec3(0.0);

    // Solve |t * ray - sun|² = radius² about the closest approach. Measuring
    // the perpendicular vector directly avoids cancellation near the center.
    vec3 closest = along * ray - sun;
    float distance2 = dot(closest, closest);
    float halfPixel = max(0.6 * pixelAngle, 1e-6);
    if (distance2 >= (radius + halfPixel) * (radius + halfPixel)) return vec3(0.0);

    float halfChord = sqrt(max(radius * radius - distance2, 0.0));
    vec3 normal = normalize(closest - halfChord * ray); // near hit; tangent in the AA fringe
    float mu = clamp(dot(normal, -ray), 0.0, 1.0);
    float coverage = smoothstep(-halfPixel, halfPixel, radius - sqrt(distance2));
    coverage *= smoothstep(-halfPixel, halfPixel, ray.y);

    // Self-emission, not a directional diffuse lobe. A hotter core fades
    // into an amber limb. Anchor mottling on the sphere, never on the screen;
    // suppress it where foreshortening or resolution would alias the detail.
    vec3 cells = sin(normal.xyz * 18.0 + 2.0 * sin(normal.zxy * 9.0));
    float detail = smoothstep(0.0, 16.0 * halfPixel, radius * mu);
    float granulation = 1.0 + 0.13 * detail * dot(cells, cells.yzx);
    // Shorter wavelengths darken more rapidly toward the limb.
    float mu2 = mu * mu;
    float mu4 = mu2 * mu2;
    vec3 emission = mix(vec3(1.6, 0.38, 0.02), vec3(6.0, 4.8, 2.6), vec3(mu2, mu4, mu4 * mu4));
    return sunlight * emission * granulation * coverage;
}
