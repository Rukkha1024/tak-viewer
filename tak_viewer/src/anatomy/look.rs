//! Pixel and contact formulas from the atlas. Keep in sync with skin.vert and skin.frag.
use super::*;

#[derive(Clone, Copy)]
pub(super) struct Capsule {
    pub start: Vec3,
    pub end: Vec3,
    pub radius: f32,
    pub part: u8,
}

/// Use the sized rest joint positions and their current matrices.
/// Where a visible joint stands in this pose.
pub(super) fn joint(model: &Model, pose: &Pose, j: usize) -> Option<Vec3> {
    if !pose.visible[j] {
        return None;
    }
    let [x, y, z] = model.joints[j].position;
    Some(Vec3::from_arr(pose.matrices[j].map(|r| {
        r[0] * x + r[1] * y + r[2] * z + r[3]
    })))
}

pub(super) fn capsules(model: &Model, pose: &Pose) -> Vec<Capsule> {
    let joint = |j: usize| joint(model, pose, j);
    model.capsules.iter().filter_map(|c| {
        let a = joint(c.start)?;
        let b = joint(c.end)?;
        let ab = b - a;
        Some(Capsule {
            start: a + ab * c.first,
            end: a + ab * c.last,
            radius: c.radius,
            part: c.part,
        })
    }).collect()
}

pub(super) fn contact(p: Vec3, n: Vec3, part: u8, capsules: &[Capsule]) -> f32 {
    let n = n.normalized();
    let mut free: f32 = 1.;
    for c in capsules.iter().filter(|c| c.part != part) {
        let a = c.start;
        let (x, y, z) = (c.end.x - a.x, c.end.y - a.y, c.end.z - a.z);
        let dot = (p.x - a.x) * x + (p.y - a.y) * y + (p.z - a.z) * z;
        let along = (dot / (x * x + y * y + z * z).max(1e-18)).clamp(0., 1.);
        let (u, v, w) = (
            a.x + x * along - p.x,
            a.y + y * along - p.y,
            a.z + z * along - p.z,
        );
        let far = (u * u + v * v + w * w).sqrt().max(1e-6);
        let facing = (0.8 * (u * n.x + v * n.y + w * n.z) / far + 0.2).clamp(0., 1.);
        let r = (c.radius / far).min(1.);
        free *= 1. - 0.55 * facing * r * r;
    }
    free.max(0.45)
}

#[derive(Clone, Copy)]
pub(super) struct Sample {
    pub position: Vec3,
    pub normal: Vec3,
    pub open: f32,
    pub seam: f32,
    pub firm: f32,
    pub near: f32,
}

impl Sample {
    pub fn mix(samples: [Self; 3], w: [f32; 3]) -> Self {
        let [a, b, c] = samples;
        let blend = |u: Vec3, v: Vec3, t: Vec3| Vec3 {
            x: u.x * w[0] + v.x * w[1] + t.x * w[2],
            y: u.y * w[0] + v.y * w[1] + t.y * w[2],
            z: u.z * w[0] + v.z * w[1] + t.z * w[2],
        };
        Self {
            position: blend(a.position, b.position, c.position),
            normal: blend(a.normal, b.normal, c.normal),
            open: a.open * w[0] + b.open * w[1] + c.open * w[2],
            seam: a.seam * w[0] + b.seam * w[1] + c.seam * w[2],
            firm: a.firm * w[0] + b.firm * w[1] + c.firm * w[2],
            near: a.near * w[0] + b.near * w[1] + c.near * w[2],
        }
    }
}

/// Surface gradient of the signed seam distance, in metres per metre.
pub(super) fn slope(samples: [Sample; 3]) -> f32 {
    let [p, q, r] = samples;
    let delta = |v: Vec3| [v.x - p.position.x, v.y - p.position.y, v.z - p.position.z];
    let dot = |a: [f32; 3], b: [f32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let (a, b) = (delta(q.position), delta(r.position));
    let (x, y) = (q.seam - p.seam, r.seam - p.seam);
    let (aa, ab, bb) = (dot(a, a), dot(a, b), dot(b, b));
    ((bb * x * x - 2. * ab * x * y + aa * y * y).max(0.)
        / (aa * bb - ab * ab).max(1e-18)).sqrt()
}

/// Runs across the slanted lines on a muscle without a signal, one line per unit, 14 mm apart.
/// Taken from the body at rest, so the lines lie on the skin and move with it.
pub(super) fn line_at([x, y, z]: [f32; 3]) -> f32 {
    (x.abs() + y * 0.8 + z * 0.5) / 0.014
}

/// What a pixel takes from the body at rest.
#[derive(Clone, Copy, Default)]
pub(super) struct Rest {
    /// See `line_at`.
    pub line: f32,
    /// Change of `line` over one pixel.
    pub step: f32,
    /// Height along the back in vertebrae.
    pub level: f32,
}

/// Share of light the lines leave.
/// Lines too fine to see become an even tone of the same mean, so nothing flickers in small pictures.
fn lines(rest: Rest, amount: f32) -> f32 {
    let (at, step) = (rest.line, rest.step.max(1e-4));
    let line = 1. - smoothstep(0.34 - step, 0.34 + step, (at - at.floor() - 0.5).abs() * 2.);
    let even = smoothstep(0.22, 0.5, step);
    1. - amount * (0.45 * line * (1. - even) + 0.15 * even)
}

fn smoothstep(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0., 1.);
    t * t * (3. - 2. * t)
}

pub(super) fn linear(c: f32) -> f32 {
    if c < 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

pub(super) fn srgb(c: f32) -> f32 {
    let c = c.clamp(0., 1.);
    if c < 0.0031308 { c * 12.92 } else { 1.055 * c.powf(1. / 2.4) - 0.055 }
}

#[derive(Clone, Copy)]
pub(super) struct Lighting {
    pub surface: Surface,
    rgb: [f32; 3],
    to_key: Vec3,
    to_fill: Vec3,
}

pub(super) fn lighting(surface: Surface, projection: Projection) -> Lighting {
    let [right, camera_up, toward] = projection.axes;
    Lighting {
        surface,
        rgb: std::array::from_fn(|i| linear(surface.color[i])),
        to_key: (right * -0.62 + camera_up * 0.72 + toward * 0.62).normalized(),
        to_fill: (right * 0.95 + camera_up * 0.10 + toward * 0.20).normalized(),
    }
}

pub(super) fn shade(surface: Surface, s: Sample, slope: f32, rest: Rest, projection: Projection,
    image_height: f32, veil: bool) -> [f32; 4] {
    shade_lit(&lighting(surface, projection), s, slope, rest, projection, image_height, veil)
}

/// One covered sample in premultiplied sRGB. Reuse the camera axes and
/// linear palette for every visible sample of the same cell. `rest` counts where `Surface::needs_rest`.
pub(super) fn shade_lit(light: &Lighting, s: Sample, slope: f32, rest: Rest, projection: Projection,
    image_height: f32, veil: bool) -> [f32; 4] {
    // Keep the component order and single-precision rounding of Vec3.
    let dot = |a: Vec3, b: Vec3| a.x * b.x + a.y * b.y + a.z * b.z;
    let unit = |a: Vec3| {
        let len = dot(a, a).sqrt();
        let k = if len > 0. { 1. / len } else { 1. };
        Vec3 {
            x: a.x * k,
            y: a.y * k,
            z: a.z * k,
        }
    };
    let mut n = unit(s.normal);
    let v = if projection.orthographic {
        projection.axes[2]
    } else {
        let (e, p) = (projection.eye, s.position);
        unit(Vec3 {
            x: e.x - p.x,
            y: e.y - p.y,
            z: e.z - p.z,
        })
    };
    let nv = dot(n, v);
    if veil {
        let rim = 1. - nv.abs().min(1.);
        let edge = (-s.seam.abs() / 0.0025).exp() * s.firm;
        let a = 0.07 + 0.55 * rim.powf(2.2) + 0.12 * edge;
        let c = [0.40, 0.46, 0.55].map(|c| srgb(c * (0.775 + 0.225 * n.y)) * a);
        return [c[0], c[1], c[2], a];
    }
    if nv < -0.2 {
        n = Vec3 {
            x: -n.x,
            y: -n.y,
            z: -n.z,
        };
    }
    let nv = dot(n, v).clamp(0., 1.);
    let up = 0.5 + 0.5 * n.y;
    let Lighting {
        to_key,
        to_fill,
        surface,
        ..
    } = *light;
    let key = ((dot(n, to_key) + 0.25) / 1.25).clamp(0., 1.).powf(1.35);
    let fill = dot(n, to_fill).clamp(0., 1.);
    let bone = surface.layer == Layer::Bones;
    let shine = dot(
        n,
        unit(Vec3 {
            x: to_key.x + v.x,
            y: to_key.y + v.y,
            z: to_key.z + v.z,
        }),
    )
    .clamp(0., 1.)
    .powi(20)
        * if bone { 0.06 } else { 0.055 };
    let strength = surface.color[3];
    let ao = (1. - strength * strength * (0.85 - 0.85 * s.open.clamp(0., 1.).powf(1.2))) * s.near;
    let pixel = projection.metres_per_pixel(s.position, image_height);
    let close = smoothstep(-0.008, -0.003, s.seam);
    let (base, finish) = match surface.places {
        Some(places) => muscle::along(places, rest.level),
        None => (light.rgb, surface.finish),
    };
    let base = if finish < 0. {
        let left = lines(rest, -finish);
        base.map(|c| c * left)
    } else { base };
    let own = finish.max(0.) * 0.6 * (0.55 + 0.45 * ao);
    let line = (1. - smoothstep(-0.0005 - 0.5 * pixel, 0.002_f32.max(0.9 * pixel) + 0.5 * pixel,
        s.seam / slope.max(1.))) * close * s.firm;
    let groove = (-s.seam.abs() / 0.008).exp() * (0.2 + 0.8 * s.firm) * (0.3 + 0.7 * close);
    let edge = (2. * strength - 1.).max(0.);
    let dark = (1. - edge * if bone { 0.40 } else { 0.66 } * line)
        * (1. - edge * if bone { 0.25 } else { 0.48 } * groove);
    let rgb = std::array::from_fn::<_, 3, _>(|i| {
        let lit = key * [1., 0.98, 0.95][i] + fill * [0.105, 0.110, 0.118][i]
            + [0.108, 0.110, 0.114][i] + [0.090, 0.092, 0.095][i] * up
            + 0.16 * nv * nv + 0.40 * (1. - nv).powi(3) * (0.35 + 0.65 * up);
        let c = (base[i] * lit + shine * key) * ao * dark + base[i] * own;
        srgb(1.22 * c / (1. + 0.40 * c))
    });
    [rgb[0], rgb[1], rgb[2], 1.]
}
