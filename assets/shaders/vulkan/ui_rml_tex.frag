#version 450

layout(location = 0) in vec4 v_color;
layout(location = 1) in vec2 v_uv;

layout(location = 0) out vec4 frag_color;

layout(set = 0, binding = 0) uniform sampler2D ui_texture;
layout(push_constant) uniform AtlasMode {
    layout(offset = 72) float premultiplied;
} pc;

void main() {
    vec4 texel = texture(ui_texture, v_uv);
    // Inventory icons share the world atlas. UI blending uses straight RGB.
    if (pc.premultiplied > 0.5 && texel.a > 0.0)
        texel.rgb /= texel.a;
    frag_color = texel * v_color;
}
