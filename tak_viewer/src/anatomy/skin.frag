#version 150
// Same shading formulas as look.rs.
uniform sampler2D palette_tex;
uniform int layer_pass;
uniform vec3 camera_axes[3];
uniform vec3 eye;
uniform float pixel;
uniform bool ortho;
uniform bool tag_cells;
centroid in vec3 v_position, v_normal, v_look;
in float v_near;
flat in int cell;
#ifdef SIGNAL
in vec2 v_rest;

// muscle::ink and tak_core::anatomy::back::strength_at. The constants come from there.
vec3 ink(float strength) {
    vec3 lab = strength < MIDDLE ? mix(LAB_0, LAB_1, strength / MIDDLE)
                                 : mix(LAB_1, LAB_2, (strength - MIDDLE) / (1.0 - MIDDLE));
    vec3 c = vec3(lab.x + 0.3963377774 * lab.y + 0.2158037573 * lab.z,
                  lab.x - 0.1055613458 * lab.y - 0.0638541728 * lab.z,
                  lab.x - 0.0894841775 * lab.y - 1.2914855480 * lab.z);
    c = c * c * c;
    return max(vec3(4.0767416621 * c.x - 3.3077115913 * c.y + 0.2309699292 * c.z,
                    -1.2684380046 * c.x + 2.6097574011 * c.y - 0.3413193965 * c.z,
                    -0.0041960863 * c.x - 0.7034186147 * c.y + 1.7076147010 * c.z), vec3(0.0));
}
// Below zero: -1 no electrode, -2 no value.
float strength_at(float level, vec3 places) {
    float own = level < BORDERS.x ? places.x : level < BORDERS.y ? places.y : places.z;
    if (own < 0.0) return own;
    if (level >= ELECTRODES.x && level < ELECTRODES.y && min(places.x, places.y) >= 0.0)
        return mix(places.x, places.y, (level - ELECTRODES.x) / (ELECTRODES.y - ELECTRODES.x));
    if (level >= ELECTRODES.y && level < ELECTRODES.z && min(places.y, places.z) >= 0.0)
        return mix(places.y, places.z, (level - ELECTRODES.y) / (ELECTRODES.z - ELECTRODES.y));
    return own;
}
#endif
out vec4 out_color;

vec3 linear(vec3 c) { return mix(c / 12.92, pow((c + 0.055) / 1.055, vec3(2.4)), step(vec3(0.04045), c)); }
vec3 srgb(vec3 c) {
    c = clamp(c, 0.0, 1.0);
    return mix(c * 12.92, 1.055 * pow(c, vec3(1.0 / 2.4)) - 0.055, step(vec3(0.0031308), c));
}

void main() {
    vec4 base = texelFetch(palette_tex, ivec2(0,cell),0);
    vec4 flags = texelFetch(palette_tex, ivec2(1,cell),0);
    int layer = int(flags.x);

    mat3 axes = mat3(camera_axes[0], camera_axes[1], camera_axes[2]);
    vec3 n = v_normal / max(length(v_normal), 1e-10);
    vec3 v = ortho ? axes[2] : normalize(eye - v_position);
    float seam = v_look.y, firm = v_look.z;
    if (layer_pass >= 0) {
        float rim = 1.0 - min(abs(dot(n, v)), 1.0);
        float a = 0.07 + 0.55 * pow(rim, 2.2) + 0.12 * exp(-abs(seam) / 0.0025) * firm;
        vec3 c = srgb(vec3(0.40, 0.46, 0.55) * (0.775 + 0.225 * n.y));
        out_color = vec4(c * a, a);
        return;
    }

    if (dot(n, v) < -0.2) n = -n;
    bool bone = layer == 1;
    float strength = base.a, up = 0.5 + 0.5 * n.y, nv = clamp(dot(n, v), 0.0, 1.0);
    vec3 to_key = axes * normalize(vec3(-0.62, 0.72, 0.62));
    vec3 to_fill = axes * normalize(vec3(0.95, 0.10, 0.20));
    float key = pow(clamp((dot(n, to_key) + 0.25) / 1.25, 0.0, 1.0), 1.35);
    float fill = clamp(dot(n, to_fill), 0.0, 1.0);
    float shine = pow(clamp(dot(n, normalize(to_key + v)), 0.0, 1.0), 20.0) * (bone ? 0.06 : 0.055);
    vec3 lit = key * vec3(1.00, 0.98, 0.95) + fill * vec3(0.105, 0.110, 0.118)
             + vec3(0.108, 0.110, 0.114) + vec3(0.090, 0.092, 0.095) * up + 0.16 * nv * nv
             + 0.40 * pow(1.0 - nv, 3.0) * (0.35 + 0.65 * up);
    float ao = (1.0 - strength * strength * (0.85 - 0.85 * pow(clamp(v_look.x, 0.0, 1.0), 1.2))) * v_near;
#ifdef SIGNAL
    // flags.w: above 0 own light of a muscle with a signal, below 0 slanted lines on one without.
    // 2 marks the long back muscle. Its three strengths stand in place of the color.
    vec3 skin = linear(base.rgb);
    float finish = flags.w, across = max(fwidth(v_rest.x), 1e-4);
    if (finish > 1.5) {
        float signal = strength_at(v_rest.y, base.rgb);
        skin = signal >= 0.0 ? ink(signal) : signal > -1.5 ? NO_ELECTRODE : NO_VALUE;
        finish = signal >= 0.0 ? OWN_LIGHT : -1.0;
    }
    if (finish < 0.0) {
        float stripe = 1.0 - smoothstep(0.34 - across, 0.34 + across, abs(fract(v_rest.x) - 0.5) * 2.0);
        skin *= 1.0 + finish * mix(0.45 * stripe, 0.15, smoothstep(0.22, 0.5, across));
    }
    vec3 c = (skin * lit + shine * key) * ao;
#else
    vec3 c = (linear(base.rgb) * lit + shine * key) * ao;
#endif

    vec3 a = dFdx(v_position), b = dFdy(v_position);
    float sx = dFdx(seam), sy = dFdy(seam), aa = dot(a, a), ab = dot(a, b), bb = dot(b, b);
    float slope = sqrt(max(bb * sx * sx - 2.0 * ab * sx * sy + aa * sy * sy, 0.0) / max(aa * bb - ab * ab, 1e-18));
    float size = ortho ? pixel : pixel * dot(eye - v_position, axes[2]);
    float line = 1.0 - smoothstep(-0.0005 - 0.5 * size, max(0.0020, 0.9 * size) + 0.5 * size, seam / max(slope, 1.0));
    float close = smoothstep(-0.008, -0.003, seam);
    line *= close * firm;
    float groove = exp(-abs(seam) / 0.0080) * (0.2 + 0.8 * firm) * (0.3 + 0.7 * close);
    float edge = max(2.0 * strength - 1.0, 0.0);
    c *= (1.0 - edge * (bone ? 0.40 : 0.66) * line) * (1.0 - edge * (bone ? 0.25 : 0.48) * groove);
#ifdef SIGNAL
    c += skin * max(finish, 0.0) * 0.6 * (0.55 + 0.45 * ao);
#endif
    // The opaque layer has no fractional alpha. Reserve zero for empty space.
    // A repeated tag can only leave a step between those two cells untouched.
    float tag = tag_cells ? float(1 + cell % 255) / 255.0 : 1.0;
    out_color = vec4(srgb(1.22 * c / (1.0 + 0.40 * c)), tag);
}
