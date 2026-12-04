use super::*;

// Both relative rotations and loose offsets are looked up by the same six
// closest configurations. Store example features once, in the anchor frame.
pub(super) struct Examples {
    ids: Vec<usize>,
    rows: Vec<usize>,
    local: Vec<Point>,
}

impl Examples {
    pub fn new(model: &Model, anchor: usize, keys: &[usize], ids: Vec<usize>) -> Self {
        let mut local = Vec::with_capacity(keys.len() * ids.len());
        for &k in keys {
            let pose = model.poses[anchor][k];
            local.extend(ids.iter().map(|&t| pose.local(model.calibration.at(k, t))));
        }
        Self {
            ids,
            rows: keys.iter().map(|&k| model.calibration.rows[k]).collect(),
            local,
        }
    }

    // A bounded insertion buffer avoids allocating a query-by-example tile.
    pub fn nearest(
        &self,
        points: &[Point],
        frame: usize,
        pose: Pose,
        fps: f64,
    ) -> ([(usize, f64); 6], usize) {
        let mut features = [MISSING; 8];
        for (i, &t) in self.ids.iter().enumerate() {
            features[i] = pose.local(points[t]);
        }
        let cost_at = |key: usize, r: usize| {
            let mut cost = 0.0;
            let mut common: usize = 0;
            let start = key * self.ids.len();
            for (i, &q) in features[..self.ids.len()].iter().enumerate() {
                let d = sub(q, self.local[start + i]);
                if finite(d) {
                    cost += dot(d, d).min(0.04);
                    common += 1;
                }
            }
            cost /= common.max(1) as f64;
            cost += (0.009 * (frame.abs_diff(r) as f64 / fps).min(5.0)).powi(2);
            cost += if common == 0 {
                0.0025
            } else {
                0.00015 / common as f64
            };
            cost
        };
        let mut best = [(0, f64::INFINITY); 6];
        let mut len = 0;
        let mut first_omitted = f64::INFINITY;
        for (key, &r) in self.rows.iter().enumerate() {
            let cost = cost_at(key, r);
            let at = best[..len].partition_point(|&(_, v)| v <= cost);
            if at < 6 {
                first_omitted = first_omitted.min(best[5].1);
                let end = len.min(5);
                best.copy_within(at..end, at + 1);
                best[at] = (key, cost);
                len = (len + 1).min(6);
            } else {
                first_omitted = first_omitted.min(cost);
            }
        }
        // The frozen 1.26 partition chooses specific example offsets on a tie.
        // Revisit only this row, which has at most 160 recorded examples.
        if len == 6 && best[5].1 == first_omitted {
            let costs: Vec<_> = self
                .rows
                .iter()
                .enumerate()
                .map(|(k, &r)| cost_at(k, r))
                .collect();
            let mut indices: Vec<_> = (0..costs.len()).collect();
            super::super::partition::nth(&costs, &mut indices, 5);
            for (slot, &key) in best.iter_mut().zip(&indices) {
                *slot = (key, costs[key]);
            }
        }
        let mut total = 0.0;
        for (_, w) in &mut best[..len] {
            *w = 1.0 / (*w + 0.00006).powi(2);
            total += *w;
        }
        for (_, w) in &mut best[..len] {
            *w /= total;
        }
        (best, len)
    }
}

pub(super) struct Edge {
    anchor: usize,
    here: Point,
    there: Point,
    reliability: f64,
    examples: Examples,
    rotations: Vec<Mat3>,
    average: Mat3,
}

fn weighted_rotation(terms: impl Iterator<Item = (Mat3, f64)>) -> Mat3 {
    let mut matrix = [[0.0; 3]; 3];
    for (rotation, weight) in terms {
        for i in 0..3 {
            matrix[i] = add(matrix[i], scale(rotation[i], weight));
        }
    }
    proper(matrix).0
}

impl Edge {
    fn prior(&self, points: &[Point], frame: usize, pose: Pose, fps: f64) -> Mat3 {
        let relative = if self.examples.ids.is_empty() {
            let near = around(&self.examples.rows, frame);
            weighted_rotation([(self.rotations[near], 0.5), (self.average, 0.5)].into_iter())
        } else {
            let (best, n) = self.examples.nearest(points, frame, pose, fps);
            weighted_rotation(best[..n].iter().map(|&(k, w)| (self.rotations[k], w)))
        };
        matmul(relative, pose.rotation)
    }
}

pub(super) fn library(model: &Model, joints: Vec<joints::Joint>) -> Vec<Vec<Edge>> {
    let mut edges: Vec<Vec<Edge>> = (0..model.bones.len()).map(|_| Vec::new()).collect();
    for joint in joints {
        let (a, b) = (joint.left, joint.right);
        let keys = spaced(
            (0..model.calibration.rows.len())
                .filter(|&i| model.poses[a][i].direct && model.poses[b][i].direct)
                .collect(),
            160,
        );
        let [ca, cb] = joint.centers;
        for (child, anchor, here, there) in [(a, b, ca, cb), (b, a, cb, ca)] {
            let distance = |id: usize| min_distance(&model.distance[id], &model.bones[child]);
            let mut ids: Vec<_> = (0..model.owners.len())
                .filter(|&id| {
                    model.owners[id] != Some(child)
                        && model.owners[id] != Some(anchor)
                        && distance(id) < 0.75
                        && keys
                            .iter()
                            .filter(|&&k| finite(model.calibration.at(k, id)))
                            .count()
                            >= keys.len() / 2
                })
                .collect();
            ids.sort_by(|&i, &j| distance(i).total_cmp(&distance(j)));
            ids.truncate(8);
            let rotations: Vec<_> = keys
                .iter()
                .map(|&k| {
                    matmul(
                        model.poses[child][k].rotation,
                        transpose(model.poses[anchor][k].rotation),
                    )
                })
                .collect();
            let average =
                weighted_rotation(rotations.iter().map(|&r| (r, 1.0 / rotations.len() as f64)));
            edges[child].push(Edge {
                anchor,
                here,
                there,
                reliability: 1.0 / (1.0 + (joint.error / 0.008).powi(2)),
                examples: Examples::new(model, anchor, &keys, ids),
                rotations,
                average,
            });
        }
    }
    edges
}

#[derive(Clone, Copy)]
pub(super) struct State {
    pub pose: Pose,
    pub depth: u8,
}

pub(super) fn solve(model: &Model, query: &Frames, fps: f64, width: usize) -> Vec<Vec<State>> {
    let seen: Vec<_> = model
        .poses
        .iter()
        .map(|poses| {
            let ids: Vec<_> = (0..poses.len()).filter(|&i| poses[i].direct).collect();
            let rows: Vec<_> = ids.iter().map(|&i| model.calibration.rows[i]).collect();
            (ids, rows)
        })
        .collect();
    let indices: Vec<_> = (0..query.rows.len()).collect();
    crate::par::par_map_at_most(&indices, width, |&i| {
        let row = query.rows[i];
        let points = query.row(i);
        let (mut states, mut priors): (Vec<_>, Vec<_>) = model
            .bones
            .iter()
            .enumerate()
            .map(|(b, bone)| {
                let (ids, rows) = &seen[b];
                let prior = if rows.is_empty() {
                    eye()
                } else {
                    model.poses[b][ids[around(rows, row)]].rotation
                };
                let pose = rigid(bone, points, &[], prior, 1e-9);
                (State {
                    pose,
                    depth: if pose.direct {
                        0
                    } else if pose.count > 0 {
                        20
                    } else {
                        100
                    },
                }, prior)
            })
            .unzip();
        for _ in 0..states.len().min(6) {
            let mut changed = false;
            for (child, edges) in model.edges.iter().enumerate() {
                for e in edges {
                    let anchor = states[e.anchor];
                    if states[child].pose.direct || anchor.depth + 1 >= states[child].depth {
                        continue;
                    }
                    let prior = e.prior(points, row, anchor.pose, fps);
                    let extras = [(e.here, anchor.pose.world(e.there), e.reliability)];
                    let pose = rigid(&model.bones[child], points, &extras, prior, 0.00018);
                    priors[child] = prior;
                    states[child].pose.rotation = pose.rotation;
                    states[child].pose.shift = pose.shift;
                    states[child].depth = anchor.depth + 1;
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
        let mut updates = Vec::new();
        let mut extras = Vec::new();
        for _ in 0..3 {
            updates.clear();
            for (child, edges) in model.edges.iter().enumerate() {
                let state = states[child];
                if edges.is_empty() || state.pose.direct || state.depth >= 100 {
                    continue;
                }
                extras.clear();
                for e in edges {
                    let a = states[e.anchor];
                    if a.depth < state.depth || (a.depth < 100 && a.pose.count > 0) {
                        extras.push((
                            e.here,
                            a.pose.world(e.there),
                            e.reliability / (1.0 + 0.25 * f64::from(a.depth.min(8))),
                        ));
                    }
                }
                let fit = rigid(&model.bones[child], points, &extras, priors[child], 0.00018);
                updates.push((child, fit.rotation, fit.shift));
            }
            if updates.is_empty() {
                break;
            }
            for &(child, r, t) in &updates {
                states[child].pose.rotation = r;
                states[child].pose.shift = t;
            }
        }
        states
    })
}
