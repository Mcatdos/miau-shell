// Real-time 60/120 FPS GPU Liquid Glass shader for KWin 6 + MiauShell
// Engine 0: MiauLiquidGlass (MiauLauncher Snell-law lens + bevel/chroma/specular)
// Engine 1: Liquid Glass de yoshuke123 (faithful GLSL port of ryohsuke1231/liquid-glass)

uniform sampler2D u_sharp;
uniform sampler2D u_blur;
uniform vec2 u_sharp_max;     // part of each texture that is in use
uniform vec2 u_blur_max;

// Geometry in capture-local logical pixels (top-left origin)
uniform vec2  u_cap_size;      // logical size of capture texture
uniform vec2  u_center;        // panel center inside capture (logical px)
uniform vec2  u_half_size;     // panel half-size (w/2, h/2) before scale
uniform float u_radius;        // corner radius (logical px)
uniform vec2  u_scale;         // live soap-bubble (scale_x, scale_y)
uniform float u_rot_rad;       // live soap-bubble tilt in radians
uniform int   u_scale_first;   // order used by KWin when it moves the window: scale after rotating
uniform float u_alpha;         // overall alpha 0..1

// Engine & theme
uniform int   u_engine;        // 0 = MiauLiquidGlass, 1 = Yoshuke123
uniform int   u_use_liquid;    // 1 = liquid refraction, 0 = classic frosted
uniform int   u_dark;          // 1 = dark veil, 0 = light veil
uniform vec3  u_glass_color;  // tint of the glass
uniform vec3  u_edge_color;   // reflections on the rim
uniform float u_passthrough;   // tint opacity 0.02..0.92

// MiauLiquidGlass uniforms
uniform float u_bevel;
uniform float u_profile;
uniform float u_thickness;
uniform float u_rim;
uniform float u_refraction;
uniform float u_frost;
uniform float u_rim_clear;
uniform float u_chroma;
uniform float u_specular;
uniform float u_shade;
uniform float u_saturation;
uniform float u_tint;
uniform float u_ior;

// Liquid Glass de yoshuke123 (ryohsuke1231/liquid-glass) uniforms
uniform float u_y_max_z;
uniform float u_y_disp_scale;
uniform float u_y_profile_n;
uniform float u_y_ior;
uniform float u_y_chroma;
uniform float u_y_corner_smooth;
uniform float u_y_rim_width;
uniform float u_y_rim_intensity;
uniform float u_y_rim_dir_pow;
uniform float u_y_rim_pow;
uniform float u_y_specular;
uniform float u_y_shininess;
uniform float u_y_sheen;
uniform float u_y_light_deg;
uniform float u_y_ao_intensity;
uniform float u_y_ao_radius;
uniform float u_y_tint_strength;
uniform float u_y_blur_mix;
uniform int   u_y_oklab_hl;
uniform int   u_y_lens_flip;

in vec2 v_uv;
out vec4 fragColor;

float sdCircleRoundRect(vec2 p, vec2 b, float r) {
    vec2 q = abs(p) - b + vec2(r);
    return length(max(q, 0.0)) + min(max(q.x, q.y), 0.0) - r;
}

float sdSquircleRoundRect(vec2 p, vec2 b, float r, float expN) {
    vec2 q = abs(p) - b + vec2(r);
    vec2 o = max(q, 0.0);
    float cd = (abs(expN - 2.0) < 0.05)
        ? length(o)
        : ((o.x == 0.0 && o.y == 0.0) ? 0.0 : pow(pow(o.x, expN) + pow(o.y, expN), 1.0 / expN));
    return cd + min(max(q.x, q.y), 0.0) - r;
}

vec2 sdSquircleDir(vec2 p, vec2 b, float r, float expN) {
    vec2 q = abs(p) - b + vec2(r);
    if (max(q.x, q.y) < 0.0) {
        return (q.x > q.y) ? vec2(p.x >= 0.0 ? 1.0 : -1.0, 0.0)
                           : vec2(0.0, p.y >= 0.0 ? 1.0 : -1.0);
    }
    vec2 u = max(q, 0.0) / max(max(q.x, q.y), 1.0e-5);
    vec2 g = pow(u, vec2(max(expN - 1.0, 1.0))) + vec2(1.0e-6);
    return vec2(p.x >= 0.0 ? 1.0 : -1.0, p.y >= 0.0 ? 1.0 : -1.0) * normalize(g);
}

vec2 clampUV(vec2 uv) {
    vec2 m = vec2(1.5) / max(u_cap_size, vec2(4.0));
    return clamp(uv, m, vec2(1.0) - m);
}

vec3 sampleBG(vec2 uv, float blurMix) {
    vec2 c = clampUV(uv);
    if (blurMix <= 0.01) return texture(u_sharp, c * u_sharp_max).rgb;
    if (blurMix >= 0.99) return texture(u_blur, c * u_blur_max).rgb;
    return mix(texture(u_sharp, c * u_sharp_max).rgb, texture(u_blur, c * u_blur_max).rgb, blurMix);
}

// Oklab backdrop-colored highlights from ryohsuke1231/liquid-glass
vec3 toOklab(vec3 c) {
    vec3 lin = pow(max(c, 0.0), vec3(2.2));
    vec3 lms = vec3(
        dot(lin, vec3(0.41222147, 0.53633254, 0.05144599)),
        dot(lin, vec3(0.21190350, 0.68069955, 0.10739696)),
        dot(lin, vec3(0.08830246, 0.28171884, 0.62997870)));
    lms = pow(max(lms, 0.0), vec3(1.0 / 3.0));
    return vec3(
        dot(lms, vec3(0.21045426, 0.79361779, -0.00407205)),
        dot(lms, vec3(1.97799850, -2.42859221, 0.45059371)),
        dot(lms, vec3(0.02590404, 0.78277177, -0.80867577)));
}

vec3 oklabToLinear(vec3 lab) {
    vec3 lms = vec3(
        dot(lab, vec3(1.0,  0.39633778,  0.21580376)),
        dot(lab, vec3(1.0, -0.10556135, -0.06385417)),
        dot(lab, vec3(1.0, -0.08948418, -1.29148555)));
    lms = lms * lms * lms;
    return vec3(
        dot(lms, vec3( 4.07674166, -3.30771159,  0.23096993)),
        dot(lms, vec3(-1.26843800,  2.60975740, -0.34131940)),
        dot(lms, vec3(-0.00419609, -0.70341861,  1.70761470)));
}

float gamutRoom(float from, float delta) {
    if (delta > 1.0e-6) return (1.0 - from) / delta;
    if (delta < -1.0e-6) return -from / delta;
    return 1.0;
}

vec3 backdropHighlight(vec3 base, vec3 lit, float light) {
    vec3 litLab = toOklab(lit);
    vec2 baseChroma = toOklab(base).yz * 1.25;
    litLab.yz = mix(litLab.yz, baseChroma, clamp(light * 4.0, 0.0, 1.0));
    vec3 from = pow(max(lit, 0.0), vec3(2.2));
    vec3 delta = oklabToLinear(litLab) - from;
    float t = min(min(gamutRoom(from.r, delta.r), gamutRoom(from.g, delta.g)),
                  min(gamutRoom(from.b, delta.b), 1.0));
    return pow(clamp(from + delta * max(t, 0.0), 0.0, 1.0), vec3(1.0 / 2.2));
}

float ditherLSB(vec2 p) {
    return (fract(sin(dot(p, vec2(12.9898, 78.233))) * 43758.5453) - 0.5) / 255.0;
}

float miauHeight(float u, float n) {
    float c = clamp(1.0 - u, 0.0, 1.0);
    return pow(max(1.0 - pow(c, n), 0.0), 1.0 / n);
}

float yoshHeight(float dVal, float band, float n, float zScale) {
    if (dVal > 1.0) return 0.0;
    float t = clamp(max(-dVal, 0.0) / band, 0.0, 1.0);
    float invT = clamp(1.0 - t, 0.0, 1.0);
    float h = pow(max(1.0 - pow(invT, n), 0.0), 1.0 / n) * zScale;
    float fade = 1.0 - smoothstep(-1.0, 1.0, dVal);
    return h * fade;
}

void main() {
    // Capture-local pixel coordinate (top-left origin: v_uv.y = 1 is top in GL FBO, 0 is bottom)
    vec2 px = vec2(v_uv.x * u_cap_size.x, (1.0 - v_uv.y) * u_cap_size.y);

    // Transform into unrotated, unscaled panel-local coordinates (centered at 0,0)
    vec2 dRel = px - u_center;
    float cs = cos(-u_rot_rad);
    float sn = sin(-u_rot_rad);
    vec2 inv = 1.0 / max(u_scale, vec2(0.1));
    vec2 q = (u_scale_first != 0) ? dRel * inv : dRel;
    vec2 localP = vec2(q.x * cs - q.y * sn, q.x * sn + q.y * cs);
    if (u_scale_first == 0) localP *= inv;

    vec2 b = max(u_half_size, vec2(2.0));
    float minHalf = min(b.x, b.y);
    float r = clamp(u_radius, 0.0, minHalf);

    // Base glass veil color
    vec3 veilRgb = u_glass_color;

    // =========================================================================
    // ENGINE 1: Liquid Glass de yoshuke123 (ryohsuke1231/liquid-glass)
    // =========================================================================
    if (u_engine == 1 && u_use_liquid != 0) {
        float expN = 2.0 + clamp(u_y_corner_smooth, 0.0, 1.0) * 2.4;
        float d = sdSquircleRoundRect(localP, b, r, expN);
        float aa = clamp(0.5 - d, 0.0, 1.0);
        if (aa <= 0.001) discard;

        float band = max(min(22.0, minHalf), 1.0);
        float lensScale = band / 22.0;
        float zScale = clamp(u_y_max_z, 5.0, 220.0) * 0.14 * lensScale;
        float nShape = clamp(u_y_profile_n, 1.05, 10.0);
        float depth = max(-d, 0.0);

        vec2 dir = sdSquircleDir(localP, b, r, expN);
        float e = clamp(min(b.x, b.y) / 280.0, 0.45, 1.20);
        float slope = (yoshHeight(d + e, band, nShape, zScale)
                     - yoshHeight(d - e, band, nShape, zScale)) / (2.0 * e);
        vec2 lensGrad = dir * slope;
        vec2 gradH = (u_y_lens_flip != 0) ? -lensGrad : lensGrad;

        vec3 normal = normalize(vec3(-gradH.x, -gradH.y, 1.0));
        vec3 lightNormal = normalize(vec3(-lensGrad.x, -lensGrad.y, 1.0));

        // Snell's law refraction with EDGE_LENS_FALLOFF = 2.4
        vec2 dispPx = vec2(0.0);
        float eta = 1.0 / clamp(u_y_ior, 1.05, 3.5);
        vec3 refr = refract(vec3(0.0, 0.0, -1.0), normal, eta);
        if (length(refr) > 0.0001 && d <= 0.0) {
            float safeZ = max(-refr.z, 0.15);
            float edgeT = clamp(1.0 - depth / band, 0.0, 1.0);
            float lensShape = pow(edgeT, 2.4);
            dispPx = (refr.xy / safeZ) * u_y_disp_scale * lensShape * lensScale;
            float maxD = min(96.0, 0.30 * min(b.x, b.y) * 2.0);
            float dl = length(dispPx);
            if (dl > maxD && dl > 1.0e-4) dispPx *= maxD / dl;
        }

        // Rotate displacement back to screen space (flip Y for OpenGL UV)
        float cf = cos(u_rot_rad);
        float sf = sin(u_rot_rad);
        vec2 worldDisp = vec2(dispPx.x * cf - dispPx.y * sf, dispPx.x * sf + dispPx.y * cf);
        vec2 dispUV = vec2(worldDisp.x / u_cap_size.x, -worldDisp.y / u_cap_size.y);
        vec2 refUV = v_uv + dispUV;

        vec3 bg;
        if (u_y_chroma > 0.005 && dot(worldDisp, worldDisp) > 0.15) {
            vec2 cUV = dispUV * clamp(u_y_chroma, 0.0, 1.0);
            bg = vec3(
                sampleBG(refUV - cUV, u_y_blur_mix).r,
                sampleBG(refUV,       u_y_blur_mix).g,
                sampleBG(refUV + cUV, u_y_blur_mix).b
            );
        } else {
            bg = sampleBG(refUV, u_y_blur_mix);
        }

        float tintAmt = clamp(u_y_tint_strength * (0.45 + 1.15 * u_passthrough), 0.0, 0.80);
        vec3 baseColor = mix(bg, veilRgb, tintAmt);

        // Exact ryohsuke1231 directional Fresnel rim + opposite-side inner AO + specular + sheen
        float ang = radians(u_y_light_deg);
        vec3 lightDir = normalize(vec3(cos(ang), sin(ang), 0.38));
        vec3 viewDir = vec3(0.0, 0.0, 1.0);
        vec3 reflectDir = reflect(-lightDir, lightNormal);

        float safeRW = max(u_y_rim_width, 0.001);
        float edgeBand = (1.0 - smoothstep(0.0, safeRW, abs(d))) * step(0.0005, u_y_rim_width);
        float rimDot = 1.0 - max(dot(lightNormal, viewDir), 0.0);
        float rimFresnel = pow(max(rimDot, 0.0), max(u_y_rim_pow, 0.01));
        float lightMask = pow(abs(dot(lightNormal, lightDir)), max(u_y_rim_dir_pow, 1.0));

        float aoMask = 1.0 - smoothstep(0.0, max(u_y_ao_radius, 0.01), depth);
        baseColor *= (1.0 - aoMask * clamp(u_y_ao_intensity, 0.0, 1.0) * (1.0 - lightMask));

        float rimShape = mix(pow(edgeBand, 0.85), rimFresnel, 0.55) * edgeBand;
        float finalRim = rimShape * lightMask * u_y_rim_intensity;
        float specLight = pow(max(dot(reflectDir, viewDir), 0.0), max(u_y_shininess, 1.0))
                        * u_y_specular * mix(0.25, 1.0, aa) * clamp(edgeBand + aa * 0.65, 0.0, 1.0);
        float sheenLight = pow(max(dot(lightNormal, lightDir), 0.0), 1.65)
                         * mix(1.0, 0.55, edgeBand) * u_y_sheen;
        float addedLight = finalRim + specLight + edgeBand * 0.01 + sheenLight;

        vec3 lit = mix(baseColor, u_edge_color, clamp(addedLight, 0.0, 1.0));
        float maxC = max(lit.r, max(lit.g, lit.b));
        if (maxC > 1.0) lit /= maxC;
        lit = max(lit, 0.0);
        if (u_y_oklab_hl != 0 && addedLight > 0.005) {
            lit = backdropHighlight(baseColor, lit, addedLight);
        }

        float outA = aa * u_alpha;
        lit = clamp(lit + ditherLSB(px), 0.0, 1.0);
        fragColor = vec4(lit * outA, outA);
        return;
    }

    // =========================================================================
    // ENGINE 0: MiauLiquidGlass (or Classic frosted when u_use_liquid == 0)
    // =========================================================================
    float d = sdCircleRoundRect(localP, b, r);
    float aa = clamp(0.5 - d, 0.0, 1.0);
    if (aa <= 0.001) discard;

    if (u_use_liquid == 0) {
        vec3 bg = sampleBG(v_uv, 1.0);
        vec3 col = mix(bg, veilRgb, clamp(u_passthrough * 0.72, 0.04, 0.72));
        if (-d <= 1.35) {
            float diag = clamp(((localP.x / (2.0 * b.x) + 0.5) + (localP.y / (2.0 * b.y) + 0.5)) * 0.5, 0.0, 1.0);
            col = mix(col, u_edge_color, clamp(0.45 * (1.0 - diag * 0.65), 0.1, 0.5));
        }
        float outA = aa * u_alpha;
        fragColor = vec4(col * outA, outA);
        return;
    }

    float bevel = clamp(u_bevel, 1.0, minHalf);
    float depth = max(-d, 0.0);
    float u = clamp(depth / bevel, 0.0, 1.0);
    float nProf = max(u_profile, 1.05);

    vec2 dir = sdSquircleDir(localP, b, r, 2.0);
    float du = 1.0 / 128.0;
    float slope = ((miauHeight(min(u + du, 1.0), nProf) - miauHeight(max(u - du, 0.0), nProf)) / (2.0 * du))
                * u_thickness * 0.5;
    float invNl = inversesqrt(slope * slope + 1.0);
    float nx = slope * invNl;
    float nz = invNl;

    float eta = 1.0 / max(u_ior, 1.01);
    float k = 1.0 - eta * eta * (1.0 - nz * nz);
    float dispMag = 0.0;
    if (k > 0.0 && depth < bevel) {
        float coef = eta * nz - sqrt(k);
        float rx = coef * nx;
        float rz = -eta + coef * nz;
        dispMag = min(abs(rx) / max(-rz, 0.08), 8.0);
    }

    // MiauLauncher displacement vector + optical edge curvature
    vec2 dispLocal = -dir * dispMag * (u_refraction / 2.5);
    float cf = cos(u_rot_rad);
    float sf = sin(u_rot_rad);
    vec2 worldDisp = vec2(dispLocal.x * cf - dispLocal.y * sf, dispLocal.x * sf + dispLocal.y * cf);
    vec2 dispUV = vec2(worldDisp.x / u_cap_size.x, -worldDisp.y / u_cap_size.y);

    float eCurv = clamp(dispMag * 0.32, 0.0, 1.0);
    float edgeFrost = clamp(u_frost * (1.0 - eCurv * clamp(u_rim_clear, 0.0, 1.0)), 0.0, 1.0);

    vec3 col;
    if (eCurv > 0.02) {
        vec2 uvG = v_uv + dispUV;
        if (abs(u_chroma) > 0.005) {
            vec2 cUV = dispUV * u_chroma;
            col = vec3(
                sampleBG(v_uv + dispUV + cUV, edgeFrost).r,
                sampleBG(uvG,                 edgeFrost).g,
                sampleBG(v_uv + dispUV - cUV, edgeFrost).b
            );
        } else {
            col = sampleBG(uvG, edgeFrost);
        }
    } else {
        col = sampleBG(v_uv, clamp(u_frost, 0.0, 1.0));
    }

    // Saturation
    float luma = dot(col, vec3(0.2126, 0.7152, 0.0722));
    col = max(vec3(luma) + (col - vec3(luma)) * u_saturation, 0.0);

    // Subtle translucent tint veil respecting user's live_passthrough_alpha + tint
    float tintMix = clamp(u_passthrough * (0.20 + 0.65 * clamp(u_tint, 0.0, 1.5)), 0.02, 0.78);
    col = mix(col, veilRgb, tintMix);

    // Inner edge shade
    float shadeMul = clamp(1.0 - u_shade * eCurv * 0.42, 0.45, 1.45);
    col = max(col * shadeMul, 0.0);

    // Crisp dual specular rim highlight (upper-left primary + lower-right liquid bounce)
    float rimW = max(u_rim, 0.35);
    float rimBand = 1.0 - smoothstep(0.0, rimW * 2.2, depth);
    float lightDot = dot(dir, vec2(-0.7071, -0.7071));
    float primarySpec = pow(max(lightDot, 0.0), 2.2) * rimBand * u_specular * 0.75;
    float bounceSpec  = pow(max(-lightDot, 0.0), 2.5) * rimBand * u_specular * 0.26;
    float spec = clamp(primarySpec + bounceSpec, 0.0, 1.0);
    col = clamp(mix(col, u_edge_color, spec), 0.0, 1.0);

    float outA = aa * u_alpha;
    col = clamp(col + ditherLSB(px), 0.0, 1.0);
    fragColor = vec4(col * outA, outA);
}
