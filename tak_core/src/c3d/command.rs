//! `tak_viewer --headless --export-c3d`: the C3D export without a window.

use std::path::{Path, PathBuf};

use super::{Axis, NameSyntax, Options, Source, Units, MOTION_BUILDER, VISUAL_3D};
use crate::cli_args::{self, CommandError, ValuePolicy};
use crate::{tak, takm};

pub const USAGE: &str = "Usage: tak_viewer --headless --export-c3d OUT.c3d [--frames START:END] [--scale N] [--one-based] [--unlabeled] [--rename-unlabeled] [--units m|cm|mm] [--axis motionbuilder|visual3d|AXES] [--names marker|asset:marker|asset_marker] FILE.tak|FILE.takm\nAXES: file axis for X, Y and Z of the C3D, such as +X,-Z,+Y";

pub fn run(args: &[String], resolve: fn(&str) -> PathBuf) -> i32 {
    cli_args::run_with_help(args, USAGE, || {
        let command = parse(args)?;
        let (source, output) = (resolve(command.file), resolve(command.output));
        if !tak::is_take_path(&source) && !takm::is_takm_path(&source) {
            return Err(CommandError::Argument("마지막에 .tak 또는 .takm 파일을 지정해 주세요.".into()));
        }
        let fail = |e: tak::TakError| CommandError::Failure(format!("C3D로 내보내지 못했어요. {e}"));
        let report = Source::read(&source).and_then(|take| take.save(&command.options, &output, false)).map_err(fail)?;
        println!("saved: {} ({} frames, {} markers, {} plates, {} analog channels)", output.display(),
            report.frames, report.markers, report.plates, report.analog_channels);
        Ok(0)
    })
}

#[derive(Debug)]
struct Command<'a> { file: &'a str, output: &'a str, options: Options }

fn parse(args: &[String]) -> Result<Command<'_>, CommandError> {
    let bad = |text: String| CommandError::Argument(text);
    let mut args = args.iter().map(String::as_str).peekable();
    let output = args.next_if(|arg| !arg.starts_with('-') && is_c3d(Path::new(arg))).ok_or_else(|| bad("--export-c3d 뒤에 저장할 .c3d 파일을 써 주세요.".into()))?;
    let (mut file, mut options) = (None, Options::default());
    while let Some(arg) = args.next() {
        if !arg.starts_with("--") {
            if file.replace(arg).is_some() { return Err(bad("파일은 하나만 써 주세요.".into())); }
            continue;
        }
        let mut value = || cli_args::next_value(&mut args, arg, ValuePolicy::NonEmpty).map_err(CommandError::Argument);
        match arg {
            "--frames" => {
                options.frames = Some(value()?.split_once(':').and_then(|(a, b)| Some((a.parse().ok()?, b.parse().ok()?))).filter(|(a, b)| a <= b)
                    .ok_or_else(|| bad("--frames 뒤에 시작:끝 순서로 프레임 번호를 써 주세요.".into()))?);
            }
            "--scale" => options.scale = value()?.parse().ok().filter(|n: &f32| n.is_finite() && *n > 0.0).ok_or_else(|| bad("--scale 뒤에 0보다 큰 수를 써 주세요.".into()))?,
            "--one-based" => options.zero_based = false,
            "--unlabeled" => options.unlabeled = true,
            "--rename-unlabeled" => options.rename_unlabeled = true,
            "--units" => options.units = match value()? {
                "m" => Units::Meters, "cm" => Units::Centimeters, "mm" => Units::Millimeters,
                _ => return Err(bad("--units 뒤에 m, cm, mm 가운데 하나를 써 주세요.".into())),
            },
            "--axis" => options.axes = match value()? {
                "motionbuilder" => MOTION_BUILDER, "visual3d" => VISUAL_3D,
                text => axes(text).ok_or_else(|| bad("--axis 뒤에 motionbuilder, visual3d 또는 +X,-Z,+Y 모양을 써 주세요.".into()))?,
            },
            "--names" => options.names = match value()? {
                "marker" => NameSyntax::Marker, "asset:marker" => NameSyntax::AssetColonMarker, "asset_marker" => NameSyntax::AssetUnderscoreMarker,
                _ => return Err(bad("--names 뒤에 marker, asset:marker, asset_marker 가운데 하나를 써 주세요.".into())),
            },
            _ => return Err(bad(format!("이 옵션을 알 수 없어요. ({arg})"))),
        }
    }
    let file = file.ok_or_else(|| bad("마지막에 .tak 또는 .takm 파일을 지정해 주세요.".into()))?;
    Ok(Command { file, output, options })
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
        let given = args("out.c3d --frames 5:9 --scale 2 --one-based --unlabeled --rename-unlabeled --units mm --axis +X,-Z,+Y --names asset:marker a.takm");
        let command = parse(&given).unwrap();
        assert_eq!((command.output, command.file), ("out.c3d", "a.takm"));
        assert_eq!(command.options, Options { frames: Some((5, 9)), scale: 2.0, zero_based: false, unlabeled: true, rename_unlabeled: true,
            units: Units::Millimeters, axes: VISUAL_3D, names: NameSyntax::AssetColonMarker });
        assert_eq!(parse(&args("out.C3D a.tak")).unwrap().options, Options::default());
    }

    #[test]
    fn wrong_arguments_are_refused() {
        for text in ["", "a.tak", "out.takm a.tak", "out.c3d", "out.c3d a.tak b.tak", "out.c3d --units km a.tak", "out.c3d --axis +X,+X,+Y a.tak",
            "out.c3d --axis X,Y,Z a.tak", "out.c3d --frames 9:5 a.tak", "out.c3d --scale 0 a.tak", "out.c3d --what a.tak"] {
            assert!(matches!(parse(&args(text)), Err(CommandError::Argument(_))), "{text}");
        }
    }
}
