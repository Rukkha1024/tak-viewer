//! Export fitted joints, display pose matrices and rest vertices for an external gate.
//! Invoke with an output folder followed by numeric marker inputs, one JSON argument per static.
use flate2::{write::GzEncoder, Compression};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    env,
    error::Error,
    fs::{self, File},
    io::{BufWriter, Write},
    path::{Path, PathBuf},
    time::Instant,
};
use tak_core::anatomy::{
    fit::{Fitted, Sample, Subject},
    gap, Model,
};

type Markers = BTreeMap<String, [f64; 3]>;

#[derive(Deserialize)]
struct Group {
    mass_kg: Option<f64>,
    standing: Markers,
    motion: Vec<Motion>,
    #[serde(default)]
    exchanges: Vec<Exchange>,
}

#[derive(Deserialize)]
struct Exchange {
    motion: usize,
    name: String,
    control: Vec<[String; 2]>,
    swaps: Vec<[String; 2]>,
}

#[derive(Deserialize)]
struct Motion {
    current: Markers,
    previous: Markers,
}

fn sample(markers: Markers) -> Sample {
    Sample { markers }
}

fn calibrated(standing: &Markers, mass_kg: Option<f64>) -> Result<Subject, String> {
    Subject::new(Model::bundled()?, sample(standing.clone()), mass_kg, false)
}

fn frame(fit: &Fitted, ms: f64) -> Value {
    json!({
        "places": fit.places,
        "turns": fit.turns,
        "matrices": fit.pose.matrices,
        "visible": fit.pose.visible,
        "ms": ms,
    })
}

fn measured(fit: impl FnOnce() -> Fitted) -> (Fitted, f64) {
    let start = Instant::now();
    let fitted = fit();
    (fitted, start.elapsed().as_secs_f64() * 1_000.)
}

fn points_mm(a: [f64; 3], b: [f64; 3]) -> f64 {
    1000. * a.into_iter().zip(b).map(|(a, b)| (a - b).powi(2)).sum::<f64>().sqrt()
}

fn replace_markers(markers: &mut Markers, pairs: &[[String; 2]]) -> Result<(), &'static str> {
    for [a, b] in pairs {
        let pa = *markers.get(a).ok_or("missing exchange marker")?;
        let pb = *markers.get(b).ok_or("missing exchange marker")?;
        markers.insert(a.clone(), pb);
        markers.insert(b.clone(), pa);
    }
    Ok(())
}

fn exchange(
    subject: &Subject, surface: &gap::Surface, motion: &Motion, exchange: &Exchange,
) -> Result<Value, Box<dyn Error>> {
    let mut control = motion.current.clone();
    replace_markers(&mut control, &exchange.control)?;
    let mut swapped = control.clone();
    replace_markers(&mut swapped, &exchange.swaps)?;
    let before = subject.pose(&sample(control.clone()));
    let after = subject.pose(&sample(swapped.clone()));
    let joint_mm = before.places.iter().zip(&after.places)
        .map(|(&a, &b)| points_mm(a, b)).fold(0_f64, f64::max);
    let turn_deg = before.pose.matrices.iter().zip(&after.pose.matrices).map(|(a, b)| {
        let trace: f64 = (0..3).flat_map(|i| (0..3).map(move |j| f64::from(a[i][j]) * f64::from(b[i][j]))).sum();
        ((trace - 1.) / 2.).clamp(-1., 1.).acos().to_degrees()
    }).fold(0_f64, f64::max);
    let marker_gaps = |fit: &Fitted, markers: &Markers| {
        surface.lines(&subject.model, &fit.pose, markers, subject.body_scale()).into_iter()
            .filter(|line| exchange.swaps.iter().flatten().any(|name| name == &line.name))
            .map(|line| json!({
                "marker": line.name,
                "surface_mm": points_mm(line.marker, line.surface),
                "amber_mm": points_mm(line.marker, line.usual_end),
            })).collect::<Vec<_>>()
    };
    let chest_segments = if exchange.name == "chest" {
        surface.lines(&subject.model, &after.pose, &swapped, subject.body_scale()).into_iter()
            .filter(|line| matches!(line.name.as_str(), "C7" | "CLAV"))
            .map(|line| json!({
                "name": line.name,
                "marker": line.marker,
                "surface": line.surface,
                "usual_end": line.usual_end,
            })).collect()
    } else {
        Vec::<Value>::new()
    };
    Ok(json!({
        "name": exchange.name,
        "joint_mm": joint_mm,
        "turn_deg": turn_deg,
        "control_lines": marker_gaps(&before, &control),
        "exchange_lines": marker_gaps(&after, &swapped),
        "chest_segments": chest_segments,
    }))
}

fn run_group(out: &Path, number: usize, group: Group) -> Result<(), Box<dyn Error>> {
    let start = Instant::now();
    let subject = calibrated(&group.standing, group.mass_kg)?;
    let calibration_ms = start.elapsed().as_secs_f64() * 1_000.;
    let reopened = calibrated(&group.standing, group.mass_kg)?;
    let mut exchanges = Vec::new();
    if !group.exchanges.is_empty() {
        let surface = gap::Surface::new(&subject.model, subject.lower_only);
        for check in &group.exchanges {
            let motion = group.motion.get(check.motion).ok_or("missing exchange frame")?;
            exchanges.push(exchange(&subject, &surface, motion, check)?);
        }
    }
    let rest_reproduced = subject.model.vertices.len() == reopened.model.vertices.len()
        && subject
            .model
            .vertices
            .iter()
            .zip(&reopened.model.vertices)
            .all(|(a, b)| a.position == b.position && a.normal == b.normal);

    let compressed = File::create(out.join(format!("group_{number}.f32.gz")))?;
    let mut vertices = GzEncoder::new(BufWriter::new(compressed), Compression::fast());
    for vertex in &subject.model.vertices {
        for value in vertex.position {
            vertices.write_all(&value.to_le_bytes())?;
        }
    }
    vertices.finish()?.flush()?;

    let mut frames = Vec::with_capacity(group.motion.len() + 1);
    frames.push(json!({
        "standing": frame(subject.standing_pose(), 0.),
        "reopened": frame(reopened.standing_pose(), 0.),
    }));
    for motion in group.motion {
        let frame_sample = sample(motion.current);
        let (seek, seek_ms) = measured(|| subject.pose(&frame_sample));
        // The gate wants the same pose again after the frame before it.
        subject.pose(&sample(motion.previous));
        let (playback, playback_ms) = measured(|| subject.pose(&frame_sample));
        let (open_fit, reopen_ms) = measured(|| reopened.pose(&frame_sample));
        frames.push(json!({
            "seek": frame(&seek, seek_ms),
            "playback": frame(&playback, playback_ms),
            "reopened": frame(&open_fit, reopen_ms),
        }));
    }
    write_json(
        &out.join(format!("group_{number}.json")),
        &json!({
            "calibration_ms": calibration_ms,
            "rest_reproduced": rest_reproduced,
            "frames": frames,
            "exchanges": exchanges,
        }),
    )?;
    Ok(())
}

fn write_json(path: &Path, value: &Value) -> Result<(), Box<dyn Error>> {
    let mut writer = BufWriter::new(File::create(path)?);
    serde_json::to_writer(&mut writer, value)?;
    writer.flush()?;
    Ok(())
}

fn main() -> Result<(), Box<dyn Error>> {
    let mut args = env::args().skip(1);
    let out = args
        .next()
        .map(PathBuf::from)
        .ok_or("missing gate output folder")?;
    let groups: Vec<Group> = args
        .map(|data| serde_json::from_str(&data))
        .collect::<Result<_, _>>()?;
    if groups.is_empty() {
        return Err("missing neutral gate inputs".into());
    }
    fs::create_dir_all(&out)?;
    let atlas = Model::bundled()?;
    write_json(
        &out.join("index.json"),
        &json!({
            "joints": atlas.joints.iter().map(|joint| &joint.name).collect::<Vec<_>>(),
            "vertices": atlas.vertices.len(),
            "groups": groups.len(),
        }),
    )?;
    drop(atlas);
    for (index, group) in groups.into_iter().enumerate() {
        run_group(&out, index + 1, group)?;
    }
    Ok(())
}
