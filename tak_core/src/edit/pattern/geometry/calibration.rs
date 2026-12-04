use super::*;

fn pair_statistics(frames: &Frames) -> (Vec<Vec<f64>>, Vec<Vec<f64>>) {
    let n = frames.tracks;
    let mut distance = vec![vec![f64::INFINITY; n]; n];
    let mut scatter = distance.clone();
    let mut values = Vec::with_capacity(frames.rows.len());
    for i in 0..n {
        for j in 0..i {
            values.clear();
            for row in 0..frames.rows.len() {
                let delta = sub(frames.at(row, i), frames.at(row, j));
                if finite(delta) {
                    values.push(norm(delta));
                }
            }
            if values.len() < PAIR_ROWS {
                continue;
            }
            values.sort_unstable_by(f64::total_cmp);
            let median = quantile_sorted(&values, 0.50);
            let spread = (quantile_sorted(&values, 0.85) - quantile_sorted(&values, 0.15)) * 0.5;
            distance[i][j] = median;
            distance[j][i] = median;
            scatter[i][j] = spread;
            scatter[j][i] = spread;
        }
    }
    (distance, scatter)
}

fn groups(distance: &[Vec<f64>], scatter: &[Vec<f64>]) -> Vec<Vec<usize>> {
    let n = distance.len();
    let stable = |i: usize, j: usize| {
        scatter[i][j] < 0.0025 + 0.010 * distance[i][j]
            && distance[i][j] > 0.012
            && distance[i][j] < 0.54
    };
    let mut pairs = Vec::new();
    for i in 0..n {
        for j in i + 1..n {
            if stable(i, j) {
                pairs.push((scatter[i][j] + 0.017 * distance[i][j], i, j));
            }
        }
    }
    pairs.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut owners: Vec<_> = (0..n).collect();
    let mut membership: Vec<_> = (0..n).map(|i| vec![i]).collect();
    for (_, i, j) in pairs {
        let (u, v) = (owners[i], owners[j]);
        if u == v
            || !membership[u]
                .iter()
                .all(|&a| membership[v].iter().all(|&b| stable(a, b)))
        {
            continue;
        }
        let moved = std::mem::take(&mut membership[v]);
        for &k in &moved {
            owners[k] = u;
        }
        membership[u].extend(moved);
    }
    membership
        .into_iter()
        .filter(|m| m.len() >= 3)
        .map(|mut m| {
            m.sort_unstable();
            m
        })
        .collect()
}

fn make_bone(ids: Vec<usize>, calibration: &Frames) -> Option<Bone> {
    let counts: Vec<_> = (0..calibration.rows.len())
        .map(|i| {
            ids.iter()
                .filter(|&&t| finite(calibration.at(i, t)))
                .count()
        })
        .collect();
    let max = *counts.iter().max()?;
    if max < 3 {
        return None;
    }
    let rich: Vec<_> = (0..counts.len()).filter(|&i| counts[i] == max).collect();
    let seed = calibration.row(rich[rich.len() / 2]);
    let mean = scale(
        ids.iter()
            .map(|&id| seed[id])
            .filter(|&p| finite(p))
            .fold([0.0; 3], add),
        1.0 / max as f64,
    );
    let local = ids.iter().map(|&id| sub(seed[id], mean)).collect();
    let weights = vec![1.0; ids.len()];
    let mut bone = Bone {
        ids,
        local,
        weights,
    };
    for _ in 0..3 {
        let fit = fitted(&bone, calibration);
        let direct: Vec<_> = (0..fit.len()).filter(|&i| fit[i].direct).collect();
        if direct.len() < PAIR_ROWS {
            return None;
        }
        for (j, &track) in bone.ids.iter().enumerate() {
            let back: Vec<_> = direct
                .iter()
                .filter_map(|&i| {
                    let w = calibration.at(i, track);
                    finite(w).then(|| fit[i].local(w))
                })
                .collect();
            if back.len() >= PAIR_ROWS {
                let local = center(&back);
                let residual = quantile(back.iter().map(|&p| norm(sub(p, local))).collect(), 0.75);
                bone.local[j] = local;
                bone.weights[j] = 1.0 / (1.0 + (residual / 0.004).powi(2));
            }
            if !finite(bone.local[j]) {
                bone.weights[j] = 0.0;
            }
        }
    }
    let keep: Vec<_> = (0..bone.ids.len())
        .filter(|&i| bone.weights[i] > 0.0)
        .collect();
    Some(Bone {
        ids: keep.iter().map(|&i| bone.ids[i]).collect(),
        local: keep.iter().map(|&i| bone.local[i]).collect(),
        weights: keep.iter().map(|&i| bone.weights[i]).collect(),
    })
}

fn attach_loose(
    calibration: &Frames,
    bones: &mut [Bone],
    poses: &[Vec<Pose>],
    distance: &[Vec<f64>],
    owners: &mut [Option<usize>],
) {
    let mut candidates: Vec<Option<(f64, usize, Point)>> = vec![None; owners.len()];
    let mut order = Vec::new();
    for (i, (bone, pose)) in bones.iter().zip(poses).enumerate() {
        for track in 0..owners.len() {
            if owners[track].is_some() || min_distance(&distance[track], bone) >= 0.36 {
                continue;
            }
            let back: Vec<_> = pose
                .iter()
                .enumerate()
                .filter_map(|(row, p)| {
                    let w = calibration.at(row, track);
                    (p.direct && finite(w)).then(|| p.local(w))
                })
                .collect();
            if back.len() < PAIR_ROWS {
                continue;
            }
            let local = center(&back);
            let error = quantile(back.iter().map(|&p| norm(sub(p, local))).collect(), 0.8);
            if error < 0.011 && candidates[track].is_none_or(|entry| error < entry.0) {
                if candidates[track].is_none() {
                    order.push(track);
                }
                candidates[track] = Some((error, i, local));
            }
        }
    }
    for track in order {
        let (error, i, local) = candidates[track].unwrap();
        bones[i].ids.push(track);
        bones[i].local.push(local);
        bones[i]
            .weights
            .push(0.5_f64.min((0.004 / error.max(0.001)).powi(2)));
        owners[track] = Some(i);
    }
}

pub(super) fn learn(packet: &SetPoints<'_>) -> Model {
    let block = ((packet.fps * 0.32).round_ties_even() as usize).max(5);
    let cycle = block.saturating_mul(6);
    let rows = |phases: &[usize]| {
        let whole = packet.frames / cycle;
        let remaining = packet.frames % cycle;
        let count = whole * phases.len() * block + phases.iter().map(|&phase| {
            remaining.saturating_sub(phase.saturating_mul(block)).min(block)
        }).sum::<usize>();
        let indices = if count <= 480 {
            (0..count).collect()
        } else {
            linspace_indices(count, 480)
        };
        indices.into_iter().map(|index| {
            let phase_index = index / block;
            let repeat = phase_index / phases.len();
            repeat * cycle + phases[phase_index % phases.len()] * block + index % block
        }).collect()
    };
    let calibration = Frames::from_packet(packet, rows(&[0, 1, 3, 5]));
    let checks = Frames::from_packet(packet, rows(&[2]));
    let trials = rows(&[4]);
    let (distance, scatter) = pair_statistics(&calibration);
    let mut bones: Vec<_> = groups(&distance, &scatter)
        .into_iter()
        .filter_map(|ids| make_bone(ids, &calibration))
        .collect();
    let mut owners = vec![None; packet.tracks()];
    for (i, bone) in bones.iter().enumerate() {
        for &t in &bone.ids {
            owners[t] = Some(i);
        }
    }
    let initial = bones
        .iter()
        .map(|b| fitted(b, &calibration))
        .collect::<Vec<_>>();
    attach_loose(&calibration, &mut bones, &initial, &distance, &mut owners);
    let poses = bones
        .iter()
        .map(|b| fitted(b, &calibration))
        .collect::<Vec<_>>();
    let validation = bones.iter().map(|b| fitted(b, &checks)).collect::<Vec<_>>();
    let joints = joints::make(&poses, &validation);
    let mut model = Model {
        calibration,
        bones,
        owners,
        poses,
        distance,
        edges: vec![],
        trials,
        offsets: None,
        query_motion: None,
    };
    model.edges = motion::library(&model, joints);
    model
}
