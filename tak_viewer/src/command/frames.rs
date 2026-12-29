//! Stream fitted display numbers and dashed graph comparisons without painting.
pub const OUTPUT_PATH: tak_core::cli_args::OutputPath = tak_core::cli_args::OutputPath {
    flag: "--out", optional: false, replace: false,
};

use crate::{anatomy::panel::Catalog, model::views::overlay_mismatch, storage::workspace::literal_path};
use serde_json::{json, Value};
use std::{fs::File, io::{self, BufWriter, Write}, path::PathBuf};
use tak_core::{
    anatomy::{take, Layer, Model}, biomech::static_find, cli_args::{self, CommandError, ValuePolicy},
    cli_json::Version, comment_command::check_output, geom::distance_mm,
    tak::{self, Take}, takm, view_data::{same_name, ViewData},
};

pub(crate) const USAGE: &str = "tak_viewer --body-numbers FILE [--static STATIC] [--skeleton NAME] --out body.jsonl [--dry-run]
tak_viewer --overlay-numbers FILE --overlay OTHER --out distances.jsonl [--dry-run]";

struct Options<'a> {
    file: &'a str,
    other: Option<&'a str>,
    skeleton: Option<&'a str>,
    output: PathBuf,
    dry: bool,
}

#[cfg(test)]
pub(super) fn validate_args(args: &[String], body: bool) -> Result<(), String> {
    parse(args, body).map(|_| ())
}

fn parse(args: &[String], body: bool) -> Result<Options<'_>, String> {
    let mut args = args.iter().map(String::as_str).peekable();
    let file = cli_args::next_value(&mut args, "FILE", ValuePolicy::NonEmpty)?;
    let (mut other, mut skeleton, mut output, mut dry) = (None, None, None, false);
    while let Some(flag) = args.next() {
        let mut value = || cli_args::next_value(&mut args, flag, ValuePolicy::NonEmpty);
        match flag {
            "--static" if body && other.is_none() => other = Some(value()?),
            "--overlay" if !body && other.is_none() => other = Some(value()?),
            "--skeleton" if body && skeleton.is_none() => skeleton = Some(value()?),
            key if key == OUTPUT_PATH.flag && output.is_none() => output = Some(literal_path(value()?)),
            "--dry-run" if !dry => dry = true,
            _ => return Err(format!("옵션을 확인해 주세요. ({flag})")),
        }
    }
    if !body && other.is_none() { return Err("--overlay 파일이 필요해요.".into()); }
    let path = output.ok_or("--out 파일이 필요해요.")?;
    if path.is_symlink() || path.try_exists().map_err(|e| e.to_string())? {
        return Err(format!("새 파일 이름을 골라 주세요. ({})", path.display()));
    }
    Ok(Options { file, other, skeleton, output: check_output(&path)?, dry })
}

fn read(name: &str) -> Result<Take, CommandError> {
    let path = literal_path(name);
    if !tak::is_take_path(&path) && !takm::is_takm_path(&path) {
        return Err(CommandError::Argument(format!("TAK 또는 TAKM 파일을 골라 주세요. ({name})")));
    }
    tak::fast_read::read_take_fast(&path, false).map(|f| f.take)
        .map_err(|e| CommandError::Failure(format!("{name}: {e}")))
}

fn write_rows(o: &Options, frames: usize, mut row: impl FnMut(usize) -> Value) -> Result<(), CommandError> {
    if o.dry { return Ok(()); }
    let write = || -> io::Result<()> {
        let mut out = BufWriter::new(File::create_new(&o.output)?);
        for i in 0..frames {
            serde_json::to_writer(&mut out, &row(i))?;
            out.write_all(b"\n")?;
        }
        out.flush()
    };
    let mut write = write;
    write().map_err(|e| CommandError::Failure(format!("{}: {e}", o.output.display())))
}

// Catalog rows are parent-first. Atlas keys distinguish identically named groups and muscles.
fn stretch_keys(catalog: &Catalog, model: &Model) -> Vec<(usize, Value)> {
    let mut ids = vec![String::new(); catalog.rows.len()];
    catalog.rows.iter().enumerate().filter_map(|(i, row)| {
        let muscle = row.sides.iter().flatten().map(|&k| &model.structures[k])
            .filter(|s| s.layer == Layer::Muscles).min_by_key(|s| &s.id)?;
        let parent = catalog.parent(i);
        let (kind, id) = match parent {
            None => ("group", format!("region/{}", row.name)),
            Some(p) if catalog.parent(p).is_none() => ("group", format!("{}/{}", ids[p], muscle.group)),
            Some(_) => ("muscle", format!("muscle/{}", muscle.id)),
        };
        ids[i] = id;
        Some((i, json!({"name":row.name, "kind":kind, "id":ids[i], "parent":parent.map(|p| &ids[p])})))
    }).collect()
}

fn missing_pose(sample: &tak_core::anatomy::fit::Sample) -> bool {
    sample.markers.is_empty()
}

#[test]
fn body_frame_needs_recorded_markers() {
    let mut sample = tak_core::anatomy::fit::Sample::default();
    assert!(missing_pose(&sample));
    sample.markers.insert("A".into(), [0.; 3]);
    assert!(!missing_pose(&sample));
}

fn body_rows(o: &Options, source: Take) -> Result<(), CommandError> {
    let path = o.other.map(literal_path);
    if let Some(path) = path.as_deref() {
        if let Some(difference) = static_find::manual_difference(&source, path) {
            eprintln!("{difference}");
        }
    }
    let p = take::prepare(&source, path.as_deref(), o.skeleton, None, || false).map_err(CommandError::Failure)?;
    let subject = &p.calibration.subject;
    let catalog = Catalog::new(&subject.model);
    let keys = stretch_keys(&catalog, &subject.model);
    write_rows(o, p.frames.len(), |i| {
        let mut row = json!(Version::new(1));
        row["frame"] = json!(p.first + i as i64);
        row["joints"] = Value::Null;
        row["stretch_percent"] = Value::Null;
        let sample = &p.frames[i];
        if missing_pose(sample) {
            return row;
        }
        let fit = subject.pose(sample);
        row["joints"] = Value::Array(subject.model.joints.iter().enumerate().map(|(j, joint)| {
            let visible = fit.pose.visible[j];
            json!({"name":joint.name, "position_m":visible.then(|| fit.places[j]),
                "turn":visible.then(|| fit.turns[j]), "matrix":visible.then(|| fit.pose.matrices[j])})
        }).collect());
        let values = catalog.values(&fit.stretch_percent);
        row["stretch_percent"] = Value::Array(keys.iter().map(|(k, key)| {
            let mut entry = key.clone();
            let [left, right] = values[*k];
            entry["left"] = json!(left);
            entry["right"] = json!(right);
            entry
        }).collect());
        row
    })
}

fn distinct_files(first: &str, second: &str) -> Result<(), CommandError> {
    let path = literal_path(second);
    if tak_core::take_paths::same_target(&literal_path(first), &path) {
        let name = crate::storage::file_ops::name_of(&path);
        return Err(CommandError::Argument(format!("얹을 수 없어요: {name}은(는) 이 화면에 열린 파일이에요.")));
    }
    Ok(())
}

#[derive(Default, serde::Serialize)]
struct Missing {
    first_only: u64,
    second_only: u64,
    both: u64,
}

impl Missing {
    fn count(&mut self, first: bool, second: bool) {
        match (first, second) {
            (true, false) => self.first_only += 1,
            (false, true) => self.second_only += 1,
            (true, true) => self.both += 1,
            (false, false) => {}
        }
    }
}

fn overlay_rows(o: &Options, source: Take, name: &str, report: &mut Value) -> Result<(), CommandError> {
    distinct_files(o.file, name)?;
    let a = ViewData::build(source);
    let b = ViewData::build(read(name)?);
    if let Some(reason) = overlay_mismatch(&a, &b) { return Err(CommandError::Argument(reason)); }
    let pairs: Vec<_> = (0..a.markers.len()).filter_map(|i| Some((i, same_name(&a, i, &b)?))).collect();
    report["markers"] = json!(pairs.len());
    let mut missing = Missing::default();
    write_rows(o, a.take.frame_count(), |offset| {
        let frame = a.start_frame + offset as i64;
        let other = b.start_frame + offset as i64;
        let mut row = json!(Version::new(1));
        row["frame"] = json!(frame);
        row["other_frame"] = json!(other);
        row["pairs"] = Value::Array(pairs.iter().map(|&(i, j)| {
            let x = a.markers[i].position(frame).filter(|v| v.is_finite());
            let y = b.markers[j].position(other).filter(|v| v.is_finite());
            missing.count(x.is_none(), y.is_none());
            json!({"name":a.markers[i].name, "index":i, "other_index":j,
                "missing":x.is_none(), "other_missing":y.is_none(),
                "distance_mm":x.zip(y).and_then(|(x,y)| distance_mm(x,y))})
        }).collect());
        row
    })?;
    if !o.dry {
        report["missing"] = json!(missing);
    }
    Ok(())
}

pub(crate) fn run(args: &[String], body: bool) -> i32 {
    cli_args::run_with_help(args, USAGE, || {
        let o = parse(args, body).map_err(CommandError::Argument)?;
        let source = read(o.file)?;
        let mut report = json!(Version::new(1));
        report["frames"] = json!(source.frame_count());
        report["output"] = json!(o.output);
        report["dry_run"] = json!(o.dry);
        if body { body_rows(&o, source)?; }
        else { overlay_rows(&o, source, o.other.unwrap(), &mut report)?; }
        println!("{report}");
        Ok(0)
    })
}

#[test]
fn distinct_deep_hip_rotator_rows() {
    let model = Model::bundled().unwrap();
    let entries = stretch_keys(&Catalog::new(&model), &model);
    let ids: std::collections::HashSet<_> = entries.iter().map(|(_, r)| r["id"].as_str().unwrap()).collect();
    assert_eq!(ids.len(), entries.len());
    for (_, r) in &entries {
        if let Some(parent) = r["parent"].as_str() { assert!(ids.contains(parent)); }
    }
    let find = |kind: &str| entries.iter().find(|(_, r)|
        r["name"] == "Deep hip rotators" && r["kind"] == kind).unwrap();
    let (_, group) = find("group");
    let (_, muscle) = find("muscle");
    assert_eq!(muscle["parent"], group["id"]);
}

#[test]
fn overlay_rejects_self_and_alias_before_creating_output() {
    let dir = tak_core::test_support::TempDir::new("overlay_identity");
    let file = dir.join("base.takm");
    takm::write(&mut File::create(&file).unwrap(), &tak_core::sample_tak::sample_tak(),
        "sample.tak", "2026-12-27").unwrap();
    let name = file.to_str().unwrap();
    let o = Options { file:name, other:Some(name), skeleton:None, output:dir.join("out.jsonl"), dry:false };
    for alias in [file.clone(), dir.join(".").join("base.takm")] {
        let err = overlay_rows(&o, read(name).unwrap(), alias.to_str().unwrap(), &mut Value::Null).unwrap_err();
        assert!(matches!(err, CommandError::Argument(s) if s == "얹을 수 없어요: base.takm은(는) 이 화면에 열린 파일이에요."));
        assert!(!o.output.exists());
    }
    #[cfg(unix)]
    {
        let alias = dir.join("link.takm");
        std::os::unix::fs::symlink(&file, &alias).unwrap();
        assert!(matches!(distinct_files(name, alias.to_str().unwrap()), Err(CommandError::Argument(_))));
    }
}

#[test]
fn missing_counts_are_exclusive() {
    let mut counts = Missing::default();
    for a in [true, false] {
        for b in [true, false] { counts.count(a, b); }
    }
    assert_eq!(json!(counts), json!({"first_only":1, "second_only":1, "both":1}));
}

#[test]
fn no_crossed_or_missing_options() {
    for (body, line) in [(true, "a --overlay b"), (false, "a --static b"),
        (false, "a --out x"), (true, "a --out x --out y"), (true, "a --out copy.takm")] {
        let args: Vec<_> = line.split_whitespace().map(str::to_owned).collect();
        assert!(parse(&args, body).is_err());
    }
}
