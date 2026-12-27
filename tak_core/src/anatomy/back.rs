//! Height along the long back muscle, and its strength between three electrodes.
//!
//! A level counts vertebrae from below along `erector_spinae_l` and `_r`: L5 = 1 ... L1 = 5, T12 = 6 ... T1 = 17,
//! C7 = 18 ... C1 = 24. A disc lies half way. See `assets/ANATOMY.md`.
use super::{Structure, Vertex};
use serde::Deserialize;

/// Heights of the electrodes on the muscle, low back (L4), upper back (T10), neck (C4). An electrode sits beside the
/// spinous process, which hangs lower than its vertebra.
pub const ELECTRODES: [f32; 3] = [1.309, 7.200, 20.052];
/// Discs T12/L1 and C7/T1, the ends of the three regions.
pub const BORDERS: [f32; 2] = [5.5, 17.5];

/// What an electrode says about one moment.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Strength {
    #[default]
    NoElectrode,
    /// Electrode without a value at this moment.
    Missing,
    Value(f32),
}

impl Strength {
    /// Limited to 0 to 1. A value that is not a number is missing.
    fn limited(self) -> Self {
        match self {
            Self::Value(v) if v.is_finite() => Self::Value(v.clamp(0., 1.)),
            Self::Value(_) => Self::Missing,
            other => other,
        }
    }
}

/// Strength at a height from the low back, upper back and neck electrodes.
///
/// Between two electrodes with values a straight line, past the outer ones their own value. A place without a value
/// gives its own state to its region, and its neighbour holds its value up to the border. A level exactly on a border
/// belongs to the region above.
pub fn strength_at(level: f32, places: [Strength; 3]) -> Strength {
    let region = BORDERS.iter().filter(|&&border| level >= border).count();
    let Strength::Value(own) = places[region].limited() else {
        return places[region].limited();
    };
    let next = if level < ELECTRODES[region] { region.checked_sub(1) } else { Some(region + 1) };
    let Some((next, Strength::Value(other))) = next.and_then(|i| Some((i, places.get(i)?.limited()))) else {
        return Strength::Value(own);
    };
    let share = (level - ELECTRODES[region]) / (ELECTRODES[next] - ELECTRODES[region]);
    Strength::Value(own + (other - own) * share)
}

#[derive(Deserialize)]
struct Plane {
    at: [f64; 3],
    up: [f64; 3],
}

#[derive(Deserialize)]
struct Table {
    /// Right side, one per disc from L5/S1 up.
    planes: Vec<Plane>,
}

impl Table {
    fn bundled() -> Result<Self, String> {
        let table: Self = serde_json::from_str(include_str!("../../assets/anatomy_level.json")).map_err(|e| e.to_string())?;
        if table.planes.len() < 2 { return Err("Invalid anatomy level planes".into()); }
        Ok(table)
    }

    fn level(&self, position: [f32; 3], left: bool) -> f32 {
        let mut p = position.map(f64::from);
        if left { p[0] = -p[0]; }
        let above = |plane: &Plane| (0..3).map(|k| (p[k] - plane.at[k]) * plane.up[k]).sum::<f64>();
        let last = self.planes.len() - 2;
        let k = self.planes.iter().filter(|plane| above(plane) > 0.).count().saturating_sub(1).min(last);
        let (a, b) = (above(&self.planes[k]), above(&self.planes[k + 1]));
        (k as f64 + 0.5 + a / (a - b).max(1e-9)) as f32
    }
}

/// Fill `Vertex::level` at the rest positions of the atlas, before a person's size moves them.
pub(super) fn set_levels(vertices: &mut [Vertex], structures: &[Structure]) -> Result<(), String> {
    let cells = ["erector_spinae_r", "erector_spinae_l"].map(|id| structures.iter().find(|s| s.id == id).map(|s| s.cell));
    if cells == [None; 2] { return Ok(()); }
    let table = Table::bundled()?;
    for v in vertices {
        if let Some(side) = cells.iter().position(|&cell| cell == Some(v.structure)) {
            v.level = table.level(v.position, side == 1);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{super::Model, Strength::{Missing, NoElectrode, Value}, *};

    const PLACES: [Strength; 3] = [Value(0.2), Value(0.8), Value(0.4)];

    fn value(level: f32, places: [Strength; 3]) -> f32 {
        match strength_at(level, places) { Value(v) => v, other => panic!("{other:?} at {level}") }
    }

    #[test]
    fn strength_runs_straight_between_electrodes_and_holds_past_them() {
        for (level, want) in ELECTRODES.into_iter().zip([0.2, 0.8, 0.4]) {
            assert!((value(level, PLACES) - want).abs() < 1e-6);
        }
        assert!((value((ELECTRODES[0] + ELECTRODES[1]) / 2., PLACES) - 0.5).abs() < 1e-6);
        assert!((value((ELECTRODES[1] + ELECTRODES[2]) / 2., PLACES) - 0.6).abs() < 1e-6);
        assert_eq!([-2.4, 0., 1.3].map(|level| value(level, PLACES)), [0.2; 3]);
        assert_eq!([20.06, 24., 26.1].map(|level| value(level, PLACES)), [0.4; 3]);
        // No step anywhere, the borders included.
        for i in -300..2700 {
            let level = i as f32 / 100.;
            assert!((value(level + 0.01, PLACES) - value(level, PLACES)).abs() < 0.0011, "step at {level}");
        }
        for border in BORDERS {
            assert!((value(border, PLACES) - value(border.next_down(), PLACES)).abs() < 1e-5);
        }
    }

    #[test]
    fn strength_equals_the_page_the_user_chose_from() {
        // The page counts from above and clamps two mixes, written apart from the code under test.
        let page = |level: f32, [low, back, neck]: [f32; 3]| {
            let at = ELECTRODES.map(|e| 25. - e);
            let (s, mix) = (25. - level, |a: f32, b: f32, t: f32| a * (1. - t) + b * t);
            if s < at[1] { mix(neck, back, ((s - at[2]) / (at[1] - at[2])).clamp(0., 1.)) }
            else { mix(back, low, ((s - at[1]) / (at[0] - at[1])).clamp(0., 1.)) }
        };
        for places in [[0., 1., 0.], [1., 0., 1.], [0.31, 0.07, 0.93], [0.5; 3], [0.9, 0.6, 0.3]] {
            for i in -24..265 {
                let level = i as f32 / 10.;
                assert!((value(level, places.map(Value)) - page(level, places)).abs() < 2e-6, "{places:?} at {level}");
            }
        }
    }

    #[test]
    fn strength_keeps_three_states_and_neighbours_hold_to_the_border() {
        let [low, back, neck] = PLACES;
        let inside = [-2., 1.309, 5.499, 5.5, 7.2, 12., 17.499, 17.5, 20.052, 26.];
        let region = [0, 0, 0, 1, 1, 1, 1, 2, 2, 2];
        for gone in [NoElectrode, Missing] {
            for (level, r) in inside.into_iter().zip(region) {
                // Each place alone.
                for i in 0..3 {
                    let mut places = PLACES;
                    places[i] = gone;
                    if r == i { assert_eq!(strength_at(level, places), gone, "{level}"); }
                    else { assert!(matches!(strength_at(level, places), Value(_)), "{level}"); }
                    // Two of them, in both states: each region tells its own.
                    let mut places = [gone; 3];
                    places[i] = PLACES[i];
                    assert_eq!(strength_at(level, places), if r == i { PLACES[i] } else { gone }, "{level}");
                }
                assert_eq!(strength_at(level, [gone; 3]), gone);
            }
            assert_eq!(strength_at(5.4, [low, gone, neck]), low, "holds up to the border");
            assert_eq!(strength_at(17.6, [low, gone, neck]), neck);
            assert_eq!(strength_at(5.6, [gone, back, neck]), back);
            assert_eq!(strength_at(17.4, [low, back, gone]), back);
            assert!((value(12., [gone, back, neck]) - value(12., PLACES)).abs() < 1e-6, "the other line stays");
        }
        assert_eq!([2., 6., 18.].map(|level| strength_at(level, [NoElectrode, Missing, neck])), [NoElectrode, Missing, neck]);
        assert_eq!([2., 6., 18.].map(|level| strength_at(level, [Missing, back, NoElectrode])), [Missing, back, NoElectrode]);
        assert_eq!([2., 6., 18.].map(|level| strength_at(level, Default::default())), [NoElectrode; 3]);
    }

    #[test]
    fn strength_limits_values_before_mixing() {
        let half = (ELECTRODES[0] + ELECTRODES[1]) / 2.;
        assert!((value(half, [Value(3.), Value(0.), NoElectrode]) - 0.5).abs() < 1e-6);
        assert!((value(half, [Value(-1.), Value(1.), NoElectrode]) - 0.5).abs() < 1e-6);
        assert_eq!(value(1., [Value(1.7), Missing, Missing]), 1.);
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            assert_eq!(strength_at(2., [Value(bad), Value(0.4), Missing]), Missing);
            assert_eq!(strength_at(6., [Value(bad), Value(0.4), Missing]), Value(0.4));
        }
    }

    #[test]
    fn atlas_levels_meet_the_electrodes_and_mirror() {
        let model = Model::bundled().unwrap();
        let table = Table::bundled().unwrap();
        // Points beside the spinous processes of L4, T10 and C4: three vertices and their shares.
        for (left, points) in [
            (false, [([30042, 29968, 30063], [0.10205, 0.417333, 0.480617]), ([30631, 30686, 30690], [0.200859, 0.209597, 0.589544]),
                ([31683, 31686, 31698], [0.374348, 0.227997, 0.397655])]),
            (true, [([32092, 31997, 32071], [0.470989, 0.419675, 0.109336]), ([32719, 32715, 32660], [0.587343, 0.206138, 0.206519]),
                ([33727, 33715, 33712], [0.397655, 0.227997, 0.374348])]),
        ] {
            for ((corners, shares), want) in points.into_iter().zip(ELECTRODES) {
                let v = corners.map(|i: usize| &model.vertices[i]);
                let sum = |f: &dyn Fn(&Vertex) -> f32| v.iter().zip(shares).map(|(v, w)| f(v) * w).sum::<f32>();
                let point = std::array::from_fn(|k| sum(&|v| v.position[k]));
                assert!((table.level(point, left) - want).abs() < 0.002, "{want}");
                assert!((sum(&|v| v.level) - want).abs() < 0.002, "{want}");
            }
        }
        let cell = |id| model.structures.iter().find(|s| s.id == id).unwrap().cell;
        let (right, left) = (cell("erector_spinae_r"), cell("erector_spinae_l"));
        let side = |c| model.vertices.iter().filter(move |v| v.structure == c).collect::<Vec<_>>();
        let (rights, lefts) = (side(right), side(left));
        assert_eq!((rights.len(), lefts.len()), (2_029, 2_029));
        let mut twins = 0;
        for v in &rights {
            let [x, y, z] = v.position;
            assert_eq!(table.level([-x, y, z], true), v.level);
            let near = |w: &&&Vertex| w.position.iter().zip([-x, y, z]).all(|(a, b)| (a - b).abs() < 1e-4);
            if let Some(w) = lefts.iter().find(near) {
                twins += 1;
                assert!((w.level - v.level).abs() < 0.015);
            }
        }
        assert!(twins > 1_700, "{twins}");
        assert!(rights.iter().chain(&lefts).all(|v| (-2.5..26.5).contains(&v.level)));
        for v in &model.vertices {
            assert!([right, left].contains(&v.structure) || v.level == 0.);
        }
    }

    #[test]
    fn atlas_levels_rise_without_jumps_in_every_triangle_list() {
        let model = Model::bundled().unwrap();
        let table = Table::bundled().unwrap();
        for v in model.vertices.iter().filter(|v| v.level != 0.) {
            // Planes that crossed inside the muscle would show as a height above a plane but below an earlier one.
            let p = [-v.position[0].abs(), v.position[1], v.position[2]].map(f64::from);
            let above: Vec<_> = table.planes.iter()
                .map(|plane| (0..3).map(|k| (p[k] - plane.at[k]) * plane.up[k]).sum::<f64>() > 0.).collect();
            assert!(above.windows(2).all(|w| w[0] || !w[1]));
        }
        for list in std::iter::once(&model.indices).chain(model.lighter.iter().map(|l| &l.indices)) {
            for t in list.chunks_exact(3) {
                let v = [t[0], t[1], t[2]].map(|i| &model.vertices[i as usize]);
                if v.iter().all(|v| v.level == 0.) { continue; }
                for (a, b) in [(v[0], v[1]), (v[1], v[2]), (v[2], v[0])] {
                    let length = a.position.iter().zip(b.position).map(|(a, b)| (a - b).powi(2)).sum::<f32>().sqrt();
                    // The closest discs, in the neck, lie 13 mm apart.
                    assert!((a.level - b.level).abs() <= 80. * length + 1e-4, "{} to {} over {length} m", a.level, b.level);
                }
            }
        }
    }

    #[test]
    fn level_planes_belong_to_the_bundled_atlas() {
        let table: serde_json::Value = serde_json::from_str(include_str!("../../assets/anatomy_level.json")).unwrap();
        let names: Vec<_> = table["planes"].as_array().unwrap().iter().map(|p| p["above"].as_str().unwrap()).collect();
        assert_eq!((names.len(), names[0], names[5], names[17], names[22]), (23, "L5", "T12", "C7", "C2"));
        use sha2::{Digest, Sha256};
        let atlas = Sha256::digest(include_bytes!("../../assets/anatomy.bin"));
        let hex: String = atlas.iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(table["atlas_sha256"], hex.as_str(), "run checks/anatomy_level.py");
    }
}
