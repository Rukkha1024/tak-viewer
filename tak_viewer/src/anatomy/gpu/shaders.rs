//! Shader sources, their variants and linking.
use super::*;

pub(super) unsafe fn program(
    gl: &glow::Context,
    vertex: &str,
    fragment: &str,
    attrs: &[&str],
    kept: &[&str],
) -> Result<glow::Program, String> {
    // Missing is a vertex property. Interpolation at a sample outside a
    // primitive can change its sign, so reject the primitive before rasterization.
    const GAPS: &str = "layout(triangles) in;
layout(triangle_strip, max_vertices=3) out;
centroid in vec3 raw_position[], raw_normal[], raw_look[];
in float raw_near[], missing[];
flat in int raw_cell[];
#ifdef SIGNAL
in vec2 raw_rest[];
out vec2 v_rest;
#endif
centroid out vec3 v_position, v_normal, v_look;
out float v_near;
flat out int cell;
void main() {
    if (missing[0]+missing[1]+missing[2] > 0.0) return;
    for (int i=0; i<3; ++i) {
        v_position=raw_position[i]; v_normal=raw_normal[i]; v_look=raw_look[i];
        v_near=raw_near[i]; cell=raw_cell[i];
#ifdef SIGNAL
        v_rest=raw_rest[i];
#endif
        gl_Position=gl_in[i].gl_Position;
        EmitVertex();
    }
    EndPrimitive();
}";
    let geometry = vertex.contains("#define GAPS").then(|| {
        let signal = if vertex.contains("#define SIGNAL") { "#define SIGNAL\n" } else { "" };
        format!("#version 150\n{signal}{GAPS}")
    });
    let program = gl.create_program()?;
    for (kind, source) in [
        (glow::VERTEX_SHADER, vertex),
        (glow::FRAGMENT_SHADER, fragment),
    ].into_iter().chain(geometry.as_deref().map(|source| (glow::GEOMETRY_SHADER, source))) {
        let shader = gl.create_shader(kind)?;
        gl.shader_source(shader, source);
        gl.compile_shader(shader);
        if !gl.get_shader_compile_status(shader) {
            let error = gl.get_shader_info_log(shader);
            gl.delete_shader(shader);
            gl.delete_program(program);
            return Err(error);
        }
        gl.attach_shader(program, shader);
        gl.delete_shader(shader);
    }
    for (i, attr) in attrs.iter().enumerate() {
        gl.bind_attrib_location(program, i as u32, attr);
    }
    if !kept.is_empty() {
        gl.transform_feedback_varyings(program, kept, glow::INTERLEAVED_ATTRIBS);
    }
    gl.link_program(program);
    if !gl.get_program_link_status(program) {
        let error = gl.get_program_info_log(program);
        gl.delete_program(program);
        return Err(error);
    }
    Ok(program)
}

pub(super) const COMPOSITE_VERTEX: &str = "#version 150\nout vec2 uv;\nvoid main(){vec2 p=vec2((gl_VertexID<<1)&2,gl_VertexID&2); uv=p; gl_Position=vec4(p*2.0-1.0,0,1);}";
pub(super) const COMPOSITE_FRAGMENT: &str = "#version 150
uniform sampler2D image_tex;
uniform vec4 extent;
uniform int method;
uniform sampler2D before0, before1, before2, before3;
uniform int prior_mask, prior_filter;
uniform float transition;
int edge_mode;
in vec2 uv;
out vec4 color;

// Same step test as cpu::edge_color. Opaque alpha holds a cell tag until
// this lookup. The translucent passes keep their premultiplied opacity.
float tag(vec4 p) { return edge_mode == 1 ? p.a : sign(p.a); }
vec4 rgba(vec4 p) { return edge_mode == 1 ? vec4(p.rgb, sign(p.a)) : p; }
vec4 delta(vec4 c, vec4 n, vec4 a, vec4 b, float da, float db) {
    if (tag(c) == tag(n)) return vec4(0);
    float ends = (tag(a) == da ? 1.0 : 0.0) + (tag(b) == db ? 1.0 : 0.0);
    return (rgba(n) - rgba(c)) * (ends / 16.0);
}
void read_layer(sampler2D source, int which) {
    edge_mode = which;
    if (edge_mode == 0) {
        color = texture(source, min(uv * extent.xy, extent.zw));
        return;
    }
    ivec2 size = textureSize(source, 0);
    ivec2 p = ivec2(uv * vec2(size));
    vec4 c = texelFetch(source, p, 0);
    color = rgba(c);
    if (p.x <= 0 || p.y <= 0 || p.x >= size.x-1 || p.y >= size.y-1) return;
    ivec2 x = ivec2(1,0), y = ivec2(0,1);
    vec4 l = texelFetch(source, p-x, 0), r = texelFetch(source, p+x, 0);
    vec4 t = texelFetch(source, p+y, 0), b = texelFetch(source, p-y, 0);
    if (all(equal(vec4(tag(c)), vec4(tag(l),tag(r),tag(t),tag(b))))) return;
    float lt = tag(texelFetch(source, p-x+y, 0)), rt = tag(texelFetch(source, p+x+y, 0));
    float lb = tag(texelFetch(source, p-x-y, 0)), rb = tag(texelFetch(source, p+x-y, 0));
    color += delta(c,l,t,b,lt,lb) + delta(c,r,t,b,rt,rb)
           + delta(c,t,l,r,lt,rt) + delta(c,b,l,r,lb,rb);
}
void over(sampler2D source, int which, inout vec4 prior) {
    read_layer(source, which);
    prior = color + prior*(1.0-color.a);
}
void main() {
    read_layer(image_tex, method);
    if (prior_mask == 0) return;
    vec4 next = color, prior = vec4(0);
    if ((prior_mask & 1)!=0) over(before0, prior_filter, prior);
    if ((prior_mask & 2)!=0) over(before1, prior_filter*2, prior);
    if ((prior_mask & 4)!=0) over(before2, prior_filter*2, prior);
    if ((prior_mask & 8)!=0) over(before3, prior_filter*2, prior);
    color = mix(prior, next, transition);
}";

/// Programs that draw the moved vertices: all joints seen, and with joints missing. `signal` adds the own light
/// and the slanted lines of EMG Colors. Without it both sources are what they were before that display existed.
pub(super) unsafe fn draw_programs(gl: &glow::Context, flat: bool, signal: bool) -> Result<[glow::Program; 2], String> {
    let variant = |gaps: bool| {
        let define = |source: &str| {
            let gaps = if gaps { "#define GAPS\n" } else { "" };
            let signal = if signal { muscle::shader_constants() } else { String::new() };
            source.replacen("#version 150\n", &format!("#version 150\n{gaps}{signal}"), 1)
        };
        let fragment = if flat {
            "#version 150\nout vec4 color; void main(){color=vec4(1.0);}"
        } else { include_str!("../skin.frag") };
        program(gl, &define(include_str!("../draw.vert")), &define(fragment),
            &["position", "normal", "near_missing", "look_cell", "rest"], &[])
    };
    let first = variant(false)?;
    variant(true).map(|second| [first, second]).inspect_err(|_| gl.delete_program(first))
}
