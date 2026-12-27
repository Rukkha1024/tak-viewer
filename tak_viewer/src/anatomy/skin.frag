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
    vec3 c = (linear(base.rgb) * lit + shine * key) * ao;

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
    // The opaque layer has no fractional alpha. Reserve zero for empty space.
    // A repeated tag can only leave a step between those two cells untouched.
    float tag = tag_cells ? float(1 + cell % 255) / 255.0 : 1.0;
    out_color = vec4(srgb(1.22 * c / (1.0 + 0.40 * c)), tag);
}
