uniform sampler2D tex;
uniform vec2 halfpixel;
uniform float offset;
uniform vec2 uvMax; // the texture may be bigger than what was drawn in it
in vec2 v_uv;
out vec4 fragColor;

vec4 at(vec2 uv) {
    return texture(tex, clamp(uv, halfpixel, uvMax - halfpixel));
}

void main() {
    vec2 o = halfpixel * offset;
    vec4 sum = at(v_uv) * 4.0;
    sum += at(v_uv - o);
    sum += at(v_uv + o);
    sum += at(v_uv + vec2(o.x, -o.y));
    sum += at(v_uv - vec2(o.x, -o.y));
    fragColor = sum / 8.0;
}
