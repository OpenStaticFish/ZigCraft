#include "stream_edge.glsl"

layout(push_constant) uniform Resolve {
    int index;
    float fogEnd;
    mat4 inverseViewProjection;
} pc;

vec4 resolveCloud(vec4 sum, ivec2 pixel, int index) {
    if (sum.a <= 0.0) discard;
    float alpha = 1.0 - exp2(-sum.a);
    vec3 color = sum.rgb / sum.a;
    // Only the front resolve with water and fog enabled needs the rear sum.
    if (pc.fogEnd > 0.0) {
        vec4 rear = texelFetch(rearColor, pixel, index);
        if (rear.a > 0.0) {
            float depth = texelFetch(waterDepth, pixel, index).r;
            vec2 ndc = gl_FragCoord.xy / vec2(textureSizeCloud) * 2.0 - 1.0;
            vec4 water = pc.inverseViewProjection * vec4(ndc.x, -ndc.y, depth, 1.0);
            float fade = streamEdge(water.xz / water.w, pc.fogEnd);
            // Over already contributes (1-frontAlpha)*rearAlpha. Keep both
            // opacities and shift only the color weights to the dry ratio:
            // frontAlpha * weight = combinedAlpha * frontThickness / total.
            float total = sum.a + rear.a;
            float weight = (1.0 - exp2(-total)) * sum.a / (total * max(alpha, 1e-8));
            color = mix(color, rear.rgb / rear.a, fade * clamp(1.0 - weight, 0.0, 1.0));
        }
    }
    return vec4(color, alpha);
}
