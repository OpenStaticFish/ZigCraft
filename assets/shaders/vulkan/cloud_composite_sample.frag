#version 450
layout(location = 0) in vec2 uv;
layout(location = 0) out vec4 FragColor;
layout(set = 0, binding = 0) uniform sampler2DMS cloudColor;

void main() {
    ivec2 pixel = ivec2(uv * vec2(textureSize(cloudColor)));
    vec4 sum = texelFetch(cloudColor, pixel, gl_SampleID);
    if (sum.a <= 0.0) discard;
    FragColor = vec4(sum.rgb / sum.a, 1.0 - exp2(-sum.a));
}
