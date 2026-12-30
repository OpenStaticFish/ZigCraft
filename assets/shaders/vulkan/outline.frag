#version 450
// Unlit, camera-relative selection and debug lines.
layout(location = 0) in vec3 vColor;
layout(location = 0) out vec4 color;
void main() {
    color = vec4(vColor, 1.0);
}
