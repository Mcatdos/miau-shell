uniform mat4 modelViewProjectionMatrix;
in vec4 vertex;
in vec2 texCoord;
out vec2 v_uv;

void main() {
    v_uv = texCoord;
    gl_Position = modelViewProjectionMatrix * vertex;
}
