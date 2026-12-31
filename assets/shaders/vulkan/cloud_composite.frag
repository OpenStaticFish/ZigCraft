#version 450

layout(location = 0) in vec2 uv;
layout(location = 0) out vec4 FragColor;
layout(set = 0, binding = 0) uniform sampler2D cloudColor;
layout(set = 0, binding = 1) uniform sampler2D cloudDepth;

void main() {
    // One shell per ray. Never blend both the entrance and exit of a cell.
    float depth = texture(cloudDepth, uv).r;
    if (depth <= 0.0) discard;
    gl_FragDepth = depth;
    FragColor = texture(cloudColor, uv);
}
