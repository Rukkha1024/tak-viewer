#version 150
// Runs once per pose. Its outputs are kept in a buffer that every pane draws from.
in vec3 position;
in vec3 normal;
in float part;
in vec4 joints;
in vec4 weights;
uniform sampler2D pose_tex;
uniform vec4 capsule_from[9], capsule_to[9];
uniform int capsule_count;
out vec3 s_position, s_normal;
out vec2 s_near_missing;

float contact(vec3 p, vec3 n) {
    float free = 1.0;
    for (int k = 0; k < capsule_count; ++k) {
        if (int(capsule_to[k].w) == int(part)) continue;
        vec3 a = capsule_from[k].xyz;
        vec3 ab = capsule_to[k].xyz - a;
        vec3 q = a + clamp(dot(p - a, ab) / max(dot(ab, ab), 1e-18), 0.0, 1.0) * ab - p;
        float far = max(length(q), 1e-6), r = min(capsule_from[k].w / far, 1.0);
        free *= 1.0 - 0.55 * clamp(0.8 * dot(q, n) / far + 0.2, 0.0, 1.0) * r * r;
    }
    return max(free, 0.45);
}

void main() {
    vec3 p = vec3(0.0);
    vec3 n = vec3(0.0);
    float missing = 0.0;
    for (int k = 0; k < 4; ++k) {
        if (weights[k] <= 0.0) continue;
        int j = int(joints[k]);
        vec4 a = texelFetch(pose_tex, ivec2(0,j),0);
        vec4 b = texelFetch(pose_tex, ivec2(1,j),0);
        vec4 c = texelFetch(pose_tex, ivec2(2,j),0);
        p += weights[k] * vec3(dot(a, vec4(position,1)), dot(b, vec4(position,1)), dot(c, vec4(position,1)));
        n += weights[k] * vec3(dot(a.xyz, normal), dot(b.xyz, normal), dot(c.xyz, normal));
        missing += 1.0 - texelFetch(pose_tex, ivec2(3,j),0).x;
    }
    s_position = p;
    s_normal = n;
    s_near_missing = vec2(contact(p, n / max(length(n), 1e-10)), missing);
    gl_Position = vec4(0.0, 0.0, 0.0, 1.0);
}
