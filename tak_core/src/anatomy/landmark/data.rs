//! Authored bony attachment points and static fitting weights from d10.
use super::super::math::{M, V};
use super::{HEAD, NODE_NAMES, Side, TRUNK};
use serde::Deserialize;
use std::{collections::BTreeMap, sync::LazyLock};

pub(super) const PELVIS: [&str; 4] = ["LASI", "RASI", "LPSI", "RPSI"];
pub(super) const FOOT: [&str; 3] = ["ANK", "HEE", "TOE"];
pub(super) const UPPER: [&str; 5] = ["SHO", "ELB", "WRA", "WRB", "FIN"];
pub(super) const LOWER: [&str; 4] = ["KNE", "ANK", "HEE", "TOE"];
pub(super) const MID: [&str; 4] = ["C7", "T10", "CLAV", "STRN"];
pub(super) const MALLEOLUS: V = V([-0.0446, 0.0077, 0.0808]);

#[derive(Deserialize)]
struct Definition {
    point: V,
    out: V,
    along: V,
    cover: f64,
    joints: BTreeMap<String, f64>,
}

static POINTS: LazyLock<BTreeMap<String, Definition>> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../../../assets/anatomy_landmarks.json"))
        .expect("bundled author landmarks")
});

// Usual outward distance, outward/along/across spreads and usual along-place, mm.
const LAYERS: [(&str, [f64; 4], f64); 15] = [
    ("ASI", [16., 10., 10., 15.], 0.),
    ("PSI", [55., 20., 10., 10.], 0.),
    ("C7", [20., 12., 10., 8.], -5.),
    ("T10", [32., 15., 25., 8.], 38.),
    ("CLAV", [15., 10., 10., 8.], -11.),
    ("STRN", [22., 15., 25., 8.], 0.),
    ("SHO", [16., 5., 8., 8.], 12.),
    ("ELB", [14., 5., 8., 8.], 0.),
    ("WRA", [14., 5., 6., 6.], 9.),
    ("WRB", [14., 5., 6., 6.], -12.),
    ("FIN", [10., 4., 8., 8.], -9.),
    ("KNE", [27., 5., 8., 8.], 0.),
    ("ANK", [20., 4., 5., 6.], -7.),
    ("HEE", [10., 3., 6., 6.], 9.),
    ("TOE", [10., 4., 10., 8.], 4.),
];

fn width(kind: &str) -> Option<(usize, V, f64)> {
    Some(match kind {
        "KNE" => (0, V([-0.0325, 0.398, 0.0765]), 0.012),
        "ANK" => (1, MALLEOLUS, 0.008),
        "ELB" => (2, V([-0.1774, 1.0497, 0.0679]), 0.009),
        "WRA" => (3, POINTS["WRB"].point, 0.007),
        "WRB" => (3, POINTS["WRA"].point, 0.007),
        _ => return None,
    })
}

pub(in super::super) fn width_landmark(kind: &str) -> Option<(V, V, f64)> {
    let mark = POINTS.get(kind)?;
    Some((mark.point, width(kind)?.1, mark.cover))
}

pub(super) fn wrist_mid(side: Side) -> V {
    side.flip((POINTS["WRA"].point + POINTS["WRB"].point) * 0.5)
}

#[derive(Clone)]
pub(super) struct Mark {
    pub name: String,
    pub kind: &'static str,
    pub point: V,
    pub main: usize,
    pub axes: M,
    pub cover: f64,
    pub layer: [f64; 4],
    pub along: f64,
    pub weights: Vec<(usize, f64)>,
    pub width: Option<(usize, V, f64)>,
}

pub(super) fn landmarks(lower_only: bool) -> Vec<Mark> {
    let mut out = Vec::new();
    for (kind, layer, along_mm) in LAYERS {
        if lower_only && !matches!(kind, "ASI" | "PSI" | "KNE" | "ANK" | "HEE" | "TOE") {
            continue;
        }
        let d = &POINTS[kind];
        let middle = MID.contains(&kind);
        for side in if middle {
            &Side::BOTH[..1]
        } else {
            &Side::BOTH[..]
        } {
            let point = side.flip(d.point);
            let outward = side.flip(d.out);
            let along = side.flip(d.along);
            let mut weights: Vec<_> = d
                .joints
                .iter()
                .map(|(name, &w)| {
                    let joint = NODE_NAMES.iter().position(|n| n == name).unwrap();
                    (
                        if name.ends_with("_r") {
                            joint + side.0 * 8
                        } else {
                            joint
                        },
                        w,
                    )
                })
                .collect();
            weights.sort_by(|(_, a), (_, b)| b.total_cmp(a));
            out.push(Mark {
                name: if middle {
                    kind.into()
                } else {
                    side.label(kind)
                },
                kind,
                point,
                main: if kind == "SHO" { TRUNK } else { weights[0].0 },
                axes: M::cols(outward, along, outward.cross(along)),
                cover: d.cover,
                layer: layer.map(|n| n * 0.001),
                along: along_mm * 0.001,
                weights,
                width: width(kind).map(|(i, inner, out)| (i, point - side.flip(inner), out)),
            });
        }
    }
    out
}

pub(super) fn group_names() -> Vec<Vec<String>> {
    let mut groups: Vec<Vec<String>> = [
        &PELVIS[..],
        &HEAD[..],
        &["C7", "T10", "CLAV", "STRN", "LSHO", "RSHO"],
    ]
    .iter()
    .map(|names| names.iter().map(|n| (*n).into()).collect())
    .collect();
    for side in Side::BOTH {
        groups.extend([side.names(&LOWER), side.names(&UPPER)]);
    }
    groups
}
