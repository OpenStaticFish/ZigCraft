#include "atmosphere.glsl"
#include "solar_body.glsl"

float waterFresnel(vec3 N, vec3 V) {
    // Air-to-water Schlick, with a rough-surface ceiling at grazing angles.
    // Don't project the sky onto vertical faces or the underside of the sea.
    float grazing = 1.0 - clamp(dot(N, V), 0.0, 1.0);
    float surface = vNormal.y > 0.5 ? smoothstep(0.0, 0.08, -vFragPosWorld.y) : 0.0;
    return surface * (0.02 + 0.70 * pow(grazing, 5.0));
}

vec3 waterReflection(vec3 N, vec3 V, vec3 sun) {
    vec3 incident = normalize(vFragPosWorld * gl_FragCoord.w + global.sky_ray_offset.xyz);
    vec3 ray = reflect(incident, N);
    float footprint = max(length(dFdx(ray)), length(dFdy(ray)));
    // All wave, texture and reflection derivatives have now been evaluated.
    if (gl_SampleMask[0] == 0) discard;
    vec3 sunlight = global.sun_color.rgb * global.params.w;
    vec3 sky = atmosphere(ray, global.horizon_color.rgb, global.sky_color,
                          global.cam_pos.y, sun, sunlight);
    // One emitter, with the same angular size, horizon and weather as the sky.
    float moon = global.sky_ray_offset.w;
    if (moon >= 0.0) {
        sky += solarBody(ray, sun, sunlight * global.sky_color.w, footprint);
        float alignment = max(dot(ray, -sun), 0.0);
        sky += vec3(0.76, 0.84, 1.0) * moon * (0.12 * pow(alignment, 42.0)
             + 2.8 * smoothstep(0.99924, 0.99948, alignment));
    }
    sky *= clamp(vSkyLight, 0.0, 1.0);

    // Only the plane used by the mirrored camera can share its screen UV.
    // A zero height covers disabled, empty, underwater and unmirrored passes.
    float height = global.water_projection.w;
    if (height <= 0.0 || abs(vFragPosWorld.y + height) > 0.01) return sky;
    vec2 slope = vec2(dot(N.xz, vec2(V.z, -V.x)), dot(N.xz, V.xz));
    // Stay inside UvRect::scissor's guard band. Fade out before the linear
    // sampler could reach across a screen edge.
    vec2 uv = gl_FragCoord.xy / global.viewport_size.xy + clamp(slope * 0.04, -0.004, 0.004);
    vec2 border = min(uv, 1.0 - uv) * vec2(textureSize(uReflection, 0));
    float weight = smoothstep(0.5, 3.0, min(border.x, border.y));
    if (weight == 0.0) return sky;
    vec4 hit = textureLod(uReflection, uv, 0.0) * weight;
    return hit.rgb + sky * (1.0 - hit.a);
}
