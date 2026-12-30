//! One JSON object per frame. Keep only one output row after reading the take.
use std::io::{self, Write};
use std::path::PathBuf;

use serde_json::json;

mod select;
use crate::cli_args::{self, CommandError, CommandError::*, ValuePolicy};
use crate::geom::{angle_at, distance_mm, Vec3};
use crate::summary::COORDINATE_UNITS;
use crate::tak::{self, MarkerKind, Take};
use crate::numbers_plates::Plates;
use crate::view_data::{capture_xyz_mm, counts_for_occlusion, detect_unit_scale, selected_gaps, ViewData};

pub const USAGE: &str = "tak_viewer --numbers FILE [--markers A,B] [--frames a:b] [--distance A,B] [--angle A,B,C] [--gap-from N] [--display-com [--skeleton NAME|UID]] [--combine N[,N] [--minimum-force N]]";

#[derive(Default, Debug)]
struct Options {
    names: Option<String>,
    frames: Option<(i64, i64)>,
    distance: Option<String>,
    angle: Option<String>,
    skeleton: Option<String>,
    cursor: Option<i64>,
    com: bool,
    /// Force plates added up. One number = that plate alone.
    combine: Option<Vec<u32>>,
    minimum_force: Option<f32>,
}

pub fn validate_args(args: &[String]) -> Result<(), String> {
    parse(args).map(|_| ()).map_err(|e| format!("{e:?}"))
}

fn parse(args: &[String]) -> Result<(&str, Options), String> {
    let mut args = args.iter().map(String::as_str).peekable();
    let file = cli_args::next_value(&mut args, "--numbers", ValuePolicy::NonEmpty)?;
    let mut o = Options::default();
    while let Some(flag) = args.next() {
        let mut value = || cli_args::next_value(&mut args, flag, ValuePolicy::NonEmpty);
        let frame = |s: &str| s.parse::<i64>().map_err(|_| format!("프레임 번호를 확인해 주세요. ({s})"));
        match flag {
            "--markers" if o.names.is_none() => o.names = Some(value()?.into()),
            "--skeleton" if o.skeleton.is_none() => o.skeleton = Some(value()?.into()),
            "--frames" if o.frames.is_none() => {
                let text = value()?;
                let (a, b) = text.split_once(':').unwrap_or((text, text));
                o.frames = Some((frame(a)?, frame(b)?));
            }
            "--gap-from" if o.cursor.is_none() => o.cursor = Some(frame(value()?)?),
            "--display-com" if !o.com => o.com = true,
            "--combine" if o.combine.is_none() => {
                let text = value()?;
                o.combine = Some(cli_args::plate_numbers(text).ok_or_else(|| format!("서로 다른 힘판 번호를 쉼표로 나눠 써 주세요. ({text})"))?);
            }
            "--minimum-force" if o.minimum_force.is_none() => {
                let text = value()?;
                let force = text.parse().ok().filter(|v: &f32| v.is_finite() && *v >= 0.0);
                o.minimum_force = Some(force.ok_or_else(|| format!("0 이상의 숫자를 써 주세요. ({text})"))?);
            }
            "--distance" if o.distance.is_none() => o.distance = Some(value()?.into()),
            "--angle" if o.angle.is_none() => o.angle = Some(value()?.into()),
            _ => return Err(format!("알 수 없거나 중복된 옵션이에요. ({flag})")),
        }
    }
    if o.skeleton.is_some() && !o.com {
        return Err("--skeleton은 --display-com과 함께 써 주세요.".into());
    }
    if o.minimum_force.is_some() && o.combine.is_none() {
        return Err("--minimum-force는 --combine과 함께 써 주세요.".into());
    }
    for (flag, names, n) in [("--distance", &o.distance, 2), ("--angle", &o.angle, 3)] {
        if let Some(text) = names {
            if text.split(',').count() != n {
                return Err(format!("{flag} 뒤에 이름 {n}개를 써 주세요. ({text})"));
            }
        }
    }
    Ok((file, o))
}

fn export(take: &Take, o: &Options, plates: Option<&Plates>, mut out: impl Write) -> Result<i32, CommandError> {
    let bounds = (take.start_frame, take.end_frame);
    let (first, last) = o.frames.or_else(|| o.cursor.map(|f| (f, f))).unwrap_or(bounds);
    for f in [first, last].into_iter().chain(o.cursor) {
        if !(bounds.0..=bounds.1).contains(&f) {
            return Err(Argument(format!("파일 범위를 벗어난 프레임이에요. ({f}) {}~{} 안에서 골라 주세요.", bounds.0, bounds.1)));
        }
    }
    if first > last {
        return Err(Argument(format!("프레임 순서를 확인해 주세요. ({first}:{last})")));
    }
    let tracks = &take.trajectories;
    let distance = select::indices(take, o.distance.as_deref(), Some(2))?;
    let angle = select::indices(take, o.angle.as_deref(), Some(3))?;
    let selected = select::indices(take, o.names.as_deref(), None)?;
    let template = tracks.iter().any(|t| t.kind == MarkerKind::Template);
    let counted: Vec<_> = (0..tracks.len()).filter(|&i| counts_for_occlusion(tracks[i].kind, template)).collect();
    let gaps = o.cursor.map(|f| (f, selected_gaps(take, &selected, f)));
    let scale = detect_unit_scale(take);
    let series = if o.com {
        Some(crate::numbers_com::prepare(take, scale, o.skeleton.as_deref())?)
    } else { None };
    let failure = |e: io::Error| Failure(format!("결과를 쓰지 못했어요. ({e})"));
    for frame in first..=last {
        let mut row = json!(crate::cli_json::Version::new(1));
        row["frame"] = json!(frame);
        row["coordinate_units"] = json!(COORDINATE_UNITS);
        let samples: Vec<_> = tracks.iter().map(|t| {
            let Some(xyz) = crate::summary::recorded_xyz(t, frame, scale) else {
                return ("absent", None);
            };
            if xyz.iter().all(|v| (v * 1000.0).is_finite()) {
                ("valid", Some(xyz))
            } else {
                ("invalid", None)
            }
        }).collect();
        row["markers"] = serde_json::Value::Array(selected.iter().map(|&i| {
            let t = &tracks[i];
            let (status, xyz) = samples[i];
            json!({"name": t.name, "kind": t.kind.as_str(), "uid_hex": tak::uid_hex(&t.uid),
                   "sample_status": status, "xyz_mm": xyz.map(capture_xyz_mm)})
        }).collect());
        let missing: Vec<_> = counted.iter().copied().filter(|&i| samples[i].1.is_none())
            .map(|i| &tracks[i].name).collect();
        row["missing_count"] = json!(missing.len());
        row["missing"] = json!(missing);
        let point = |i: usize| samples[i].1.map(Vec3::from_arr);
        if let &[a, b] = distance.as_slice() {
            row["distance_mm"] = json!(point(a).zip(point(b)).and_then(|(x,y)| distance_mm(x,y)));
        }
        if let &[a, b, c] = angle.as_slice() {
            let angle = point(a).zip(point(b)).zip(point(c)).and_then(|((x,y),z)| angle_at(x,y,z));
            row["angle_deg"] = json!(angle);
        }
        if let Some((cursor, [prev, next])) = gaps {
            row["gap_from"] = json!(cursor);
            row["previous_gap"] = json!(prev);
            row["next_gap"] = json!(next);
        }
        if let Some(s) = &series {
            s.write_row(frame, &mut row);
        }
        if let Some(plates) = plates { plates.write_row(frame, &mut row); }
        serde_json::to_writer(&mut out, &row).map_err(|e| failure(e.into()))?;
        out.write_all(b"\n").map_err(failure)?;
    }
    out.flush().map_err(failure)?;
    Ok(0)
}

pub fn run(args: &[String], resolve: fn(&str) -> PathBuf) -> i32 {
    cli_args::run_with_help(args, USAGE, || {
        let (file, options) = parse(args).map_err(Argument)?;
        let path = resolve(file);
        if !tak::is_take_path(&path) && !crate::takm::is_takm_path(&path) && !crate::c3d::command::is_c3d(&path) {
            return Err(Argument(format!(".tak, .takm 또는 .c3d 파일을 지정해 주세요. ({file})")));
        }
        let unread = |e: tak::TakError| Failure(format!("파일을 읽지 못했어요. ({file}, {e})"));
        // Force plate samples come with the full read only.
        let (take, plates) = if let Some(numbers) = &options.combine {
            let data = ViewData::build(tak::read_take(&path).map_err(unread)?);
            let plates = crate::numbers_plates::prepare(&data, numbers, options.minimum_force)?;
            (data.take, Some(plates))
        } else {
            (tak::fast_read::read_take_fast(&path, false).map_err(unread)?.take, None)
        };
        export(&take, &options, plates.as_ref(), io::BufWriter::new(io::stdout().lock()))
    })
}

#[cfg(test)]
mod com_tests;
#[cfg(test)]
mod plate_tests;
#[cfg(test)]
mod selector_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn c3d_frame_numbers_match_the_summary_input() {
        let dir = crate::test_support::TempDir::new("c3d_numbers");
        let seed = dir.join("seed.bin");
        std::fs::write(&seed, crate::sample_tak::sample_tak_for_label_walk()).unwrap();
        let path = dir.join("walk.c3d");
        crate::c3d::Source::read(&seed).unwrap()
            .save(&Default::default(), &path, crate::c3d::Taken::Refuse).unwrap();
        let take = tak::fast_read::read_take_fast(&path, false).unwrap().take;
        let mut out = Vec::new();
        export(&take, &Options { frames: Some((0, 0)), ..Default::default() }, None, &mut out).unwrap();
        let row: serde_json::Value = serde_json::from_slice(&out).unwrap();
        assert_eq!(row["frame"], 0);
        assert_eq!(row["markers"].as_array().unwrap().len(), take.trajectories.len());
        assert_eq!(crate::summary::read_summary(&path, &Default::default()).unwrap().file.kind, "c3d");
    }

    #[test]
    fn invalid_sample_is_missing_but_distinct_from_gap() {
        let dir = crate::test_support::TempDir::new("number_validity");
        let path = dir.join("test.tak");
        std::fs::write(&path, crate::sample_tak::sample_full_body_static()).unwrap();
        let mut take = tak::read_take(&path).unwrap();
        take.trajectories.retain(|t| t.name == "LASI");
        let t = &mut take.trajectories[0];
        let f = take.start_frame;
        t.frames = vec![f as u32, f as u32 + 2].into();
        t.xyz = vec![[1., 2., f32::NAN], [1., 2., 3.]].into();
        let mut out = Vec::new();
        export(&take, &Options { frames: Some((f, f + 2)), ..Default::default() }, None, &mut out).unwrap();
        let rows = serde_json::Deserializer::from_slice(&out).into_iter::<serde_json::Value>()
            .collect::<Result<Vec<_>, _>>().unwrap();
        for row in &rows[..2] {
            assert!(row["markers"][0]["xyz_mm"].is_null());
            assert_eq!(row["missing"], json!(["LASI"]));
            assert_eq!(row["missing_count"], 1);
        }
        for (row, status) in rows.iter().zip(["invalid", "absent", "valid"]) {
            assert_eq!(row["markers"][0]["sample_status"], status);
        }
        assert_eq!(rows[2]["missing_count"], 0);
    }

    #[test]
    fn no_summary_caps_and_strict_flags() {
        let args = |s: &str| s.split_whitespace().map(str::to_owned).collect::<Vec<_>>();
        let input = args("a.takm --markers a,b,c,d,e,f,g,h,i --frames 0:500");
        let (_, o) = parse(&input).unwrap();
        assert_eq!(o.names.as_deref(), Some("a,b,c,d,e,f,g,h,i"));
        assert_eq!(o.frames, Some((0, 500)));
        let input = args("a.takm --combine 2,1 --minimum-force 0");
        let (_, o) = parse(&input).unwrap();
        assert_eq!((o.combine, o.minimum_force), (Some(vec![1, 2]), Some(0.0)));
        for bad in ["--combine 1,1", "--combine x", "--minimum-force 5", "--combine 1 --minimum-force -1", "--angle A,B", "--distance A", "--bad", "--frames a:b", "--gap-from 1 --gap-from 2"] {
            assert!(parse(&args(&format!("a.takm {bad}"))).is_err());
        }
    }
}
