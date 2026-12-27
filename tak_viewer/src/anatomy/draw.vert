#version 150
in vec3 position;
in vec3 normal;
in vec2 near_missing;
in vec4 look_cell;
uniform sampler2D palette_tex;
uniform vec4 camera[4];
uniform int layer_pass, xray;
#ifdef GAPS
#define v_position raw_position
#define v_normal raw_normal
#define v_look raw_look
#define v_near raw_near
#define cell raw_cell
#define v_rest raw_rest
#endif
centroid out vec3 v_position, v_normal, v_look;
out float v_near;
#ifdef GAPS
out float missing;
#endif
flat out int cell;
#ifdef SIGNAL
in vec2 rest;
out vec2 v_rest;
#endif

void main() {
    cell = int(look_cell.w);
    v_position = position;
    v_normal = normal;
    v_look = look_cell.xyz;
    v_near = near_missing.x;
#ifdef SIGNAL
    v_rest = rest;
#endif
#ifdef GAPS
    missing = near_missing.y;
#endif
    // A triangle belongs to one cell, so a hidden cell leaves the picture here as a whole. The
    // pixel stage then needs no discard and the depth test can skip covered pixels early.
    vec4 flags = texelFetch(palette_tex, ivec2(1,cell),0);
    bool chosen = flags.y > 0.5;
    int layer = int(flags.x);
    bool shown = flags.z >= 0.5 && (layer_pass >= 0 ? layer == layer_pass && !chosen
                                                    : xray == 0 || chosen || layer == 1);
    vec4 world = vec4(position,1);
    gl_Position = shown ? vec4(dot(camera[0],world), dot(camera[1],world), dot(camera[2],world), dot(camera[3],world))
                        : vec4(0.0, 0.0, 2.0, 1.0);
}
