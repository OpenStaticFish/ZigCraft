#version 450

layout(location = 0) in vec2 uv;
layout(location = 0) out vec4 FragColor;
layout(set = 0, binding = 0) uniform sampler2D cloudColor;
layout(set = 0, binding = 1) uniform sampler2D cloudMoments;

void main() {
    vec2 moments = texture(cloudMoments, uv).rg;
    if (moments.y <= 0.0) discard;
    gl_FragDepth = moments.x / (64.0 * moments.y);
    vec4 sum = texture(cloudColor, uv);
    FragColor = vec4(sum.rgb / moments.y, 1.0 - exp2(-sum.a));
}
