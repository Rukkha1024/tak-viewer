//! Display-only atlas and pose. Coordinates are metres in rest and viewer world space.
use serde::{Deserialize, Serialize};
use std::io::Read;

mod math;
pub mod back;
pub mod gap;
mod joint_width;
mod landmark;
mod landmark_math;
pub mod fit;
pub mod take;
#[cfg(test)]
mod fit_tests;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[repr(u8)]
pub enum Layer {
    Muscles,
    Bones,
    Connective,
    Shell,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Structure {
    pub id: String,
    pub name: String,
    pub group: String,
    pub layer: Layer,
    pub side: String,
    pub cell: u16,
    pub joints: Vec<u16>,
    pub attachments: Vec<Attachment>,
    pub surface: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Attachment {
    pub joint: u16,
    pub offset: [f32; 3],
    pub wraps: Vec<Wrap>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Wrap {
    pub joint: u16,
    pub radius: f32,
    pub side: [f32; 3],
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Joint {
    pub name: String,
    pub parent: Option<u16>,
    pub position: [f32; 3],
    #[serde(default)]
    pub helper: Option<HelperJoint>,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct HelperJoint {
    pub source: u16,
    pub share: f64,
}

/// Contact capsule between two fitted joint centres. The part number excludes self-contact.
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct Capsule {
    pub start: usize,
    pub end: usize,
    pub first: f32,
    pub last: f32,
    pub radius: f32,
    pub part: u8,
}

/// Samples of the shoulder blade and rib surfaces, with the blade's rest axes.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Blade {
    pub joint: usize,
    pub about_joint: usize,
    pub axes: [[f64; 3]; 3],
    pub points: Vec<u32>,
    pub ribs: Vec<[u32; 3]>,
}

#[derive(Clone, Copy, Debug)]
pub struct Vertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
    /// Frozen palette cell, including fascia patch cells.
    pub structure: u16,
    pub open: f32,
    /// Signed distance in metres from the edge shared with a neighboring structure.
    pub seam: f32,
    pub firm: f32,
    pub part: u8,
    pub joints: [u16; 4],
    pub weights: [f32; 4],
    /// Signed shares of the right/left hip socket shift, applied at static sizing.
    pub inner_thigh: [f32; 2],
    /// Height along the long back muscle for `back::strength_at`. 0 on every other structure, and near the sacrum.
    pub level: f32,
}

#[derive(Clone, Debug)]
pub struct Model {
    pub vertices: Vec<Vertex>,
    pub indices: Vec<u32>,
    /// Lighter triangle lists for small or far pictures, from fine to coarse. Each uses vertices of
    /// the list before it.
    pub lighter: Vec<Lighter>,
    pub structures: Vec<Structure>,
    pub joints: Vec<Joint>,
    /// Palette cell -> structure index. Fascia patches resolve to their covering structure.
    pub cells: Vec<Option<usize>>,
    /// Per-cell partial body mask frozen with the asset's skin weights.
    pub lower_cells: Vec<bool>,
    /// Underlying structures that can tint fascia patches in solid mode.
    pub patch_deep: Vec<Vec<usize>>,
    /// Filler palette cells are display-only, with no selection or X-ray surface.
    pub filler_cells: Vec<bool>,
    pub default_colors: [[u8; 3]; 4],
    pub shown_alone: f32,
    pub capsules: Vec<Capsule>,
    pub blades: Vec<Blade>,
    /// Original public head shell triangles for the static fit.
    pub head_fit_triangles: Vec<[[f32; 3]; 3]>,
}

#[derive(Clone, Debug)]
pub struct Lighter {
    /// Largest distance in metres from the full surface.
    pub error: f32,
    pub indices: Vec<u32>,
}

#[derive(Serialize, Deserialize)]
struct LighterEntry {
    error: f32,
    indices: usize,
}

#[derive(Serialize, Deserialize)]
struct Metadata {
    joints: Vec<Joint>,
    structures: Vec<Structure>,
    cells: Vec<Option<usize>>,
    lower_cells: Vec<bool>,
    patch_deep: Vec<Vec<usize>>,
    #[serde(default)]
    filler_cells: Vec<bool>,
    #[serde(default = "default_colors")]
    default_colors: [[u8; 3]; 4],
    #[serde(default = "shown_alone")]
    shown_alone: f32,
    #[serde(default)]
    capsules: Vec<Capsule>,
    #[serde(default)]
    blades: Vec<Blade>,
    #[serde(default)]
    head_fit_triangles: Vec<[[f32; 3]; 3]>,
    #[serde(default)]
    lighter: Vec<LighterEntry>,
}

fn default_colors() -> [[u8; 3]; 4] {
    [[150, 152, 158], [232, 226, 205], [196, 198, 202], [150, 152, 158]]
}

fn shown_alone() -> f32 { 0.4828 }

const MAGIC: &[u8; 8] = b"ANATOMY2";
const LEGACY_MAGIC: &[u8; 8] = b"ANATOMY1";
pub const ATTRIBUTION: &str = "human-muscle-rig © 2026 Robin Neubauer, licensed under CC BY 4.0 (https://creativecommons.org/licenses/by/4.0/). Adapted from BodyParts3D, © The Database Center for Life Science licensed under CC Attribution 4.0 International (https://dbarchive.biosciencedbc.jp/en/bodyparts3d/). Changes: revised mesh and rig, muscles of the lower back, neck, shoulder, chest, abdomen, arm, hand, hip, thigh, calf and foot reshaped or built anew after textbook descriptions, plantaris, dorsal interossei of the foot, external oblique aponeurosis and a dark neck filler added, baked normals and shading, quantized normals and weights, and viewer rendering.";
const VERTEX_BYTES: usize = 53;
const LEGACY_VERTEX_BYTES: usize = 33;
const MAX_DECODED: u64 = 64 * 1024 * 1024;

impl Model {
    /// Decode the bundled atlas only when requested by the anatomy owner.
    pub fn bundled() -> Result<Self, String> {
        Self::from_bytes(include_bytes!("../assets/anatomy.bin"))
    }

    /// ANATOMY2 (or ANATOMY1 for older reference meshes) followed by one Zstandard frame.
    /// The decoded header is three LE u32
    /// counts (metadata bytes, vertices, indices), then JSON metadata and packed arrays.
    pub fn from_bytes(asset: &[u8]) -> Result<Self, String> {
        let (compressed, vertex_bytes, legacy) = if let Some(data) = asset.strip_prefix(MAGIC) {
            (data, VERTEX_BYTES, false)
        } else if let Some(data) = asset.strip_prefix(LEGACY_MAGIC) {
            (data, LEGACY_VERTEX_BYTES, true)
        } else {
            return Err("Invalid anatomy header".into());
        };
        let mut raw = Vec::new();
        zstd::stream::read::Decoder::new(compressed)
            .map_err(|e| e.to_string())?
            .take(MAX_DECODED + 1)
            .read_to_end(&mut raw)
            .map_err(|e| e.to_string())?;
        if raw.len() < 12 || raw.len() as u64 > MAX_DECODED {
            return Err("Invalid anatomy length".into());
        }
        let count = |i: usize| u32::from_le_bytes(raw[i..i + 4].try_into().unwrap()) as usize;
        let (meta_len, vertex_count, index_count) = (count(0), count(4), count(8));
        let start = 12usize
            .checked_add(meta_len)
            .ok_or("Anatomy metadata overflow")?;
        let index_start = start
            .checked_add(
                vertex_count
                    .checked_mul(vertex_bytes)
                    .ok_or("Anatomy vertex overflow")?,
            )
            .ok_or("Anatomy vertex overflow")?;
        let end = index_start
            .checked_add(index_count.checked_mul(4).ok_or("Anatomy index overflow")?)
            .ok_or("Anatomy index overflow")?;
        if end > raw.len() || index_count % 3 != 0 || vertex_count == 0 {
            return Err("Anatomy counts do not match".into());
        }
        let mut meta: Metadata = serde_json::from_slice(&raw[12..start]).map_err(|e| e.to_string())?;
        let extra = meta.lighter.iter().try_fold(end, |sum, list| {
            (list.indices > 0 && list.indices % 3 == 0 && list.error > 0. && list.error.is_finite())
                .then(|| list.indices.checked_mul(4)?.checked_add(sum)).flatten()
        });
        if extra != Some(raw.len()) || meta.lighter.windows(2).any(|w| w[0].error >= w[1].error) {
            return Err("Anatomy counts do not match".into());
        }
        if legacy && meta.filler_cells.is_empty() {
            meta.filler_cells.resize(meta.cells.len(), false);
        }
        if meta.joints.is_empty()
            || meta.joints.len() > 96
            || meta.cells.is_empty()
            || meta.cells.len() > u16::MAX as usize
            || meta.lower_cells.len() != meta.cells.len()
            || meta.patch_deep.len() != meta.cells.len()
            || meta.filler_cells.len() != meta.cells.len()
            || meta
                .patch_deep
                .iter()
                .flatten()
                .any(|&i| i >= meta.structures.len())
            || meta
                .cells
                .iter()
                .flatten()
                .any(|&i| i >= meta.structures.len())
            || meta
                .structures
                .iter()
                .enumerate()
                .any(|(i, s)| meta.cells.get(s.cell as usize) != Some(&Some(i)))
            || meta.joints.iter().enumerate().any(|(i, j)| {
                j.parent.is_some_and(|p| p as usize >= i)
                    || !j.position.iter().all(|p| p.is_finite())
                    || j.helper.is_some_and(|h| h.source as usize >= i
                        || j.parent.is_none() || meta.joints[h.source as usize].parent != j.parent
                        || !(0. ..=1.).contains(&h.share))
            })
            || meta.structures.iter().any(|s| {
                s.joints.iter().any(|&j| j as usize >= meta.joints.len())
                    || s.attachments.iter().any(|a| {
                        a.joint as usize >= meta.joints.len()
                            || a.wraps
                                .iter()
                                .any(|w| w.joint as usize >= meta.joints.len())
                    })
            })
        {
            return Err("Invalid anatomy metadata references".into());
        }
        if !(0. ..=1.).contains(&meta.shown_alone)
            || (!legacy && (meta.capsules.len() != 9 || meta.blades.len() != 2 || meta.head_fit_triangles.is_empty()))
            || meta.head_fit_triangles.iter().flatten().flatten().any(|x| !x.is_finite())
            || meta.capsules.iter().any(|c| {
                c.start >= meta.joints.len() || c.end >= meta.joints.len() || c.part >= 5
                    || !c.first.is_finite() || !c.last.is_finite() || !(c.radius > 0. && c.radius.is_finite())
            })
            || meta.blades.iter().any(|b| {
                b.joint >= meta.joints.len() || b.about_joint >= meta.joints.len()
                    || b.points.is_empty() || b.ribs.is_empty()
                    || b.axes.iter().flatten().any(|x| !x.is_finite())
                    || b.points.iter().chain(b.ribs.iter().flatten()).any(|&i| i as usize >= vertex_count)
            })
            || meta.filler_cells.iter().enumerate().any(|(cell, &filler)| {
                filler && meta.cells[cell].is_none_or(|i| meta.structures[i].group != "filler")
            })
        {
            return Err("Invalid anatomy look or region tables".into());
        }
        let mut vertices = Vec::with_capacity(vertex_count);
        for v in raw[start..index_start].chunks_exact(vertex_bytes) {
            let u16_at = |i| u16::from_le_bytes(v[i..i + 2].try_into().unwrap());
            let f32_at = |i| f32::from_le_bytes(v[i..i + 4].try_into().unwrap());
            let position = std::array::from_fn(|i| {
                f32_at(i * 4)
            });
            let normal = std::array::from_fn(|i| {
                i16::from_le_bytes(v[12 + i * 2..14 + i * 2].try_into().unwrap()) as f32 / 32767.
            });
            let structure = u16_at(18);
            let (open, seam, firm, part, inner_thigh, joint_offset) = if legacy {
                let shade = v[20] as f32 / 255.;
                let open = ((0.42 + 0.58 * shade - 0.15) / 0.85).powf(1. / 1.2);
                (open, 0., 0., 0, [0.; 2], 21)
            } else {
                (f32_at(20), f32_at(24), f32_at(28), v[32], [f32_at(45), f32_at(49)], 33)
            };
            let joints = std::array::from_fn(|i| v[joint_offset + i] as u16);
            let mut weights = std::array::from_fn(|i| u16_at(joint_offset + 4 + i * 2) as f32);
            let sum = weights.iter().sum::<f32>();
            if !position.iter().all(|v| v.is_finite())
                || !(0. ..=1.).contains(&open)
                || !seam.is_finite()
                || !(0. ..=1.).contains(&firm)
                || part >= 5
                || !inner_thigh.iter().all(|x| (-1. ..=1.).contains(x))
                || sum <= 0.
                || joints.iter().any(|&j| j as usize >= meta.joints.len())
                || !meta
                    .cells
                    .get(structure as usize)
                    .is_some_and(Option::is_some)
            {
                return Err("Invalid anatomy vertex".into());
            }
            for w in &mut weights {
                *w /= sum;
            }
            vertices.push(Vertex {
                position,
                normal,
                structure,
                open,
                seam,
                firm,
                part,
                joints,
                weights,
                inner_thigh,
                level: 0.,
            });
        }
        if !legacy {
            back::set_levels(&mut vertices, &meta.structures)?;
        }
        let mut lists = raw[index_start..]
            .chunks_exact(4)
            .map(|a| u32::from_le_bytes(a.try_into().unwrap()));
        let indices: Vec<_> = lists.by_ref().take(index_count).collect();
        let lighter: Vec<_> = meta.lighter.iter()
            .map(|list| Lighter { error: list.error, indices: lists.by_ref().take(list.indices).collect() })
            .collect();
        for tri in indices.chunks_exact(3).chain(lighter.iter().flat_map(|list| list.indices.chunks_exact(3))) {
            if tri.iter().any(|&i| i as usize >= vertices.len()) {
                return Err("Invalid anatomy triangle index".into());
            }
            let cell = vertices[tri[0] as usize].structure;
            if tri.iter().any(|&i| vertices[i as usize].structure != cell) {
                return Err("Mixed anatomy palette cell in triangle".into());
            }
        }
        Ok(Self {
            vertices,
            indices,
            lighter,
            structures: meta.structures,
            joints: meta.joints,
            cells: meta.cells,
            lower_cells: meta.lower_cells,
            patch_deep: meta.patch_deep,
            filler_cells: meta.filler_cells,
            default_colors: meta.default_colors,
            shown_alone: meta.shown_alone,
            capsules: meta.capsules,
            blades: meta.blades,
            head_fit_triangles: meta.head_fit_triangles,
        })
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Pose {
    /// Row-major [R | t - R * P_rest], one per joint in model order.
    pub matrices: Vec<[[f32; 4]; 3]>,
    pub visible: Vec<bool>,
}

impl Pose {
    pub fn rest(model: &Model) -> Self {
        Self {
            matrices: vec![
                [[1., 0., 0., 0.], [0., 1., 0., 0.], [0., 0., 1., 0.]];
                model.joints.len()
            ],
            visible: vec![true; model.joints.len()],
        }
    }

    pub fn matches(&self, model: &Model) -> bool {
        self.matrices.len() == model.joints.len() && self.visible.len() == model.joints.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bundled_atlas_validates_and_rest_pose_matches() {
        let model = Model::bundled().unwrap();
        assert!(!model.vertices.is_empty() && !model.indices.is_empty());
        assert!(model.joints.iter().any(|j| j.name == "pelvis"));
        assert!(model.structures.iter().any(|s| s.id == "femur_r"));
        assert!(Pose::rest(&model).matches(&model));
        assert!(Model::from_bytes(b"not an anatomy asset").is_err());
        assert!(Model::from_bytes(b"ANATOMY1").is_err());
    }

    #[test]
    fn upgraded_atlas_has_baked_look_and_region_tables() {
        let model = Model::bundled().unwrap();
        assert!(include_bytes!("../assets/anatomy.bin").len() < 4_000_000);
        assert_eq!(model.vertices.len(), 92_596);
        assert_eq!(model.indices.len() / 3, 176_585);
        assert_eq!(model.joints.len(), 80);
        assert_eq!(model.capsules.len(), 9);
        assert_eq!(model.blades.len(), 2);
        assert_eq!(model.head_fit_triangles.len(), 1_642);
        assert!(model.head_fit_triangles.iter().flatten().flatten().all(|x| x.is_finite()));
        assert_eq!(model.default_colors[Layer::Connective as usize], [196, 198, 202]);
        assert!((model.shown_alone - 0.4828).abs() < 1e-6);
        assert!(model.vertices.iter().any(|v| v.seam < 0.));
        assert!(model.vertices.iter().any(|v| v.inner_thigh.iter().any(|&s| s < 0.)));
        assert!(model.vertices.iter().any(|v| v.part == 4));
        assert!(model.vertices.iter().any(|v| v.open < 0.5 && v.firm > 0.5));
        assert_eq!(model.filler_cells.iter().filter(|&&x| x).count(), 4);
        assert_eq!(model.lighter.iter().map(|l| l.error).collect::<Vec<_>>(), [0.002, 0.004, 0.008]);
        let cells = |list: &[u32]| list.iter().map(|&i| model.vertices[i as usize].structure).collect::<std::collections::BTreeSet<_>>();
        let mut last = model.indices.clone();
        for list in &model.lighter {
            let known: std::collections::BTreeSet<_> = last.iter().collect();
            assert!(list.indices.len() * 5 < last.len() * 3, "each list drops at least two fifths");
            assert!(list.indices.iter().all(|i| known.contains(i)), "only vertices of the list before");
            assert_eq!(cells(&list.indices), cells(&model.indices), "no structure is lost");
            last = list.indices.clone();
        }
        for s in model.structures.iter().filter(|s| s.group == "filler") {
            assert!(model.filler_cells[s.cell as usize]);
            assert_eq!(model.lower_cells[s.cell as usize], !s.id.starts_with("neck"));
        }
        for id in ["patella_r", "patella_l", "iliotibial_tract_r", "iliotibial_tract_l"] {
            let s = model.structures.iter().find(|s| s.id == id).unwrap();
            assert!(model.lower_cells[s.cell as usize]);
            assert!(s.joints.iter().any(|&j| j >= 76));
        }
        for (j, name, share) in [(76, "kneecap_r", 0.7), (77, "kneecap_l", 0.7), (78, "tract_r", 0.35), (79, "tract_l", 0.35)] {
            assert_eq!(model.joints[j].name, name);
            assert!((model.joints[j].helper.unwrap().share - share).abs() < 1e-9);
        }
    }

    #[test]
    fn upgraded_atlas_rejects_invalid_look_part() {
        let data = include_bytes!("../assets/anatomy.bin");
        let mut raw = zstd::stream::decode_all(&data[8..]).unwrap();
        let start = 12 + u32::from_le_bytes(raw[..4].try_into().unwrap()) as usize;
        raw[start + 32] = 5;
        let mut bad = b"ANATOMY2".to_vec();
        bad.extend(zstd::stream::encode_all(&raw[..], 1).unwrap());
        assert!(Model::from_bytes(&bad).is_err());
    }
}
