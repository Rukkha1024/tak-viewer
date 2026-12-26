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
        let ab = c.end - c.start;
        let along = ((p - c.start).dot(ab) / ab.dot(ab).max(1e-18)).clamp(0., 1.);
        let q = c.start + ab * along - p;
        let far = q.length().max(1e-6);
        let facing = (0.8 * q.dot(n) / far + 0.2).clamp(0., 1.);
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
        Self {
            position: a.position * w[0] + b.position * w[1] + c.position * w[2],
            normal: a.normal * w[0] + b.normal * w[1] + c.normal * w[2],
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
    let (a, b) = (q.position - p.position, r.position - p.position);
    let (x, y) = (q.seam - p.seam, r.seam - p.seam);
    let (aa, ab, bb) = (a.dot(a), a.dot(b), b.dot(b));
    ((bb * x * x - 2. * ab * x * y + aa * y * y).max(0.)
        / (aa * bb - ab * ab).max(1e-18)).sqrt()
}

fn smoothstep(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0., 1.);
    t * t * (3. - 2. * t)
}

fn linear(c: f32) -> f32 {
    if c < 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

fn srgb(c: f32) -> f32 {
    let c = c.clamp(0., 1.);
    if c < 0.0031308 { c * 12.92 } else { 1.055 * c.powf(1. / 2.4) - 0.055 }
}

/// One covered sample in premultiplied sRGB, with either solid or veil shading.
pub(super) fn shade(surface: Surface, s: Sample, slope: f32, projection: Projection,
    image_height: f32, veil: bool) -> [f32; 4] {
    let mut n = s.normal.normalized();
    let v = projection.towards_eye(s.position);
    let nv = n.dot(v);
    if veil {
        let rim = 1. - nv.abs().min(1.);
        let edge = (-s.seam.abs() / 0.0025).exp() * s.firm;
        let a = 0.07 + 0.55 * rim.powf(2.2) + 0.12 * edge;
        let c = [0.40, 0.46, 0.55].map(|c| srgb(c * (0.775 + 0.225 * n.y)) * a);
        return [c[0], c[1], c[2], a];
    }
    if nv < -0.2 { n = n * -1.; }
    let nv = n.dot(v).clamp(0., 1.);
    let up = 0.5 + 0.5 * n.y;
    let [right, camera_up, toward] = projection.axes;
    let to_key = (right * -0.62 + camera_up * 0.72 + toward * 0.62).normalized();
    let to_fill = (right * 0.95 + camera_up * 0.10 + toward * 0.20).normalized();
    let key = ((n.dot(to_key) + 0.25) / 1.25).clamp(0., 1.).powf(1.35);
    let fill = n.dot(to_fill).clamp(0., 1.);
    let bone = surface.layer == Layer::Bones;
    let shine = n.dot((to_key + v).normalized()).clamp(0., 1.).powi(20)
        * if bone { 0.06 } else { 0.055 };
    let strength = surface.color[3];
    let ao = (1. - strength * strength * (0.85 - 0.85 * s.open.clamp(0., 1.).powf(1.2))) * s.near;
    let pixel = projection.metres_per_pixel(s.position, image_height);
    let close = smoothstep(-0.008, -0.003, s.seam);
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
        let c = (linear(surface.color[i]) * lit + shine * key) * ao * dark;
        srgb(1.22 * c / (1. + 0.40 * c))
    });
    [rgb[0], rgb[1], rgb[2], 1.]
}
