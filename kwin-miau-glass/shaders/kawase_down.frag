uniform sampler2D tex;
uniform vec2 halfpixel;
uniform float offset;
in vec2 v_uv;
out vec4 fragColor;

void main() {
    vec2 o = halfpixel * offset;
    vec4 sum = texture(tex, v_uv) * 4.0;
    sum += texture(tex, v_uv - o);
    sum += texture(tex, v_uv + o);
    sum += texture(tex, v_uv + vec2(o.x, -o.y));
    sum += texture(tex, v_uv - vec2(o.x, -o.y));
    fragColor = sum / 8.0;
}
