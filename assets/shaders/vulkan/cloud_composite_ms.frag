#version 450
layout(location = 0) in vec2 uv;
layout(location = 0) out vec4 FragColor;
layout(set = 0, binding = 0) uniform sampler2DMS cloudColor;
layout(push_constant) uniform Resolve { int index; } pc;

void main() {
    ivec2 pixel = ivec2(uv * vec2(textureSize(cloudColor)));
    vec4 sum = texelFetch(cloudColor, pixel, pc.index);
    if (sum.a <= 0.0) discard;
    gl_SampleMask[0] = 1 << pc.index;
    FragColor = vec4(sum.rgb / sum.a, 1.0 - exp2(-sum.a));
}
