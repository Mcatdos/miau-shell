uniform sampler2D tex;
uniform vec2 halfpixel;
uniform float offset;
in vec2 v_uv;
out vec4 fragColor;

void main() {
    vec2 o = halfpixel * offset;
    vec4 sum = texture(tex, v_uv + vec2(-o.x * 2.0, 0.0));
    sum += texture(tex, v_uv + vec2(-o.x, o.y)) * 2.0;
    sum += texture(tex, v_uv + vec2(0.0, o.y * 2.0));
    sum += texture(tex, v_uv + vec2(o.x, o.y)) * 2.0;
    sum += texture(tex, v_uv + vec2(o.x * 2.0, 0.0));
    sum += texture(tex, v_uv + vec2(o.x, -o.y)) * 2.0;
    sum += texture(tex, v_uv + vec2(0.0, -o.y * 2.0));
    sum += texture(tex, v_uv + vec2(-o.x, -o.y)) * 2.0;
    fragColor = sum / 12.0;
}
