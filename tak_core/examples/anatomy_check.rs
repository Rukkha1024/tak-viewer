//! Read-only anatomy port check on a supplied TAKM and its static recording.
//! `gate WALK STATIC FRAME VERTEX_INDICES` or `motion WALK STATIC FIRST LAST`.
use serde::Serialize;
use std::{env, path::Path, time::Instant};
use tak_core::{
    anatomy::{fit::Fitted, take::{self, Prepared}, Model, Pose, Vertex},
    tak,
};

fn distance(a: [f32; 3], b: [f32; 3]) -> f32 {
    a.iter().zip(b).map(|(x, y)| (x - y) * (x - y)).sum::<f32>().sqrt()
}

fn apply(m: [[f32; 4]; 3], p: [f32; 3]) -> [f32; 3] {
    m.map(|r| r[0] * p[0] + r[1] * p[1] + r[2] * p[2] + r[3])
}

fn skin(v: &Vertex, pose: &Pose) -> Option<[f32; 3]> {
    let mut p = [0.; 3];
    for (joint, weight) in v.joints.into_iter().zip(v.weights) {
        if weight <= 0. { continue; }
        if !pose.visible[joint as usize] { return None; }
        for (a, b) in p.iter_mut().zip(apply(pose.matrices[joint as usize], v.position)) {
            *a += weight * b;
        }
    }
    Some(p)
}

fn frame(prepared: &Prepared, number: i64) -> Fitted {
    prepared.calibration.subject.pose(&prepared.frames[(number - prepared.first) as usize])
}

fn gate(prepared: &Prepared, number: i64, indices: &[usize]) {
    let subject = &prepared.calibration.subject;
    let start = Instant::now();
    let fit = frame(prepared, number);
    let pose_ms = start.elapsed().as_secs_f64() * 1000.;
    let model = &subject.model;
    let vertices: Vec<_> = indices.iter().map(|&index| {
        let v = &model.vertices[index];
        serde_json::json!({"position": v.position, "normal": v.normal,
            "joints": v.joints, "weights": v.weights, "part": v.part,
            "posed": skin(v, &fit.pose)})
    }).collect();
    let rest_joints: Vec<_> = model.joints.iter().map(|j| j.position).collect();
    let index = (number - prepared.first) as usize;
    println!("anatomy_check {}", serde_json::json!({
        "places": fit.places, "turns": fit.turns, "pose": fit.pose,
        "rest_joints": rest_joints, "vertices": vertices, "pose_ms": pose_ms,
        "standing_sample": subject.standing_sample(), "sample": prepared.frames[index],
        "head_attachments": subject.head_check_points(),
        "preceding_sample": index.checked_sub(1).map(|i| &prepared.frames[i]),
    }));
}

#[derive(Clone, Default, Serialize)]
struct Jump {
    vertex_mm: f32,
    joint_mm: f32,
    joint_turn_deg: f32,
    joint_transform_mm: f32,
    frame: i64,
    vertex: usize,
}

fn joint_turn(a: [[f32; 4]; 3], b: [[f32; 4]; 3]) -> f32 {
    let trace: f32 = a.iter().zip(b).map(|(x, y)| x[..3].iter().zip(&y[..3]).map(|(u, v)| u * v).sum::<f32>()).sum();
    ((trace - 1.) * 0.5).clamp(-1., 1.).acos().to_degrees()
}

fn jump(index: usize, number: i64, v: &Vertex, vertex_mm: f32, joint_steps: &[f32],
        joint_turns: &[f32], previous: &Pose, next: &Pose) -> Jump {
    let (mut centre, mut turn, mut transform) = (0_f32, 0_f32, 0_f32);
    for (j, w) in v.joints.into_iter().zip(v.weights) {
        if w <= 0. { continue; }
        let j = j as usize;
        centre = centre.max(joint_steps[j]);
        turn = turn.max(joint_turns[j]);
        transform = transform.max(distance(apply(previous.matrices[j], v.position),
            apply(next.matrices[j], v.position)) * 1000.);
    }
    Jump { vertex_mm, joint_mm: centre, joint_turn_deg: turn,
        joint_transform_mm: transform, frame: number, vertex: index }
}

fn visible_points(model: &Model, fit: &Fitted, lower: bool) -> Vec<Option<[f32; 3]>> {
    model.vertices.iter().map(|v| {
        if lower && !model.lower_cells[v.structure as usize] { None }
        else { skin(v, &fit.pose) }
    }).collect()
}

fn motion(prepared: &Prepared, first: i64, last: i64) {
    let subject = &prepared.calibration.subject;
    let model = &subject.model;
    let mut previous = frame(prepared, first);
    let mut previous_points = visible_points(model, &previous, subject.lower_only);
    let mut maxima = vec![Jump::default(); model.structures.len()];
    let mut threshold_toggles = vec![0_u32; model.structures.len()];
    let mut max_stretch_delta = vec![0_f32; model.structures.len()];
    let mut visibility_changes = 0_u64;
    let mut pose_times = Vec::new();
    for number in first + 1..=last {
        let start = Instant::now();
        let next = frame(prepared, number);
        pose_times.push(start.elapsed().as_secs_f64() * 1000.);
        let next_points = visible_points(model, &next, subject.lower_only);
        let steps: Vec<_> = previous.places.iter().zip(&next.places)
            .map(|(a, b)| distance(a.map(|v| v as f32), b.map(|v| v as f32)) * 1000.).collect();
        let turns: Vec<_> = previous.pose.matrices.iter().zip(&next.pose.matrices)
            .map(|(&a, &b)| joint_turn(a, b)).collect();
        for (index, (&a, &b)) in previous_points.iter().zip(&next_points).enumerate() {
            if a.is_some() != b.is_some() { visibility_changes += 1; }
            let (Some(a), Some(b)) = (a, b) else { continue; };
            let vertex = &model.vertices[index];
            let Some(owner) = model.cells[vertex.structure as usize] else { continue; };
            let mm = distance(a, b) * 1000.;
            if mm > maxima[owner].vertex_mm {
                maxima[owner] = jump(index, number, vertex, mm, &steps, &turns, &previous.pose, &next.pose);
            }
        }
        for (i, (&a, &b)) in previous.stretch.iter().zip(&next.stretch).enumerate() {
            threshold_toggles[i] += u32::from((a > 0.) != (b > 0.));
            max_stretch_delta[i] = max_stretch_delta[i].max((b - a).abs());
        }
        previous = next;
        previous_points = next_points;
    }
    let mut order: Vec<_> = (0..maxima.len()).collect();
    order.sort_by(|&a, &b| maxima[b].vertex_mm.total_cmp(&maxima[a].vertex_mm));
    let jumps: Vec<_> = order.iter().map(|&i| serde_json::json!({
        "structure": model.structures[i].id, "jump": maxima[i],
        "threshold_toggles": threshold_toggles[i], "max_stretch_delta": max_stretch_delta[i]
    })).collect();
    pose_times.sort_by(f64::total_cmp);
    let pose_mean_ms = pose_times.iter().sum::<f64>() / pose_times.len().max(1) as f64;
    let pose_median_ms = pose_times.get(pose_times.len() / 2).copied().unwrap_or(0.);
    let pose_max_ms = pose_times.last().copied().unwrap_or(0.);
    println!("anatomy_check {}", serde_json::json!({
        "first": first, "last": last, "visibility_changes": visibility_changes,
        "pose_mean_ms": pose_mean_ms, "pose_median_ms": pose_median_ms,
        "pose_max_ms": pose_max_ms, "structures": jumps,
    }));
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = env::args().skip(1).collect();
    if args.len() != 5 || !matches!(args[0].as_str(), "gate" | "motion") {
        return Err("usage: anatomy_check gate WALK STATIC FRAME INDICES or motion WALK STATIC FIRST LAST".into());
    }
    if !args[1..3].iter().all(|p| Path::new(p).extension().is_some_and(|s| s.eq_ignore_ascii_case("takm"))) {
        return Err("use converted TAKM inputs".into());
    }
    let take = tak::read_take(Path::new(&args[1]))?;
    let still = Path::new(&args[2]);
    let prepared = take::prepare(&take, Some(still), None, None, || false)?;
    let first: i64 = args[3].parse()?;
    let last = if args[0].starts_with("gate") { first } else { args[4].parse()? };
    if first < prepared.first || last < first || last - prepared.first >= prepared.frames.len() as i64 {
        return Err("requested frames are outside the recording".into());
    }
    if args[0].starts_with("gate") {
        let indices = args[4].split(',').map(str::parse::<usize>).collect::<Result<Vec<_>, _>>()?;
        if indices.iter().any(|&i| i >= prepared.calibration.subject.model.vertices.len()) {
            return Err("vertex index is outside the atlas".into());
        }
        gate(&prepared, first, &indices);
    } else {
        motion(&prepared, first, last);
    }
    Ok(())
}
