#version 450

layout(location = 0) in vec2 uv;
layout(location = 0) out vec4 FragColor;
layout(set = 0, binding = 0) uniform sampler2D cloudColor;

void main() {
    vec4 sum = texture(cloudColor, uv);
    if (sum.a <= 0.0) discard;
    FragColor = vec4(sum.rgb / sum.a, 1.0 - exp2(-sum.a));
}
