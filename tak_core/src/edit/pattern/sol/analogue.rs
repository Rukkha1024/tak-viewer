use std::collections::BTreeMap;

use super::super::e1::{choose, handover, Relations};
use super::super::math::{add, ridge, scale, sub};
use super::super::partition;
use super::super::rows::Rows;
use super::super::{Gap, MISSING, Packet, Point, finite};
use super::float32;

pub(super) fn predict(packet: &Packet, relations: &Relations<'_>, gap: Gap, recorded: &Rows) -> Vec<Point> {
    let mut result = vec![MISSING; gap.len()];
    if recorded.len() < 20 {
        return result;
    }
    let scores = relations.ranks(packet, gap.track, recorded);
    // np.unique traverses packed visibility masks in lexicographic order.
    let mut masks: BTreeMap<Vec<bool>, Vec<usize>> = BTreeMap::new();
    for row in gap.first..gap.stop {
        let mask = (0..packet.tracks())
            .map(|track| track != gap.track && finite(packet.at(row, track)))
            .collect::<Vec<_>>();
        masks.entry(mask).or_default().push(row);
    }
    let mut groups: Vec<(Vec<usize>, Vec<usize>)> = Vec::new();
    for (mask, rows) in masks {
        let peers: Vec<_> = mask
            .iter()
            .enumerate()
            .filter_map(|(i, &visible)| visible.then_some(i))
            .collect();
        if peers.len() < 2 {
            continue;
        }
        let mut ids = choose(packet, relations, recorded, &peers, &scores, false);
        ids.truncate(8);
        if ids.len() < 2 {
            continue;
        }
        if let Some((_, group)) = groups.iter_mut().find(|(key, _)| *key == ids) {
            group.extend(rows);
        } else {
            groups.push((ids, rows));
        }
    }

    let mut signature = vec![usize::MAX; gap.len()];
    let mut counts = vec![0; gap.len()];
    for (label, (ids, query)) in groups.into_iter().enumerate() {
        let joint = ids.iter().fold(recorded.clone(), |joint, &id| joint.overlap(&relations.visible[id]));
        if joint.len() < 20 {
            continue;
        }
        let calibration = joint.spaced(640);
        let train = calibration
            .iter()
            .map(|&row| shape(packet, row, &ids))
            .collect::<Vec<_>>();
        let offsets: Vec<_> = calibration
            .iter()
            .zip(&train)
            .map(|(&row, (origin, _))| sub(packet.at(row, gap.track), *origin))
            .collect();
        let train: Vec<_> = train.into_iter().map(|(_, features)| features).collect();
        let offset_mean = mean(&offsets);
        let mut feature_mean = vec![0.0; ids.len() * 3];
        for features in &train {
            for (m, value) in feature_mean.iter_mut().zip(features) {
                *m += value;
            }
        }
        for m in &mut feature_mean {
            *m /= train.len() as f64;
        }
        let centered: Vec<Vec<_>> = train
            .iter()
            .map(|row| row.iter().zip(&feature_mean).map(|(x, m)| x - m).collect())
            .collect();
        let target: Vec<_> = offsets
            .into_iter()
            .map(|offset| sub(offset, offset_mean))
            .collect();
        let Some(coefficients) = ridge(&centered, &target, 0.02) else {
            continue;
        };
        let residuals: Vec<_> = train
            .iter()
            .zip(target)
            .map(|(features, target)| sub(target, linear(features, &feature_mean, &coefficients)))
            .collect();
        let estimate = |(origin, features): (Point, Vec<f64>)| {
            let correction = nearest_residual(&features, &train, &residuals);
            let predicted = add(
                add(origin, offset_mean),
                linear(&features, &feature_mean, &coefficients),
            );
            add(predicted, correction)
        };
        let anchors: Vec<_> = joint.before(gap.first, 1).into_iter()
        .chain(joint.after(gap.stop, 1))
        .map(|row| {
            let delta = sub(
                packet.at(row, gap.track),
                estimate(shape(packet, row, &ids)),
            );
            (row, delta)
        })
        .collect();
        for row in query {
            let offset = row - gap.first;
            let mut adjustment = [0.0; 3];
            for (i, &(anchor, error)) in anchors.iter().enumerate() {
                let distance = row.abs_diff(anchor) as f64;
                let mut weight = (-distance / (0.12 * packet.fps)).exp();
                if anchors.len() == 2 {
                    let other = row.abs_diff(anchors[1 - i].0) as f64;
                    weight *= other / (distance + other);
                }
                adjustment = add(adjustment, scale(error, weight));
            }
            result[offset] = add(estimate(shape(packet, row, &ids)), adjustment);
            signature[offset] = label;
            counts[offset] = ids.len();
        }
    }
    handover(&result, &signature, &counts, packet.fps)
        .into_iter()
        .map(float32)
        .collect()
}

fn mean(points: &[Point]) -> Point {
    let mut result = points.iter().copied().fold([0.0; 3], add);
    for value in &mut result {
        *value /= points.len() as f64;
    }
    result
}

fn shape(packet: &Packet, row: usize, ids: &[usize]) -> (Point, Vec<f64>) {
    let points: Vec<_> = ids.iter().map(|&id| packet.at(row, id)).collect();
    let origin = mean(&points);
    let features = points
        .into_iter()
        .flat_map(|point| sub(point, origin))
        .collect();
    (origin, features)
}

fn linear(features: &[f64], centre: &[f64], coefficients: &[Point]) -> Point {
    features
        .iter()
        .zip(centre)
        .zip(coefficients)
        .fold([0.0; 3], |model, ((x, m), &beta)| {
            add(model, scale(beta, x - m))
        })
}

fn nearest_residual(query: &[f64], train: &[Vec<f64>], residuals: &[Point]) -> Point {
    let distances: Vec<_> = train
        .iter()
        .map(|row| {
            query
                .iter()
                .zip(row)
                .map(|(a, b)| {
                    let delta = a - b;
                    delta * delta
                })
                .sum::<f64>()
        })
        .collect();
    let mut indices: Vec<_> = (0..train.len()).collect();
    const NEIGHBOURS: usize = 12;
    partition::nth(&distances, &mut indices, NEIGHBOURS - 1);
    let neighbours = &indices[..NEIGHBOURS];
    let bandwidth = distances[neighbours[NEIGHBOURS - 1]].max(0.001_f64.powi(2));
    let mut weights = [0.0; NEIGHBOURS];
    for (weight, &i) in weights.iter_mut().zip(neighbours) {
        *weight = (-2.0 * distances[i] / bandwidth).exp();
    }
    let mass = weights.iter().sum::<f64>();
    weights
        .iter()
        .zip(neighbours)
        .fold([0.0; 3], |delta, (weight, &i)| {
            add(delta, scale(residuals[i], weight / mass))
        })
}
