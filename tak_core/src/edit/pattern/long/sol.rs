//! Frozen Sol engine. Fit local marker clouds and joint constraints from the
//! erased take, then solve the active bones in two simultaneous passes.
use super::super::{finite, math::*, rows::Rows as VisibleRows, Kind, Mat3, Packet, Point, MISSING};
use super::names::{sol_neighbours, JointKind, Names, SOL_LINKS};
use super::numeric::*;
use super::PreparedLong;
use std::collections::{BTreeMap, BTreeSet};

type Groups = BTreeMap<&'static str, Vec<usize>>;

pub(super) struct Layout {
    groups: Groups,
    guide_order: Vec<&'static str>,
    neighbours: Groups,
    visible: VisibleRows,
}

impl Layout {
    pub(super) fn new(names: &Names, visible: &[VisibleRows]) -> Self {
        let groups = names.groups();
        let mut guide_order: Vec<_> = groups.keys().copied().collect();
        let degree = |name| SOL_LINKS.iter().filter(|&&(a, b, _, _)| a == name || b == name).count();
        guide_order.sort_by(|&a, &b| {
            degree(b).cmp(&degree(a)).then(groups[b].len().cmp(&groups[a].len())).then(a.cmp(b))
        });
        let neighbours = groups.keys().map(|&name| (name, sol_neighbours(name, &groups))).collect();
        let visible = VisibleRows::union(
            names.tracks.iter().flat_map(|&i| visible[i].runs().iter().cloned()).collect(),
        );
        Self { groups, guide_order, neighbours, visible }
    }

    pub(super) fn retained_bytes(&self) -> usize {
        let group_bytes = self.groups.iter().chain(&self.neighbours).map(|(_, columns)| {
            std::mem::size_of::<(&str, Vec<usize>)>() + columns.capacity() * std::mem::size_of::<usize>()
        }).sum::<usize>();
        group_bytes + self.guide_order.capacity() * std::mem::size_of::<&str>() + self.visible.retained_bytes()
    }
}

#[derive(Clone, Copy)]
struct Pose {
    r: Mat3,
    t: Point,
    support: f64,
    rank_deficient: bool,
}

impl Pose {
    fn world(self, point: Point) -> Point {
        add(matvec(self.r, point), self.t)
    }
    fn local(self, point: Point) -> Point {
        matvec(transpose(self.r), sub(point, self.t))
    }
}

struct Bone {
    columns: Vec<usize>,
    local: Vec<Point>,
    guide: Point,
    calibration: Vec<Pose>,
}

struct Joint {
    a: &'static str,
    b: &'static str,
    centres: [Point; 2],
    axes: Option<[Point; 2]>,
    relative: Mat3,
    weight: f64,
}

struct Rows<'a> {
    packet: &'a Packet,
    frames: Vec<usize>,
    withhold: Vec<bool>,
    active: BTreeSet<usize>,
}

impl Rows<'_> {
    fn at(&self, row: usize, column: usize) -> Point {
        if self.withhold[row] && self.active.contains(&column) {
            MISSING
        } else {
            self.packet.at(self.frames[row], column)
        }
    }

    fn len(&self) -> usize {
        self.frames.len()
    }
}

fn unit(p: Point) -> Point {
    if !finite(p) {
        return MISSING;
    }
    let length = norm(p).max(1e-12);
    p.map(|v| v / length)
}

fn unit32(p: Point) -> Point {
    if !finite(p) {
        return MISSING;
    }
    let length = norm32(p).max(1e-12);
    p.map(|v| f64::from(v as f32 / length))
}

fn difference(a: Point, b: Point, calibration: bool) -> Point {
    if calibration {
        sub32(a, b)
    } else {
        sub(a, b)
    }
}

fn pair(rows: &Rows<'_>, columns: &[usize], calibration: bool) -> Option<(usize, usize)> {
    let mut best = (0.004, None);
    for (i, &a) in columns.iter().enumerate() {
        for &b in &columns[i + 1..] {
            let distances: Vec<_> = (0..rows.len())
                .filter_map(|f| {
                    let d = difference(rows.at(f, a), rows.at(f, b), calibration);
                    finite(d).then(|| {
                        if calibration {
                            f64::from(norm32(d))
                        } else {
                            norm(d)
                        }
                    })
                })
                .collect();
            let count = distances.len();
            if count < 8 {
                continue;
            }
            let distance = median(distances);
            let distance = if calibration {
                f64::from(distance as f32)
            } else {
                distance
            };
            let weight = distance * (count as f64 / rows.len() as f64);
            if weight > best.0 {
                best = (weight, Some((a, b)));
            }
        }
    }
    best.1
}

fn guides(samples: &Rows<'_>, rows: &Rows<'_>, layout: &Layout) -> (Vec<Point>, Vec<Point>) {
    let pairs: Vec<_> = layout.guide_order
        .iter()
        .filter_map(|&name| pair(samples, &layout.groups[name], true))
        .collect();
    let make = |rows: &Rows<'_>, calibration| {
        (0..rows.len())
            .map(|f| {
                pairs
                    .iter()
                    .find_map(|&(a, b)| {
                        let d = difference(rows.at(f, b), rows.at(f, a), calibration);
                        if calibration {
                            (norm32(d) > 0.004).then(|| unit32(d))
                        } else {
                            (norm(d) > 0.004).then(|| unit(d))
                        }
                    })
                    .unwrap_or(MISSING)
            })
            .collect()
    };
    (make(samples, true), make(rows, false))
}

fn seed(
    rows: &Rows<'_>,
    columns: &[usize],
    neighbours: &[usize],
    guide: &[Point],
    calibration: bool,
) -> Option<(bool, Vec<Pose>)> {
    let pair = pair(rows, columns, calibration);
    let (a, b) = match pair {
        Some(pair) => pair,
        None => (columns[0], *neighbours.first()?),
    };
    let primary: Vec<_> = (0..rows.len())
        .map(|f| difference(rows.at(f, b), rows.at(f, a), calibration))
        .collect();
    let mut best = (0.005, None);
    for &col in columns {
        if pair.is_none() || col == a || col == b {
            continue;
        }
        let area: Vec<_> = primary
            .iter()
            .enumerate()
            .filter_map(|(f, &p)| {
                let d = difference(rows.at(f, col), rows.at(f, a), calibration);
                let v = if calibration {
                    f64::from(norm32(cross32(unit32(p), d)))
                } else {
                    norm(cross(unit(p), d))
                };
                v.is_finite().then_some(v)
            })
            .collect();
        let count = area.len();
        if count == 0 {
            continue;
        }
        let center = median(area);
        let score = if calibration {
            f64::from(center as f32)
        } else {
            center
        } * (count as f64 / rows.len() as f64);
        if score > best.0 {
            best = (score, Some(col));
        }
    }
    Some((calibration && best.1.is_some(),
        primary
            .into_iter()
            .zip(guide)
            .enumerate()
            .map(|(f, (p, &guide))| {
                let t = rows.at(f, a);
                let col = best.1;
                let x = if calibration { unit32(p) } else { unit(p) };
                let z = if let Some(col) = col.filter(|_| calibration) {
                    let v = unit32(sub32(rows.at(f, col), t));
                    unit32(cross32(x, v))
                } else {
                    let direction = col.map_or(guide, |col| sub(rows.at(f, col), t));
                    unit(cross(x, unit(direction)))
                };
                let y = if calibration && col.is_some() {
                    cross32(z, x)
                } else {
                    cross(z, x)
                };
                let length = if calibration {
                    f64::from(norm32(p))
                } else {
                    norm(p)
                };
                let support = if norm(z) > 0.99 && finite(y) && length > 0.004 {
                    1.0
                } else {
                    0.0
                };
                Pose {
                    r: transpose([x, y, z]),
                    t,
                    support,
                    rank_deficient: false,
                }
            })
            .collect(),
    ))
}

fn bone(
    samples: &Rows<'_>,
    columns: &[usize],
    neighbours: &[usize],
    guides: &[Point],
) -> Option<Bone> {
    let (float_basis, calibration) = seed(samples, columns, neighbours, guides, true)?;
    let valid: Vec<_> = calibration
        .iter()
        .enumerate()
        .filter(|(_, p)| p.support > 0.0)
        .collect();
    if valid.len() < 8 {
        return None;
    }
    let mut kept = Vec::new();
    let mut local = Vec::new();
    for &i in columns {
        let coords: Vec<_> = valid
            .iter()
            .map(|&(f, p)| {
                let local = transpose(p.r);
                let v = sub32(samples.at(f, i), p.t);
                if float_basis {
                    // Three measured markers keep calibration and its local
                    // point contraction in the source's f32 precision.
                    local.map(|a| {
                        let [x, y, z] = std::array::from_fn(|i| (a[i] as f32) * (v[i] as f32));
                        f64::from(x + y + z)
                    })
                } else {
                    matvec(local, v)
                }
            })
            .filter(|p| finite(*p))
            .collect();
        if coords.len() >= 8 {
            kept.push(i);
            let median = if float_basis {
                median_calibration_point(&coords)
            } else {
                median_point(&coords)
            };
            local.push(median);
        }
    }
    if kept.is_empty() {
        return None;
    }
    let bearings: Vec<_> = valid
        .iter()
        .map(|&(f, p)| matvec(transpose(p.r), guides[f]))
        .filter(|p| finite(*p))
        .collect();
    let guide = if bearings.is_empty() {
        [0.0; 3]
    } else {
        unit(median_point(&bearings))
    };
    Some(Bone {
        columns: kept,
        local,
        guide,
        calibration,
    })
}

fn median_calibration_point(coords: &[Point]) -> Point {
    std::array::from_fn(|axis| {
        let mut samples = coords.iter().map(|p| p[axis] as f32).collect::<Vec<_>>();
        let n = samples.len();
        let (below, middle, _) = samples.select_nth_unstable_by(n / 2, f32::total_cmp);
        let centre = if n % 2 == 0 {
            (*middle + below.iter().copied().max_by(f32::total_cmp).unwrap()) / 2.0
        } else {
            *middle
        };
        f64::from(centre)
    })
}

fn joint(
    samples: &Rows<'_>,
    names: &Names,
    bones: &BTreeMap<&str, Bone>,
    link: super::names::SolLink,
) -> Option<Joint> {
    let (a, b, kind, landmarks) = link;
    let first = bones.get(a)?;
    let second = bones.get(b)?;
    let landmarks: Vec<_> = landmarks.iter().map(|n| names.column(n)).collect();
    let rows: Vec<_> = first
        .calibration
        .iter()
        .zip(&second.calibration)
        .enumerate()
        .filter(|(_, (a, b))| a.support > 0.0 && b.support > 0.0)
        .collect();
    if rows.len() < 12 {
        return None;
    }
    let mut relative = [[0.0; 3]; 3];
    let mut initial = [Vec::new(), Vec::new()];
    let mut gram = [[0.0; 6]; 6];
    let mut rhs = [0.0; 6];
    let mut designs = Vec::new();
    for &(f, (&a, &b)) in &rows {
        let mut middle = f32_point(scale(add(a.t, b.t), 0.5));
        let mut measured = [0.0; 3];
        let mut count = 0;
        for &i in &landmarks {
            let point = samples.at(f, i);
            if finite(point) {
                measured = f32_point(add(measured, point));
                count += 1;
            }
        }
        if count > 0 {
            middle = scale(measured, 1.0 / f64::from(count));
        }
        initial[0].push(a.local(middle));
        initial[1].push(b.local(middle));
        relative = matrix_add(relative, matmul(transpose(a.r), b.r));
        let design: [[f64; 6]; 3] = std::array::from_fn(|i| {
            std::array::from_fn(|j| if j < 3 { a.r[i][j] } else { -b.r[i][j - 3] })
        });
        let response = sub32(b.t, a.t);
        for (&d, y) in design.iter().zip(response) {
            for i in 0..6 {
                rhs[i] = d[i].mul_add(y, rhs[i]);
                for j in 0..6 {
                    gram[i][j] = d[i].mul_add(d[j], gram[i][j]);
                }
            }
        }
        designs.push((design, response));
    }
    let centres = initial.each_ref().map(|points| median_point(points));
    let shrink = 0.012 * rows.len() as f64;
    let with_ridge: [[f64; 6]; 6] = std::array::from_fn(|i| {
        std::array::from_fn(|j| gram[i][j] + if i == j { shrink } else { 0.0 })
    });
    let rhs = std::array::from_fn(|i| rhs[i] + shrink * centres[i / 3][i % 3]);
    let x = solve_positive(with_ridge, rhs)?;
    let residual = median(
        designs
            .into_iter()
            .map(|(design, response)| {
                norm(sub(
                    design.map(|d| d.into_iter().zip(x).map(|(a, b)| a * b).sum()),
                    response,
                ))
            })
            .collect(),
    );
    let axes = if kind == JointKind::Hinge {
        let matrix = gram.map(|d| d.map(|v| v / rows.len() as f64));
        super::hinge_eigen::lowest(matrix).and_then(|(first, second, [a, b, c, d, e, f])| {
            let (a, b) = ([a, b, c], [d, e, f]);
            (second > 0.001 && first < 0.55 * second && norm(a).min(norm(b)) > 0.35)
                .then(|| [unit(a), unit(b)])
        })
    } else {
        None
    };
    Some(Joint {
        a,
        b,
        centres: [x[..3].try_into().unwrap(), x[3..].try_into().unwrap()],
        axes,
        relative: rotation(matrix_scale(relative, 1.0 / rows.len() as f64)),
        weight: 1.0 / (1.0 + residual / 0.025),
    })
}

fn fit(points: &[(Point, Point, f64)], bias: Mat3, support: f64) -> Pose {
    let mass = points.iter().map(|&(_, _, w)| w).sum::<f64>().max(1e-15);
    let mut x = [0.0; 3];
    let mut y = [0.0; 3];
    for &(local, world, w) in points {
        if w == 0.0 {
            continue;
        }
        x = add(x, scale(local, w / mass));
        y = add(y, scale(world, w / mass));
    }
    let mut cov = [[0.0; 3]; 3];
    for &(local, world, w) in points {
        if w != 0.0 {
            cov = matrix_add(cov, outer(scale(sub(world, y), w / mass), local));
        }
    }
    let (r, rank_deficient) = rotation_with_rank(matrix_add(cov, bias));
    Pose {
        r,
        t: sub(y, matvec(r, x)),
        support,
        rank_deficient,
    }
}

fn samples(
    rows: &Rows<'_>,
    row: usize,
    bone: &Bone,
    points: &mut Vec<(Point, Point, f64)>,
) -> usize {
    points.clear();
    points.extend(
        bone.columns
            .iter()
            .zip(&bone.local)
            .filter_map(|(&i, &local)| {
                let point = rows.at(row, i);
                finite(point).then_some((local, point, 1.0))
            }),
    );
    points.len()
}

type WeightedPoint = (Point, Point, f64);

struct PoseLink<'a> {
    joint: &'a Joint,
    side: usize,
    other: usize,
    relative: Mat3,
}

struct BoneMotion {
    frames: Vec<usize>,
    poses: Vec<Pose>,
}

fn adjust_pose(
    rows: &Rows<'_>, row: usize, bone: &Bone, original: Pose, links: &[PoseLink<'_>],
    points: &mut Vec<WeightedPoint>, mut pose_at: impl FnMut(usize) -> Pose,
) -> Pose {
    if original.support >= 0.99 || links.is_empty() {
        return original;
    }
    let gain = match samples(rows, row, bone, points) {
        0 => 1.0,
        1 => 0.6,
        _ => 0.2,
    };
    let mut orientation = [[0.0; 3]; 3];
    let mut constraint = 0.0;
    for &PoseLink { joint, side, other, relative } in links {
        let other = pose_at(other);
        let w = other.support * joint.weight;
        let center = joint.centres[side];
        let world = other.world(joint.centres[1 - side]);
        points.push((center, world, gain * w));
        if let Some(axes) = joint.axes {
            let local = add(center, scale(axes[side], 0.08));
            let world = add(world, scale(matvec(other.r, axes[1 - side]), 0.08));
            points.push((local, world, gain * w * 0.45));
        }
        orientation = matrix_add(orientation, matrix_scale(matmul(other.r, relative), w));
        constraint += w;
    }
    if constraint <= 0.06 {
        return original;
    }
    let bias = matrix_add(
        matrix_scale(orientation, 1e-4),
        matrix_scale(original.r, 1e-5 * original.support),
    );
    fit(points, bias, original.support.max((constraint * 0.50).min(0.42)))
}

fn poses(
    calibration: &Rows<'_>,
    rows: &Rows<'_>,
    names: &Names,
    layout: &Layout,
    requested: &BTreeMap<&'static str, VisibleRows>,
    width: usize,
) -> (
    BTreeMap<&'static str, Bone>,
    BTreeMap<&'static str, BoneMotion>,
) {
    let groups = &layout.groups;
    let (guides, guide) = guides(calibration, rows, layout);
    let neighbours = |parts: &BTreeSet<&str>| -> BTreeSet<&'static str> {
        SOL_LINKS.iter().flat_map(|&(a, b, _, _)| {
            [parts.contains(a).then_some(b), parts.contains(b).then_some(a)].into_iter().flatten()
        }).collect()
    };
    let targets = requested.keys().copied().collect();
    let middle = neighbours(&targets);
    let mut needed = neighbours(&middle);
    needed.extend(targets.iter().copied());
    needed.extend(middle.iter().copied());
    let groups_to_fit: Vec<_> = groups.iter()
        .filter(|(name, _)| needed.contains(*name))
        .collect();
    let bones: BTreeMap<_, _> = crate::par::par_map_at_most(
        &groups_to_fit, width, |&(&name, columns)| {
            bone(
                calibration,
                columns,
                &layout.neighbours[name],
                &guides,
            )
            .map(|bone| (name, bone))
        },
    ).into_iter().flatten().collect();
    let links: Vec<_> = SOL_LINKS.into_iter()
        .filter(|&(a, b, _, _)| middle.contains(a) || middle.contains(b)).collect();
    let joints: Vec<_> = crate::par::par_map_at_most(&links, width, |&link| {
        joint(calibration, names, &bones, link)
    }).into_iter().flatten().collect();
    let bones_by_index: Vec<_> = bones.iter().collect();
    let index: BTreeMap<_, _> = bones_by_index.iter().enumerate()
        .map(|(i, &(&name, _))| (name, i)).collect();
    let seeds = crate::par::par_map_at_most(&bones_by_index, width, |&(&name, bone)| {
        (bone.columns.len() == 1).then(|| seed(rows, &bone.columns, &layout.neighbours[name], &guide, false))
            .flatten()
            .map(|(_, poses)| poses)
    });
    let links_for = |name, second_pass| {
        joints.iter().filter_map(|joint| {
            let (peer, side, relative) = if joint.a == name {
                (joint.b, 0, transpose(joint.relative))
            } else if joint.b == name {
                (joint.a, 1, joint.relative)
            } else {
                return None;
            };
            if second_pass && !middle.contains(peer) {
                return None;
            }
            Some(PoseLink { joint, side, other: *index.get(peer)?, relative })
        }).collect::<Vec<_>>()
    };
    let first_links: Vec<_> = bones_by_index.iter().map(|&(&name, _)| links_for(name, false)).collect();
    let targets: Vec<_> = targets.iter().filter_map(|&name| {
        Some((name, *index.get(name)?, links_for(name, true), &requested[name]))
    }).collect();
    let blocks: Vec<_> = (0..rows.len()).step_by(64).collect();
    let solved = crate::par::par_map_at_most(&blocks, width, |&first| {
        let stop = (first + 64).min(rows.len());
        let mut output: Vec<_> = targets.iter().map(|_| Vec::with_capacity(stop - first)).collect();
        let mut anchors = vec![None; bones_by_index.len()];
        let mut first_pass = vec![None; bones_by_index.len()];
        let (mut anchor_points, mut first_points, mut last_points) = (Vec::new(), Vec::new(), Vec::new());
        for row in first..stop {
            anchors.fill(None);
            first_pass.fill(None);
            let mut anchor = |index: usize| {
                *anchors[index].get_or_insert_with(|| {
                    if let Some(seed) = seeds[index].as_ref().map(|seeds| seeds[row]).filter(|s| s.support > 0.0) {
                        return Pose { support: 0.30, ..seed };
                    }
                    let bone = bones_by_index[index].1;
                    let count = samples(rows, row, bone, &mut anchor_points);
                    let support = match count {
                        0 | 1 => 0.0,
                        2 => 0.8,
                        _ => 1.0,
                    };
                    let direction = if finite(guide[row]) { guide[row] } else { [0.0; 3] };
                    fit(&anchor_points, matrix_scale(outer(direction, bone.guide), 2e-5), support)
                })
            };
            for (out, &(_, index, ref links, needed)) in output.iter_mut().zip(&targets) {
                if !needed.contains(rows.frames[row]) {
                    continue;
                }
                let original = anchor(index);
                let pose = adjust_pose(rows, row, bones_by_index[index].1, original, links, &mut last_points, |other| {
                    *first_pass[other].get_or_insert_with(|| {
                        let original = anchor(other);
                        adjust_pose(rows, row, bones_by_index[other].1, original, &first_links[other], &mut first_points, &mut anchor)
                    })
                });
                out.push(pose);
            }
        }
        output
    });
    let mut last: BTreeMap<_, _> = targets.iter().map(|&(name, _, _, needed)| {
        let frames = needed.runs().iter().flat_map(|run| run.clone()).collect();
        (name, BoneMotion { frames, poses: Vec::with_capacity(needed.len()) })
    }).collect();
    for block in solved {
        for (target, part) in targets.iter().zip(block) {
            last.get_mut(target.0).unwrap().poses.extend(part);
        }
    }
    (bones, last)
}

pub(super) fn propose(
    packet: &Packet, prepared: &PreparedLong, methods: &[usize], width: usize,
) -> (Vec<Vec<Point>>, usize) {
    let gaps = &packet.gaps;
    let names = &prepared.names;
    let active: BTreeSet<_> = gaps
        .iter()
        .filter(|g| packet.kinds[g.track] == Kind::Set)
        .map(|g| g.track)
        .collect();
    let in_gap = VisibleRows::union(gaps.iter().map(|gap| gap.first..gap.stop).collect());
    let edges: BTreeSet<_> = gaps
        .iter()
        .flat_map(|g| [g.first.checked_sub(1), Some(g.stop)])
        .flatten()
        .filter(|&f| f < packet.frames && !in_gap.contains(f))
        .collect();
    let excluded = VisibleRows::union(in_gap.runs().iter().cloned()
        .chain(edges.iter().map(|&f| f..f + 1)).collect());
    let mut active_visible = active.iter().map(|&i| &prepared.visible[i]);
    let initial = active_visible.next().expect("Sol has an active set gap");
    let available = active_visible.fold(initial.clone(), |common, rows| common.overlap(rows))
        .without(&excluded);
    let probes = if available.len() >= 16 {
        available.linspace((available.len() / 4).min(24))
    } else {
        Vec::new()
    };
    let probe_rows = VisibleRows::union(probes.iter().map(|&f| f..f + 1).collect());
    let frames = prepared.sol.visible.without(&probe_rows).linspace(384);
    let calibration = Rows {
        packet,
        withhold: vec![false; frames.len()],
        frames,
        active: BTreeSet::new(),
    };
    let mut requested = BTreeMap::<_, Vec<_>>::new();
    for (gap, &method) in gaps.iter().zip(methods) {
        if method == 0 {
            continue;
        }
        let frames = requested.entry(names.sol(gap.track)).or_default();
        frames.push(gap.first..gap.stop);
        frames.extend([gap.first.checked_sub(1), Some(gap.stop)].into_iter()
            .flatten().filter(|f| edges.contains(f)).map(|f| f..f + 1));
    }
    let requested: BTreeMap<_, _> = requested.into_iter()
        .map(|(bone, ranges)| (bone, VisibleRows::union(ranges))).collect();
    // The probes only affect calibration. Query poses and the one-column
    // seed each depend on observations from the current frame.
    let indices: Vec<_> = VisibleRows::union(requested.values()
        .flat_map(|needed| needed.runs().iter().cloned()).collect())
        .runs().iter().flat_map(|run| run.clone()).collect();
    let withhold = indices
        .iter()
        .map(|f| edges.contains(f))
        .collect();
    let rows = Rows {
        packet,
        frames: indices,
        withhold,
        active,
    };
    let (models, poses) = poses(&calibration, &rows, names, &prepared.sol, &requested, width);
    let mut rank_deficient = 0;
    let predictions = gaps.iter().zip(methods)
        .map(|(g, &method)| {
            if method == 0 {
                return Vec::new();
            }
            let mut output = vec![MISSING; g.len()];
            let tag = names.sol(g.track);
            let Some(motion) = poses.get(tag) else {
                return output;
            };
            let bone = &models[tag];
            let Some(i) = bone.columns.iter().position(|&i| i == g.track) else {
                return output;
            };
            let local = bone.local[i];
            let edge_offsets = [g.first.checked_sub(1), Some(g.stop)].map(|edge| {
                let edge = edge.filter(|f| edges.contains(f))?;
                let observed = packet.at(edge, g.track);
                let pose = motion.poses[motion.frames.binary_search(&edge).unwrap()];
                if pose.support <= 0.0 || !finite(observed) {
                    return None;
                }
                let correction = matvec(transpose(pose.r), sub(observed, pose.world(local)));
                (norm(correction) <= 0.15).then_some(correction)
            });
            let decay = (0.025 * packet.fps).max((0.28 * packet.fps).min(g.len() as f64 * 0.25));
            let first_row = motion.frames.binary_search(&g.first).unwrap();
            for (i, out) in output.iter_mut().enumerate() {
                let pose = motion.poses[first_row + i];
                if pose.support <= 0.0 {
                    continue;
                }
                rank_deficient += usize::from(pose.rank_deficient);
                let mut residual = [0.0; 3];
                let mut mass: f64 = 0.0;
                for (offset, distance) in edge_offsets.iter().zip([i + 1, g.len() - i]) {
                    if let Some(offset) = offset {
                        let w = (-(distance as f64) / decay).exp();
                        residual = add(residual, scale(matvec(pose.r, *offset), w));
                        mass += w;
                    }
                }
                *out = f32_point(add(pose.world(local), scale(residual, 1.0 / mass.max(1.0))));
            }
            output
        })
        .collect();
    (predictions, rank_deficient)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rank_one_rotation_is_ambiguous_until_oriented_by_the_guide() {
        let cloud = [
            ([-0.125, 0.0, 0.0], [-0.125, 0.0, 0.0], 1.0),
            ([0.0; 3], [0.0; 3], 1.0),
            ([0.125, 0.0, 0.0], [0.125, 0.0, 0.0], 1.0),
        ];
        assert!(fit(&cloud, [[0.0; 3]; 3], 1.0).rank_deficient);
        let guide = [[0.0; 3], [0.0, 0.00002, 0.0], [0.0; 3]];
        assert!(!fit(&cloud, guide, 1.0).rank_deficient);
    }
}
