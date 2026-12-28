//! `tak_viewer --headless --export-c3d`: the C3D export without a window.

use std::path::{Path, PathBuf};

use super::{Axis, NameSyntax, Options, Source, Taken, Units, MOTION_BUILDER, VISUAL_3D};
use crate::cli_args::{self, CommandError, ValuePolicy};
use crate::{tak, takm};

mod batch;
mod choices;
pub use batch::{run_batch, export_with, BATCH_USAGE};

pub const USAGE: &str = "Usage: tak_viewer --headless --export-c3d OUT.c3d [OPTIONS] [--dry-run] FILE.tak|FILE.takm|FILE.c3d
  Reads the saved file. Use --send PID --export-c3d for unsaved edits.
  --frames START:END            frames of the take, both included (default: all)
  --working-range A-B           each endpoint accepts a number, take or working
  --names LABEL                 also accepts quoted window labels
  --unlabeled | --no-unlabeled  with or without unlabeled markers (default: with)
  --rename-unlabeled            name them _0001, _0002 (default: their own names)
  --names unique                marker name, with the asset name in front when two markers share it (default)
  --names marker|asset:marker|asset_marker
  --units m|cm|mm               (default: m)
  --axis visual3d|motionbuilder|AXES
                                AXES = take axis for X, Y and Z of the C3D (default: visual3d = +X,-Z,+Y)
  --scale N                     (default: 1)
  --zero-based | --one-based    number of the first frame (default: 0)";

pub const SAVE_USAGE: &str = "Usage: tak_viewer --headless --save-c3d OUT.c3d FILE.c3d [--dry-run]";

pub fn parse_save(args: &[String]) -> Result<(&str, &str, bool), CommandError> {
    let (out, file, dry) = match args {
        [out, file] => (out, file, false),
        [out, file, flag] if flag == "--dry-run" => (out, file, true),
        [flag, out, file] if flag == "--dry-run" => (out, file, true),
        _ => {
            return Err(CommandError::Argument(format!(
                "파일과 옵션을 확인해 주세요. {}",
                args.join(" ")
            )))
        }
    };
    if file.starts_with("--") || out.starts_with("--") || !is_c3d(Path::new(file)) || !is_c3d(Path::new(out)) {
        return Err(CommandError::Argument(format!("C3D 파일을 골라 주세요. {file}")));
    }
    Ok((out, file, dry))
}

pub fn run_save(args: &[String], resolve: fn(&str) -> PathBuf) -> i32 {
    cli_args::run_with_help(args, SAVE_USAGE, || {
        let (out, file, dry) = parse_save(args)?;
        let fail = |e: tak::TakError| CommandError::Failure(e.to_string());
        let mut opened = super::open(&resolve(file)).map_err(fail)?;
        let output = resolve(out);
        super::Opened::check_copy_destination(&output).map_err(fail)?;
        if !dry { opened.save_copy(None, &output).map_err(fail)?; }
        println!(
            "{}",
            serde_json::json!({"producer":crate::cli_json::PRODUCER,"schema":1,"dry_run":dry,
            "output":output.to_string_lossy(),"frames":opened.take().frame_count(),"markers":opened.take().trajectories.len()})
        );
        Ok(0)
    })
}

pub fn run(args: &[String], resolve: fn(&str) -> PathBuf) -> i32 {
    cli_args::run_with_help(args, USAGE, || {
        let command = parse(args)?;
        let (source, output) = (resolve(command.file), resolve(command.output));
        if !tak::is_take_path(&source) && !takm::is_takm_path(&source) && !is_c3d(&source) {
            return Err(CommandError::Argument("마지막에 .tak, .takm 또는 .c3d 파일을 지정해 주세요.".into()));
        }
        let fail = |e: tak::TakError| CommandError::Failure(format!("C3D로 내보내지 못했어요. {e}"));
        let output = Source::destination(&output, Taken::Refuse).map_err(fail)?;
        let take = Source::read(&source).map_err(fail)?;
        let options = command.bounds.resolve(&command.options, take.take()).map_err(fail)?;
        let (status, report) = if command.dry_run {
            ("planned", take.write(&options, &mut std::io::sink()).map_err(fail)?)
        } else {
            ("saved", take.save_checked(&options, &output, Taken::Refuse).map_err(fail)?.1)
        };
        println!("{status}: {} ({} frames, {} markers, {} plates, {} analog channels)", output.display(),
            report.frames, report.markers, report.plates, report.analog_channels);
        Ok(0)
    })
}

#[derive(Debug)]
struct Command<'a> { file: &'a str, output: &'a str, options: Options, bounds: choices::Bounds, dry_run: bool }

fn parse(args: &[String]) -> Result<Command<'_>, CommandError> {
    let Inputs { files, output, options, bounds, dry_run, .. } = parse_inputs(args, false)?;
    Ok(Command { file: files[0], output, options, bounds, dry_run })
}

#[derive(Debug)]
struct Inputs<'a> { paths: Vec<usize>, files: Vec<&'a str>, output: &'a str, options: Options, dry_run: bool, bounds: choices::Bounds }

/// Indices of output and sources. Resolve paths at the sender, never option values.
pub fn path_indices(args: &[String], batch: bool) -> Result<Vec<usize>, String> {
    parse_inputs(args, batch).map(|c| c.paths).map_err(|e| match e {
        CommandError::Argument(s) | CommandError::Failure(s) => s,
    })
}

pub const UNITS: [(&str, Units); 3] = [("m",Units::Meters),("cm",Units::Centimeters),("mm",Units::Millimeters)];
pub const NAMES: [(&str, NameSyntax); 4] = [
    ("unique",NameSyntax::Unique), ("marker",NameSyntax::Marker),
    ("asset:marker",NameSyntax::AssetColonMarker), ("asset_marker",NameSyntax::AssetUnderscoreMarker),
];

fn parse_inputs(args: &[String], batch: bool) -> Result<Inputs<'_>, CommandError> {
    let count = args.len();
    let mut paths = vec![0];
    let bad = |text: String| CommandError::Argument(text);
    let mut args = args.iter().map(String::as_str).peekable();
    let output = if batch {
        cli_args::next_value(&mut args, "--export-c3d-batch", ValuePolicy::NonEmpty).map_err(bad)?
    } else {
        args.next_if(|arg| !arg.starts_with('-') && is_c3d(Path::new(arg))).ok_or_else(|| bad("--export-c3d 뒤에 저장할 .c3d 파일을 써 주세요.".into()))?
    };
    let (mut files, mut options, mut dry_run) = (Vec::new(), Options::default(), false);
    let mut bounds = choices::Bounds::default();
    while let Some(arg) = args.next() {
        if !arg.starts_with("--") {
            if !batch && !files.is_empty() { return Err(bad("파일은 하나만 써 주세요.".into())); }
            paths.push(count - args.len() - 1);
            files.push(arg);
            continue;
        }
        let mut value = || cli_args::next_value(&mut args, arg, ValuePolicy::NonEmpty).map_err(CommandError::Argument);
        match arg {
            "--dry-run" => dry_run = true,
            "--frames" => bounds.frames(value()?).map_err(bad)?,
            "--working-range" => bounds.working(value()?).map_err(bad)?,
            "--scale" => options.scale = value()?.parse().ok().filter(|n: &f32| n.is_finite() && *n > 0.0).ok_or_else(|| bad("--scale 뒤에 0보다 큰 수를 써 주세요.".into()))?,
            "--zero-based" | "--one-based" => options.zero_based = arg == "--zero-based",
            "--unlabeled" | "--no-unlabeled" => options.unlabeled = arg == "--unlabeled",
            "--rename-unlabeled" => options.rename_unlabeled = true,
            "--units" => {
                let unit = value()?;
                options.units = UNITS.iter().find(|p| p.0==unit).map(|p|p.1)
                    .ok_or_else(|| bad("--units 뒤에 m, cm, mm 가운데 하나를 써 주세요.".into()))?;
            }
            "--axis" => options.axes = match value()? {
                "motionbuilder" => MOTION_BUILDER, "visual3d" => VISUAL_3D,
                text => axes(text).ok_or_else(|| bad("--axis 뒤에 motionbuilder, visual3d 또는 +X,-Z,+Y 모양을 써 주세요.".into()))?,
            },
            "--names" => {
                let label = value()?;
                options.names = NAMES.iter().find(|p| p.0==label).map(|p|p.1)
                    .or_else(|| NameSyntax::IN_WINDOW.into_iter().find(|s| s.label()==label))
                    .ok_or_else(|| bad(format!("이름 형식을 확인해 주세요. ({label})")))?;
            }
            _ => return Err(bad(format!("이 옵션을 알 수 없어요. ({arg})"))),
        }
    }
    if files.is_empty() { return Err(bad("마지막에 .tak, .takm 또는 .c3d 파일을 지정해 주세요.".into())); }
    options.frames = bounds.numeric().map_err(bad)?;
    Ok(Inputs { paths, files, output, options, dry_run, bounds })
}

fn axes(text: &str) -> Option<[Axis; 3]> {
    let found: Vec<_> = text.split(',').map(|part| {
        let (sign, letter) = part.trim().split_at_checked(1)?;
        Some(Axis { from: "XYZ".find(letter).filter(|_| letter.len() == 1)?, negative: match sign { "+" => false, "-" => true, _ => return None } })
    }).collect::<Option<_>>()?;
    let axes: [Axis; 3] = found.try_into().ok()?;
    (0..3).all(|a| axes.iter().any(|axis| axis.from == a)).then_some(axes)
}

pub fn is_c3d(path: &Path) -> bool { path.extension().is_some_and(|e| e.eq_ignore_ascii_case("c3d")) }

#[cfg(test)]
mod tests {
    use super::*;

    fn args(text: &str) -> Vec<String> { text.split_whitespace().map(str::to_owned).collect() }

    #[test]
    fn every_option_is_read() {
        let read = |text: &str| parse(&args(text)).unwrap().options;
        let given = args("out.c3d --frames 5:9 --scale 2 --one-based --no-unlabeled --rename-unlabeled --units mm --axis -X,+Z,+Y --names asset:marker a.takm");
        let command = parse(&given).unwrap();
        assert_eq!((command.output, command.file), ("out.c3d", "a.takm"));
        assert_eq!(command.options, Options { frames: Some((5, 9)), scale: 2.0, zero_based: false, unlabeled: false, rename_unlabeled: true,
            units: Units::Millimeters, axes: MOTION_BUILDER, names: NameSyntax::AssetColonMarker });
        // The standard of our files, said in full and not said at all.
        let standard = Options { frames: None, scale: 1.0, zero_based: true, unlabeled: true, rename_unlabeled: false,
            units: Units::Meters, axes: VISUAL_3D, names: NameSyntax::Unique };
        assert_eq!(read("out.C3D a.tak"), standard);
        assert_eq!(read("out.c3d --names unique --unlabeled --zero-based --units m --scale 1 --axis visual3d a.tak"), standard);
        for (name, syntax) in [("marker", NameSyntax::Marker), ("asset_marker", NameSyntax::AssetUnderscoreMarker)] {
            assert_eq!(read(&format!("out.c3d --names {name} a.tak")).names, syntax);
        }
        assert_eq!(read("out.c3d --axis motionbuilder --units cm a.tak"), Options { axes: MOTION_BUILDER, units: Units::Centimeters, ..standard });
        for option in ["--frames", "--scale", "--one-based", "--zero-based", "--no-unlabeled", "--unlabeled", "--rename-unlabeled", "--units", "--axis", "--names"] {
            assert!(USAGE.contains(option), "{option}");
        }
    }

    #[test]
    fn wrong_arguments_are_refused() {
        for text in ["", "a.tak", "out.takm a.tak", "out.c3d", "out.c3d a.tak b.tak", "out.c3d --units km a.tak", "out.c3d --axis +X,+X,+Y a.tak",
            "out.c3d --axis X,Y,Z a.tak", "out.c3d --frames 9:5 a.tak", "out.c3d --scale 0 a.tak", "out.c3d --what a.tak", "out.c3d --names short a.tak"] {
            assert!(matches!(parse(&args(text)), Err(CommandError::Argument(_))), "{text}");
        }
    }
}
