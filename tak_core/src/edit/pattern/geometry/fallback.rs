use super::*;

#[derive(Clone, Copy)]
struct OffsetStats {
    centre: Point,
    error: f64,
    count: usize,
}

pub(super) struct OffsetTable(Vec<Option<OffsetStats>>);

impl OffsetTable {
    pub(super) fn new(cal: &Frames) -> Self {
        Self((0..cal.tracks).flat_map(|track| (0..cal.tracks).map(move |donor| {
            let (_, delta) = offset_samples(cal, track, donor);
            offset_stats(&delta)
        })).collect())
    }

    fn get(&self, cal: &Frames, track: usize, donor: usize) -> Option<OffsetStats> {
        self.0[track * cal.tracks + donor]
    }
}

fn offset_samples(cal: &Frames, track: usize, donor: usize) -> (Vec<usize>, Vec<Point>) {
    let mut rows = Vec::new();
    let mut delta = Vec::new();
    for (k, &row) in cal.rows.iter().enumerate() {
        let d = sub(cal.at(k, track), cal.at(k, donor));
        if finite(d) {
            rows.push(row);
            delta.push(d);
        }
    }
    (rows, delta)
}

fn offset_stats(delta: &[Point]) -> Option<OffsetStats> {
    if delta.is_empty() { return None; }
    let centre = center(delta);
    let error = quantile(delta.iter().map(|&d| norm(sub(d, centre))).collect(), 0.5);
    Some(OffsetStats { centre, error, count: delta.len() })
}

fn borrow(
    model: &Model,
    query: &FrameWindow<'_>,
    poses: &[&[motion::State]],
    track: usize,
    fps: f64,
    out: &mut [Placement],
) {
    let mut options = Vec::new();
    for (i, bone) in model.bones.iter().enumerate() {
        if model.owners[track] == Some(i)
            || min_distance(&model.distance[track], bone) > 0.65
            || !poses.iter().any(|s| s[i].pose.direct)
        {
            continue;
        }
        let fit = &model.poses[i];
        let common: Vec<_> = (0..fit.len())
            .filter(|&k| fit[k].direct && finite(model.calibration.at(k, track)))
            .collect();
        if common.len() < PAIR_ROWS {
            continue;
        }
        let local: Vec<_> = common
            .iter()
            .map(|&k| fit[k].local(model.calibration.at(k, track)))
            .collect();
        let median = center(&local);
        let error = quantile(local.iter().map(|&o| norm(sub(o, median))).collect(), 0.8)
            + 0.022 * norm(median);
        options.push((error, i, common));
    }
    options.sort_by(|a, b| a.0.total_cmp(&b.0));
    for (_, i, common) in options {
        if !out
            .iter()
            .zip(poses)
            .any(|(o, s)| o.mode == EMPTY && s[i].pose.direct)
        {
            continue;
        }
        let mut ids: Vec<_> = (0..model.calibration.tracks)
            .filter(|&t| {
                model.owners[t] != Some(i)
                    && model.distance[track][t] < 0.55
                    && common
                        .iter()
                        .filter(|&&k| finite(model.calibration.at(k, t)))
                        .count()
                        >= common.len() / 2
            })
            .collect();
        ids.sort_by(|&a, &b| model.distance[track][a].total_cmp(&model.distance[track][b]));
        ids.truncate(6);
        let keys = spaced(common, 160);
        let examples = motion::Examples::new(model, i, &keys, ids);
        let offsets: Vec<_> = keys
            .iter()
            .map(|&k| model.poses[i][k].local(model.calibration.at(k, track)))
            .collect();
        for (r, o) in out.iter_mut().enumerate() {
            let pose = poses[r][i].pose;
            if o.mode != EMPTY || !pose.direct {
                continue;
            }
            let (best, n) = examples.nearest(query.row(r), query.rows[r], pose, fps);
            let offset = best[..n]
                .iter()
                .map(|&(k, w)| scale(offsets[k], w))
                .fold([0.; 3], add);
            *o = Placement {
                value: pose.world(offset),
                mode: BORROWED,
            };
        }
    }
}

fn measured_offsets(model: &Model, query: &FrameWindow<'_>, track: usize, out: &mut [Placement]) {
    let cal = &model.calibration;
    let mut options = Vec::new();
    for j in 0..cal.tracks {
        if j == track || !(0..query.rows.len()).any(|r| finite(query.at(r, j))) {
            continue;
        }
        let (stats, samples) = if let Some(table) = &model.offsets {
            (table.get(cal, track, j), None)
        } else {
            let samples = offset_samples(cal, track, j);
            (offset_stats(&samples.1), Some(samples))
        };
        if let Some(stats) = stats {
            let loss = stats.error + 0.06 * norm(stats.centre);
            options.push((loss, j, samples));
        }
    }
    options.sort_by(|a, b| a.0.total_cmp(&b.0));
    for (_, j, samples) in options {
        if !out.iter().enumerate().any(|(r, o)| o.mode == EMPTY && finite(query.at(r, j))) {
            continue;
        }
        let (rows, delta) = samples.unwrap_or_else(|| offset_samples(cal, track, j));
        for (k, o) in out.iter_mut().enumerate() {
            let donor = query.at(k, j);
            if o.mode == EMPTY && finite(donor) {
                *o = Placement {
                    value: add(donor, delta[around(&rows, query.rows[k])]),
                    mode: OFFSET,
                };
            }
        }
        if out.iter().all(|o| o.mode != EMPTY) {
            break;
        }
    }
}

fn bridge_offsets(model: &Model, query: &FrameWindow<'_>, track: usize, out: &mut [Placement]) {
    let cal = &model.calibration;
    let mut bridges = Vec::new();
    for mid in 0..cal.tracks {
        if mid == track {
            continue;
        }
        let offset = if let Some(table) = &model.offsets {
            table.get(cal, track, mid).filter(|s| s.count >= 3).map(|s| s.centre)
        } else {
            let (_, delta) = offset_samples(cal, track, mid);
            (delta.len() >= 3).then(|| center(&delta))
        };
        if let Some(offset) = offset {
            bridges.push((mid, offset));
        }
    }
    bridges.sort_by(|a, b| model.distance[track][a.0].total_cmp(&model.distance[track][b.0]));
    bridges.truncate(8);
    let mut links = Vec::new();
    for j in 0..cal.tracks {
        if !out
            .iter()
            .enumerate()
            .any(|(r, p)| p.mode == EMPTY && finite(query.at(r, j)))
        {
            continue;
        }
        for &(mid, near) in &bridges {
            let Some(stats) = (if let Some(table) = &model.offsets {
                table.get(cal, mid, j)
            } else {
                offset_stats(&offset_samples(cal, mid, j).1)
            }) else {
                continue;
            };
            let cost = stats.error + 0.13 * (norm(near) + norm(stats.centre));
            links.push((cost, j, add(near, stats.centre)));
        }
    }
    links.sort_by(|a, b| a.0.total_cmp(&b.0));
    for (_, j, delta) in links {
        for (i, o) in out.iter_mut().enumerate() {
            let donor = query.at(i, j);
            if o.mode == EMPTY && finite(donor) {
                *o = Placement {
                    value: add(donor, delta),
                    mode: OFFSET,
                };
            }
        }
        if out.iter().all(|o| o.mode != EMPTY) {
            break;
        }
    }
}

pub(super) fn complete(
    model: &Model,
    query: &FrameWindow<'_>,
    poses: &[&[motion::State]],
    track: usize,
    fps: f64,
    out: &mut [Placement],
) {
    if !(0..model.calibration.rows.len()).any(|r| finite(model.calibration.at(r, track))) {
        return;
    }
    borrow(model, query, poses, track, fps, out);
    if out.iter().any(|o| o.mode == EMPTY) {
        measured_offsets(model, query, track, out);
    }
    if out.iter().any(|o| o.mode == EMPTY) {
        bridge_offsets(model, query, track, out);
    }
}
