use super::fit::*;

#[test]
fn bridge_ranks_complete_originals_at_the_gap_limit() {
    let edge = Some([-0.0, 0.0, 0.0]);
    for count in 0..=4 {
        let mut tracks = vec![vec![None, edge, None, None, edge, None]];
        for i in 1..=count {
            let point = Some([i as f64, 0.0, 0.0]);
            tracks.push(vec![edge, edge, point, point, edge, edge]);
        }
        tracks.push(vec![edge; 4]); // Missing right bracket.
        for limit in 1..=3 {
            let filled = bridge(&tracks, limit);
            let mut expected = tracks[0].clone();
            if count >= 3 && limit >= 2 {
                // All edge distances tie. Only tracks 1, 2 and 3 contribute.
                expected[2..4].fill(Some([2.0, 0.0, 0.0]));
            }
            for (actual, wanted) in filled[0].iter().zip(expected) {
                assert_eq!(actual.map(|p| p.map(f64::to_bits)), wanted.map(|p| p.map(f64::to_bits)));
            }
        }
    }
}

#[test]
fn gap_bridge_requires_three_continuous_donors_and_two_edges() {
    let mut tracks = vec![vec![Some([0., 0., 0.]); 6]; 4];
    for (i, track) in tracks.iter_mut().enumerate() {
        for (f, value) in track.iter_mut().enumerate() {
            *value = Some([f as f64, i as f64, 0.]);
        }
    }
    tracks[0][2] = None;
    tracks[0][3] = None;
    let bridged = bridge(&tracks, 4);
    for i in 2..=3 {
        let p = bridged[0][i].unwrap();
        assert!((p[0] - i as f64).abs() < 1e-12 && p[1].abs() < 1e-12 && p[2].abs() < 1e-12);
    }
    tracks[1][2] = None;
    assert_eq!(bridge(&tracks, 4)[0][2], None);
    tracks[0][0] = None;
    assert_eq!(bridge(&tracks, 4)[0][0], None);
    assert_eq!(bridge(&tracks, 1)[0][3], None);
}

#[test]
fn stretch_starts_and_saturates_at_author_limits() {
    assert_eq!(stretch_intensity(1.0), 0.);
    assert_eq!(stretch_intensity(1.045), 0.);
    assert!((stretch_intensity(1.1225) - 0.5).abs() < 1e-6);
    assert_eq!(stretch_intensity(1.2), 1.);
}

#[test]
fn lower_body_uses_named_markers_and_hides_unsupported_leg() {
    use super::{HelperJoint, Joint, Model};
    let mut model = Model::bundled().unwrap();
    let find = |name: &str| model.joints.iter().position(|j| j.name == name).unwrap();
    let (root, pelvis, thigh, other, head) = (
        find("root"),
        find("pelvis"),
        find("thigh_r"),
        find("thigh_l"),
        find("head"),
    );
    let index = model.joints.len();
    assert_eq!(index, 80);
    for (name, source, share) in [
        ("kneecap_r", "shin_r", 0.70),
        ("kneecap_l", "shin_l", 0.70),
        ("tract_r", "thigh_r", 0.35),
        ("tract_l", "thigh_l", 0.35),
    ] {
        let helper = model.joints[find(name)].helper.unwrap();
        assert_eq!(helper.source as usize, find(source));
        assert_eq!(helper.share, share);
    }
    let kneecap = find("kneecap_r");
    let band = find("tract_r");
    let shin = find("shin_r");
    let inner = model.vertices.iter().position(|v| v.inner_thigh[0].abs() > 0.1).unwrap();
    let mut unshifted = model.vertices[inner];
    unshifted.inner_thigh = [0.; 2];
    let unshifted_index = model.vertices.len();
    model.vertices.push(unshifted);
    model.joints.push(Joint {
        name: "thigh_r_share35".into(),
        parent: Some(pelvis as u16),
        position: model.joints[thigh].position,
        helper: Some(HelperJoint {
            source: thigh as u16,
            share: 0.35,
        }),
    });
    let mut f = Sample::default();
    f.axes.insert("pelvis".into(), super::math::M::ID.0);
    for (long, letter, sign) in [("right", "R", -1.), ("left", "L", 1.)] {
        for (n, p) in [
            ("hip", [0.09, 0.90, 0.]),
            ("knee", [0.09, 0.50, 0.]),
            ("ankle", [0.09, 0.10, 0.]),
        ] {
            f.centres
                .insert(format!("{n}.{long}"), [p[0] * sign, p[1], p[2]]);
        }
        for (n, p) in [
            ("ASI", [0.14, 0.98, 0.09]),
            ("PSI", [0.11, 0.98, -0.08]),
            ("THI", [0.16, 0.72, 0.]),
            ("KNE", [0.15, 0.50, 0.]),
            ("TIB", [0.15, 0.30, 0.]),
            ("ANK", [0.13, 0.10, 0.]),
            ("HEE", [0.09, 0.03, -0.04]),
            ("TOE", [0.09, 0.03, 0.17]),
        ] {
            f.markers
                .insert(format!("{letter}{n}"), [p[0] * sign, p[1], p[2]]);
        }
        for n in ["thigh", "shank", "foot"] {
            f.axes.insert(format!("{long}_{n}"), super::math::M::ID.0);
        }
    }
    let subject = Subject::new(
        model,
        f.clone(),
        Skeleton::default(),
        None,
        Some(0.11),
        None,
        true,
    )
    .unwrap();
    let pose = subject.pose(&f);
    let mut changed_roll = f.clone();
    for long in ["right", "left"] {
        for segment in ["thigh", "shank"] {
            changed_roll.axes.insert(format!("{long}_{segment}"), super::math::M::rot(super::math::V([0., 0.7, 0.])).0);
        }
    }
    changed_roll.centres.values_mut().for_each(|point| point[1] += 0.5);
    assert_eq!(subject.pose(&changed_roll).pose.matrices, pose.pose.matrices);
    assert!(pose.pose.visible[kneecap] && pose.pose.visible[band]);
    let want = super::math::M(pose.turns[shin]).share(0.70);
    assert!((want.tr() * super::math::M(pose.turns[kneecap])).log().norm() < 1e-10);
    let want = super::math::M(pose.turns[thigh]).share(0.35);
    assert!((want.tr() * super::math::M(pose.turns[band])).log().norm() < 1e-10);
    let moved = super::math::V::from(subject.model.vertices[inner].position)
        - super::math::V::from(subject.model.vertices[unshifted_index].position);
    assert!(moved.norm() < 1e-8);
    assert!(
        pose.pose.visible[root]
            && pose.pose.visible[pelvis]
            && pose.pose.visible[thigh]
            && pose.pose.visible[other]
            && pose.pose.visible[index]
    );
    assert!(!pose.pose.visible[head]);
    let want = super::math::M(pose.turns[thigh]).share(0.35);
    assert!((want.tr() * super::math::M(pose.turns[index])).log().norm() < 1e-10);
    for missing in ["RKNE", "RANK", "RHEE", "RTOE"] {
        let mut gap = f.clone();
        gap.markers.remove(missing);
        let hidden = subject.pose(&gap);
        assert!(
            !hidden.pose.visible[thigh] && !hidden.pose.visible[index] && hidden.pose.visible[other],
            "{missing}"
        );
        assert!(!hidden.pose.visible[kneecap] && !hidden.pose.visible[band]);
        let resumed = subject.pose_seeded(&f, Some(&hidden));
        assert_eq!(resumed.pose.matrices, pose.pose.matrices);
    }
}

#[test]
fn unsupported_wrist_gap_hides_the_arm_until_the_point_returns() {
    use super::Model;
    let mut standing = Sample::default();
    for (name, point) in [
        ("C7", [0., 1.39, 0.]),
        ("T10", [0., 1.15, -0.03]),
        ("CLAV", [0., 1.34, 0.16]),
        ("STRN", [0., 1.17, 0.25]),
    ] {
        standing.markers.insert(name.into(), point);
    }
    for (side, sign) in [("R", -1.), ("L", 1.)] {
        for (name, [x, y, z]) in [
            ("ASI", [0.14, 0.91, 0.16]),
            ("PSI", [0.05, 0.92, -0.05]),
            ("KNE", [0.13, 0.44, 0.08]),
            ("ANK", [0.12, 0.06, 0.07]),
            ("HEE", [0.08, 0.02, 0.02]),
            ("TOE", [0.12, 0.03, 0.20]),
            ("FHD", [0.06, 1.65, 0.15]),
            ("BHD", [0.06, 1.64, 0.01]),
            ("SHO", [0.16, 1.38, 0.08]),
            ("ELB", [0.26, 1.08, 0.05]),
            ("WRA", [0.28, 0.84, 0.14]),
            ("WRB", [0.23, 0.83, 0.10]),
            ("FIN", [0.27, 0.75, 0.10]),
        ] {
            standing.markers.insert(format!("{side}{name}"), [sign * x, y, z]);
        }
    }
    let subject = Subject::new(
        Model::bundled().unwrap(),
        standing.clone(),
        Skeleton::default(),
        None,
        None,
        None,
        false,
    ).unwrap();
    let index = |name: &str| subject.model.joints.iter().position(|j| j.name == name).unwrap();
    let (hand, other, shin) = (index("hand_r"), index("hand_l"), index("shin_r"));
    let complete = subject.pose(&standing);
    assert!(complete.pose.visible[hand] && complete.pose.visible[other] && complete.pose.visible[shin]);
    for missing in ["RWRA", "RWRB"] {
        let mut sample = standing.clone();
        sample.markers.remove(missing);
        let hidden = subject.pose_seeded(&sample, Some(&complete));
        assert!(!hidden.pose.visible[hand] && hidden.pose.visible[other] && hidden.pose.visible[shin]);
        assert!(subject.pose_seeded(&standing, Some(&hidden)).pose.visible[hand]);
    }
}

#[derive(serde::Deserialize)]
struct GateCase {
    sample: Sample,
    places: Vec<[f64; 3]>,
    turns: Vec<[[f64; 3]; 3]>,
    stretch: std::collections::BTreeMap<String, f32>,
}
#[derive(serde::Deserialize)]
struct GatePerson {
    standing: Sample,
    skeleton: Skeleton,
    mass: Option<f64>,
    knee_width: Option<f64>,
    cases: Vec<GateCase>,
    mesh: Vec<(usize, [f64; 3])>,
}

#[test]
#[ignore = "private reference input staged by the anatomy qualification run"]
fn reference_gate() {
    use super::math::{M, V};
    use std::time::Instant;
    let raw = std::fs::read_to_string("../checks/anatomy_gate_data.json").unwrap();
    let people: Vec<GatePerson> = serde_json::from_str(&raw).unwrap();
    for (i, person) in people.into_iter().enumerate() {
        let start = Instant::now();
        let subject = Subject::new(
            super::Model::bundled().unwrap(),
            person.standing,
            person.skeleton,
            person.mass,
            person.knee_width,
            None,
            false,
        )
        .unwrap();
        let setup = start.elapsed().as_secs_f64() * 1000.;
        let mesh_error = person
            .mesh
            .iter()
            .map(|(i, p)| (V::from(subject.model.vertices[*i].position) - V(*p)).norm() * 1000.)
            .fold(0., f64::max);
        let mut stretch_error = 0_f32;
        let mut stretch_count = 0;
        let mut times = Vec::new();
        let (mut max_mm, mut max_deg) = (0_f64, 0_f64);
        let mut prev: Option<Vec<[[f64; 3]; 3]>> = None;
        let mut prev_step: Option<Vec<V>> = None;
        let mut jerk = Vec::new();
        let mut largest_jerk = 0_f64;
        let mut worst_joint = 0;
        for (index, c) in person.cases.iter().enumerate() {
            let at = Instant::now();
            let got = if index == 0 {
                subject.standing_pose().clone()
            } else if person.cases.len() > 30 && index > 1 {
                subject.pose_after(&c.sample, Some(&person.cases[index - 1].sample))
            } else {
                subject.pose(&c.sample)
            };
            if index > 0 {
                times.push(at.elapsed().as_secs_f64() * 1000.);
            }
            assert!(got.pose.visible.iter().all(|v| *v));
            for (j, s) in subject.model.structures.iter().enumerate() {
                if subject.model.lower_cells[s.cell as usize] && s.layer == super::Layer::Muscles {
                    if let Some(expected) = c.stretch.get(&s.id) {
                        stretch_error = stretch_error.max((got.stretch[j] - expected).abs());
                        stretch_count += 1;
                    }
                }
            }
            let mut mm = 0_f64;
            let mut deg = 0_f64;
            let mut worst = (0, 0);
            for (j, (a, b)) in got.places.iter().zip(&c.places).enumerate() {
                if matches!(subject.model.joints[j].name.as_str(), "neck_01" | "neck_02" | "head") {
                    continue;
                }
                let d = (V(*a) - V(*b)).norm() * 1000.;
                if d > mm {
                    mm = d;
                    worst.0 = j;
                }
            }
            for (j, (a, b)) in got.turns.iter().zip(&c.turns).enumerate() {
                if matches!(subject.model.joints[j].name.as_str(), "neck_01" | "neck_02" | "head") {
                    continue;
                }
                let d = (M(*a).tr() * M(*b)).log().norm().to_degrees();
                if d > deg {
                    deg = d;
                    worst.1 = j;
                }
            }
            if index > 1 {
                if let Some(old) = prev.as_ref() {
                    let step: Vec<_> = old
                        .iter()
                        .zip(&got.turns)
                        .map(|(a, b)| (M(*a).tr() * M(*b)).log())
                        .collect();
                    if let Some(prior) = prev_step.as_ref() {
                        for (j, (a, b)) in prior.iter().zip(&step).enumerate() {
                            let v = (*a - *b).norm().to_degrees();
                            if j < 20 {
                                jerk.push(v);
                            }
                            if v > largest_jerk {
                                largest_jerk = v;
                                worst_joint = j;
                            }
                        }
                    }
                    prev_step = Some(step);
                }
            }
            prev = Some(got.turns);
            max_mm = max_mm.max(mm);
            max_deg = max_deg.max(deg);
            if person.cases.len() < 30 {
                println!("case {i} mm {mm:.4} deg {deg:.4} worst {worst:?}");
            }
        }
        times.sort_by(f64::total_cmp);
        jerk.sort_by(f64::total_cmp);
        println!("person {i} moving_count {} max_mm {max_mm:.4} max_deg {max_deg:.4} setup_ms {setup:.2} median_ms {:.3} max_ms {:.3} largest_jerk_deg {largest_jerk:.3} joint {worst_joint} median_jerk {:.4}",times.len(),times[times.len()/2],times[times.len()-1],jerk.get(jerk.len()/2).copied().unwrap_or(0.));
        assert!(
            max_mm <= 0.5 && max_deg <= 0.2,
            "reference gate {i}: {max_mm} mm, {max_deg} deg"
        );
        println!("person {i} mesh {} vertices max_mm {mesh_error:.4}, stretch {stretch_count} readings max_intensity_diff {stretch_error:.6}",person.mesh.len());
        assert!(mesh_error <= 0.5 && stretch_error <= 0.01);
        if person.cases.len() > 30 {
            let mut jump = 0_f64;
            for index in [person.cases.len() - 1, 2, person.cases.len() / 2, 3] {
                let f = &person.cases[index].sample;
                let prev = &person.cases[index - 1].sample;
                let a = subject.pose_after(f, Some(prev));
                let at = Instant::now();
                let b = subject.pose_after(f, Some(prev));
                jump = jump.max(at.elapsed().as_secs_f64() * 1000.);
                assert_eq!(a.places, b.places);
                assert_eq!(a.turns, b.turns);
            }
            println!("person {i} jump max_ms {jump:.3} identical repeat");
        }
    }
}
