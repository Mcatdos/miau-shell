uniform mat4 modelViewProjectionMatrix;
in vec4 position;
in vec2 texcoord;
out vec2 v_uv;

void main() {
    v_uv = texcoord;
    gl_Position = modelViewProjectionMatrix * position;
}
