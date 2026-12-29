//! Numeric counterpart of the two anatomy overlays. No window or preference access.
pub const OUTPUT_PATH: tak_core::cli_args::OutputPath = tak_core::cli_args::OutputPath {
    flag: "--out", optional: false, replace: false,
};

use crate::anatomy::driver;
use crate::model::activity::{self, reader, JOINTS};
use crate::storage::workspace::literal_path;
use serde_json::{json, Value};
use std::{fs::File, io::{BufWriter, Write}, path::PathBuf};
use tak_core::{biomech::{display_angles, static_find},
    cli_args::{self, CommandError, CommandError::{Argument, Failure}, ValuePolicy},
    cli_json::Version, comment_command::check_output, tak::{self, fast_read}, takm, view_data::ViewData};

pub const USAGE: &str = "tak_viewer --activity-numbers FILE [--static STATIC] [--skeleton NAME_OR_UID] [--joint-bar-scale auto|100|200|400|800|1600] [--emg-map MAP] --out OUT.jsonl";

struct Options {
    file: PathBuf,
    still: Option<PathBuf>,
    skeleton: Option<String>,
    bindings: Option<Vec<reader::Explicit>>,
    scale: u16,
    output: PathBuf,
}

#[cfg(test)]
pub(super) fn validate_args(args: &[String]) -> Result<(), String> {
    parse(args).map(|_| ())
}

fn parse(args: &[String]) -> Result<Options, String> {
    let mut args = args.iter().map(String::as_str).peekable();
    let file = literal_path(cli_args::next_value(&mut args, "FILE", ValuePolicy::NonEmpty)?);
    if !tak::is_take_path(&file) && !takm::is_takm_path(&file) {
        return Err("TAK 또는 TAKM 파일을 골라 주세요.".into());
    }
    let (mut still, mut skeleton, mut bindings, mut output) = (None, None, None, None);
    let mut scale = None;
    while let Some(flag) = args.next() {
        let value = cli_args::next_value(&mut args, flag, ValuePolicy::NonEmpty)?;
        match flag {
            "--static" if still.is_none() => still = Some(literal_path(value)),
            "--skeleton" if skeleton.is_none() => skeleton = Some(value.to_owned()),
            "--emg-map" if bindings.is_none() => bindings = Some(reader::read_map(value)?),
            "--joint-bar-scale" if scale.is_none() => scale = Some(driver::parse_scale(value)?),
            key if key == OUTPUT_PATH.flag && output.is_none() => output = Some(literal_path(value)),
            _ => return Err(format!("옵션을 확인해 주세요. ({flag})")),
        }
    }
    let path = output.ok_or("--out 파일이 필요해요.")?;
    if path.is_symlink() || path.try_exists().map_err(|e| e.to_string())? {
        return Err("새 파일 이름을 골라 주세요.".into());
    }
    Ok(Options { file, still, skeleton, bindings, scale: scale.unwrap_or(800), output: check_output(&path)? })
}

fn execute(options: Options) -> Result<i32, CommandError> {
    let fast = fast_read::read_take_fast(&options.file, false).map_err(|e| Failure(e.to_string()))?;
    let plates = fast.analog.as_ref().and_then(|job| job.plate_devices()).map(<[usize]>::to_vec);
    let mut data = ViewData::build_with_plate_devices(fast.take, plates);
    let table = reader::resolve(&data, &Default::default(), options.bindings.as_deref()).map_err(Argument)?;
    if !table.is_empty() {
        if let Some(job) = fast.analog {
            let (analog, warning) = job.run().map_err(|e| Failure(e.to_string()))?;
            if let Some(warning) = warning { return Err(Failure(warning)); }
            data.attach_analog(analog, None);
        }
    }
    let selected = options.skeleton.as_deref().map(|name| activity::skeleton(&data.take, name)).transpose().map_err(Argument)?;
    let path = static_find::resolve_for_take(&data.take, options.still.as_deref(), false).map_err(|e| Failure(e.to_string()))?;
    let manual = options.still.is_some();
    if manual {
        if let Some(difference) = static_find::manual_difference(&data.take, &path) {
            eprintln!("{difference}");
        }
    } else if let (Some(motion), Some(still)) = (static_find::session_key(&data.take.path), static_find::session_key(&path)) {
        if motion != still { return Err(Failure("같은 사람의 같은 날 정적 촬영을 골라 주세요.".into())); }
    }
    let still = fast_read::read_take_fast(&path, false).map_err(|e| Failure(e.to_string()))?.take;
    if !manual {
        static_find::validate_capture_days(&data.take, &still).map_err(|e| Failure(e.to_string()))?;
    }
    let reason = |e| Failure(crate::model::body::angles::Reason::Angles(e).text().to_owned());
    let calibration = display_angles::calibrate(&data.take, selected, data.unit_scale, &still, manual).map_err(reason)?;
    let (_, speeds) = display_angles::display_angles_with_speeds(&data.take, selected, data.unit_scale, &calibration, &|| false)
        .ok_or_else(|| Failure("계산이 중단됐어요.".into()))?.map_err(reason)?;
    let step = if options.scale == 0 { speeds.auto_step() } else { options.scale };
    let choice = driver::scale_name(options.scale);
    let mut traces = Vec::new();
    for (channel, row) in &table {
        let trace = reader::calculate(&data, *channel, &|| false).map_err(Failure)?;
        traces.push((&row.assignment.structure_id, trace));
    }
    let file = File::create_new(&options.output).map_err(|e| Failure(e.to_string()))?;
    let mut out = BufWriter::new(file);
    for frame in data.start_frame..=data.end_frame {
        let mut row = json!(Version::new(1));
        row["frame"] = json!(frame);
        row["jointBarScale"] = json!(choice);
        row["jointBarStep"] = json!(step);
        row["turnSpeed"] = json!({});
        for (joint, value) in JOINTS.iter().zip(speeds.at(frame)) { row["turnSpeed"][*joint] = json!(value); }
        row["emgOfMaxSmooth"] = json!({});
        if frame == data.start_frame {
            row["devices"] = json!(data.devices.iter().enumerate().filter_map(|(i, _)|
                activity::DeviceSignature::of(&data, i).map(|d| json!({"device":i, "signature":d}))).collect::<Vec<_>>());
            row["fileMaxSmooth"] = json!({});
            row["peakFrame"] = json!({});
        }
        for (id, trace) in &traces {
            if frame == data.start_frame {
                row["fileMaxSmooth"][id.as_str()] = json!(trace.file_max);
                row["peakFrame"][id.as_str()] = json!(trace.peak_frame);
            }
            row["emgOfMaxSmooth"][id.as_str()] = match trace.at(frame) {
                activity::Strength::Value(r) => json!(r),
                _ => Value::Null,
            };
        }
        serde_json::to_writer(&mut out, &row).map_err(|e| Failure(e.to_string()))?;
        out.write_all(b"\n").map_err(|e| Failure(e.to_string()))?;
    }
    out.flush().map_err(|e| Failure(e.to_string()))?;
    Ok(0)
}

pub fn run(args: &[String]) -> i32 {
    cli_args::run_with_help(args, USAGE, || execute(parse(args).map_err(Argument)?))
}

#[test]
fn pictures_and_activity_accept_the_same_scale_values_once() {
    let parse_picture = |values: &[&str]| {
        let mut args = vec!["viewer".into(), "--screenshot".into(), "out.png".into()];
        args.extend(values.iter().copied().map(String::from));
        driver::parse_args(&mut args, false)?;
        assert_eq!(args, ["viewer", "--screenshot", "out.png"]);
        Ok::<_, String>(())
    };
    for (name, step) in [("auto", 0), ("100", 100), ("200", 200), ("400", 400), ("800", 800), ("1600", 1600)] {
        assert_eq!(driver::parse_scale(name), Ok(step));
        parse_picture(&["--joint-bar-scale", name, "--joint-bars"]).unwrap();
    }
    for values in [&["--joint-bar-scale"][..], &["--joint-bar-scale", "0"], &["--joint-bar-scale", "300"],
                   &["--joint-bar-scale", "auto", "--joint-bar-scale", "800"]] {
        assert!(parse_picture(values).is_err());
        let mut numbers = vec!["synthetic.takm".to_owned()];
        numbers.extend(values.iter().copied().map(String::from));
        numbers.extend(["--out", "out.jsonl"].map(String::from));
        assert!(parse(&numbers).is_err());
    }
}

#[test]
fn activity_explicit_map_has_unique_muscle_ids_and_no_implicit_defaults() {
    let map: Vec<reader::Explicit> = serde_json::from_str(include_str!("../../tests/activity-map.json")).unwrap();
    let mut ids = std::collections::HashSet::new();
    let mut inputs = std::collections::HashSet::new();
    for d in map {
        for a in d.assignments {
            activity::targets::lookup(&a.structure_id).unwrap();
            assert!(ids.insert(a.structure_id));
            assert!(inputs.insert((d.device, a.channel)));
        }
    }
    assert_eq!(ids.len(), 16);
    assert!(activity::targets::lookup("invalid").is_err());
    assert!(activity::targets::lookup("erector_spinae_cervical").is_err());
    let mut args = vec!["viewer".into(), "--headless".into(), "--emg-colors".into()];
    assert!(crate::anatomy::driver::take_args(&mut args).is_err());
}

/// Before any file opens, so there is no picture without the wanted parts.
#[test]
fn an_unknown_part_ends_the_command() {
    for option in ["--anatomy-pick", "--anatomy-hide"] {
        let mut args = ["viewer", "--headless", "--anatomy", option, "gluteus_maximus_r,no_such_part"].map(String::from).to_vec();
        let error = crate::anatomy::driver::take_args(&mut args).unwrap_err();
        assert!(error.ends_with(&format!("{option} no_such_part")), "{error}");
    }
}
