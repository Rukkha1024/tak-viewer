//! Read, calculate and export registry-backed biomechanics without starting a window.

mod backend;
#[cfg(test)]
mod tests;

use std::borrow::Cow;
use std::collections::{BTreeMap, HashSet};
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};

use serde::ser::{Error as _, SerializeSeq};
use serde::{Serialize, Serializer};

use crate::biomech::angles::MissingMarkers;
use crate::biomech::inputs::{
    BiomechInputs, MissingPlateBlocks, RateSeries, Series, VariableOwner, VariableResult,
};
use crate::biomech::model::{Joint, SegmentId, Side};
use crate::biomech::profile::AssetCheck;
use crate::biomech::registry::{
    AngleDefinition, ComputeKey, Requirements, VariableGroup, VariableSpec, VARIABLES,
};
use crate::biomech::roles::{role_error, MarkerReport};
use crate::cli_args::{self, CommandError, ValuePolicy};
use crate::cli_json::{replace_file_with, Producer, PRODUCER};
use crate::frame_ranges::parse_colon;
use crate::summary::FrameRange;
use crate::{tak, takm};

pub const USAGE: &str = "Usage: tak_viewer --biomech FILE [--skeleton NAME|UID] [--static STATIC] [--knee-width-l MM] [--knee-width-r MM] [--ankle-width-l MM] [--ankle-width-r MM] [--mass KG] [--height M] [--marker ROLE=NAME[,ROLE=NAME...]] [--extra-segment NAME=SEGMENT] [--frames START:END] [--vars ID,ID|GROUP] [--combine N,N] [--rate point|analog] [--internal] [--json [OUT.json]]";

#[derive(Clone, Copy, Debug, Default, Serialize)]
#[serde(rename_all = "snake_case")]
enum Rate {
    #[default]
    Point,
    Analog,
}

impl Rate {
    fn select<T>(self, rates: &RateSeries<T>) -> Option<&Series<T>> {
        match self {
            Self::Point => Some(&rates.point),
            Self::Analog if rates.analog.clock.samples_per_point_frame > 1 => Some(&rates.analog),
            Self::Analog => None,
        }
    }
}

#[derive(Debug)]
struct Command<'a> {
    file: &'a str,
    static_file: Option<&'a str>,
    inputs: BiomechInputs,
    frames: Option<FrameRange>,
    vars: Option<&'a str>,
    /// Numbers of the plates the combined values add up.
    combine: Option<Vec<u32>>,
    rate: Rate,
    internal: bool,
    output: Option<&'a str>,
}

pub const JSON_OUTPUT: crate::cli_args::OutputPath = crate::cli_args::OutputPath {
    flag: "--json", optional: true, replace: true,
};

pub fn validate_args(args: &[String]) -> Result<(), String> {
    parse(args).map(|_| ()).map_err(|e| format!("{e:?}"))
}

fn parse(args: &[String]) -> Result<Command<'_>, CommandError> {
    let mut args = args.iter().map(String::as_str).peekable();
    let file = args
        .next_if(|arg| !arg.starts_with('-') && !arg.is_empty())
        .ok_or_else(|| {
            CommandError::Argument("먼저 .tak 또는 .takm 파일을 지정해 주세요.".into())
        })?;
    let mut command = Command {
        file,
        static_file: None,
        inputs: BiomechInputs::default(),
        frames: None,
        vars: None,
        combine: None,
        rate: Rate::default(),
        internal: false,
        output: None,
    };
    let mut seen = HashSet::new();
    while let Some(flag) = args.next() {
        if !matches!(flag, "--marker" | "--extra-segment") && !seen.insert(flag) {
            return Err(CommandError::Argument(format!(
                "{flag}는 한 번만 써 주세요."
            )));
        }
        let mut value = || {
            cli_args::next_value(&mut args, flag, ValuePolicy::NonEmpty)
                .map_err(CommandError::Argument)
        };
        let mut positive = || {
            value()?
                .parse::<f64>()
                .ok()
                .filter(|n| n.is_finite() && *n > 0.0)
                .map(Some)
                .ok_or_else(|| {
                    CommandError::Argument(format!("{flag} 뒤에 0보다 큰 유한한 수를 써 주세요."))
                })
        };
        match flag {
            "--skeleton" => command.inputs.skeleton = Some(value()?.into()),
            "--static" => command.static_file = Some(value()?),
            "--knee-width-l" => command.inputs.knee_width_mm[0] = positive()?,
            "--knee-width-r" => command.inputs.knee_width_mm[1] = positive()?,
            "--ankle-width-l" => command.inputs.ankle_width_mm[0] = positive()?,
            "--ankle-width-r" => command.inputs.ankle_width_mm[1] = positive()?,
            "--mass" => command.inputs.body_mass_kg = positive()?,
            "--height" => command.inputs.height_m = positive()?,
            "--marker" => {
                let syntax =
                    || CommandError::Argument(role_error("--marker 뒤에 ROLE=NAME을 써 주세요."));
                for entry in value().map_err(|_| syntax())?.split(',') {
                    let (role, name) = entry.split_once('=').ok_or_else(syntax)?;
                    command
                        .inputs
                        .markers
                        .insert(role, name)
                        .map_err(CommandError::Argument)?;
                }
            }
            "--extra-segment" => {
                let (name, segment) = value()?.rsplit_once('=').ok_or_else(|| {
                    CommandError::Argument("--extra-segment 뒤에 NAME=SEGMENT를 써 주세요.".into())
                })?;
                command
                    .inputs
                    .extra_segments
                    .insert(name, segment)
                    .map_err(CommandError::Argument)?;
            }
            "--frames" => command.frames = Some(parse_range(value()?)?),
            "--vars" => command.vars = Some(value()?),
            "--combine" => {
                let numbers = cli_args::plate_numbers(value()?).filter(|numbers| numbers.len() > 1);
                command.combine = Some(numbers.ok_or_else(|| {
                    CommandError::Argument("--combine 뒤에 서로 다른 힘판 번호를 둘 이상 써 주세요. 예: 1,2".into())
                })?);
            }
            "--internal" => command.internal = true,
            "--rate" => {
                command.rate = match value()? {
                    "point" => Rate::Point,
                    "analog" => Rate::Analog,
                    _ => {
                        return Err(CommandError::Argument(
                            "--rate 뒤에 point 또는 analog를 써 주세요.".into(),
                        ))
                    }
                }
            }
            flag if flag == JSON_OUTPUT.flag => {
                command.output = args.next_if(|arg| !arg.starts_with("--"));
                if command.output == Some("") {
                    return Err(CommandError::Argument(
                        "JSON을 저장할 파일 이름을 써 주세요.".into(),
                    ));
                }
            }
            _ => {
                return Err(CommandError::Argument(format!(
                    "이 옵션을 알 수 없어요. ({flag})"
                )))
            }
        }
    }
    Ok(command)
}

fn parse_range(value: &str) -> Result<FrameRange, CommandError> {
    parse_colon(value)
        .map(|(first, last)| FrameRange { first, last })
        .ok_or_else(|| {
            CommandError::Argument("--frames 뒤에 시작:끝 순서로 프레임 번호를 써 주세요.".into())
        })
}

fn select_variables<'a>(
    registry: &'a [VariableSpec],
    query: Option<&str>,
    internal: bool,
) -> Result<Vec<&'a VariableSpec>, CommandError> {
    let eligible = || registry.iter().filter(|spec| internal || spec.is_visible());
    let Some(query) = query else {
        return Ok(eligible()
            .filter(|spec| spec.group != VariableGroup::SegmentCentroid)
            .collect());
    };
    let ids: HashSet<_> = query.split(',').map(str::trim).collect();
    let selected: Vec<_> = if ids.iter().all(|id| eligible().any(|spec| spec.id == *id)) {
        eligible().filter(|spec| ids.contains(spec.id)).collect()
    } else {
        let group = match query.trim() {
            "com" => "center_of_mass",
            "cop" => "center_of_pressure",
            "angles" => "joint_angle",
            "grf" => "ground_reaction_force",
            name => name,
        };
        eligible().filter(|spec| spec.group.id() == group).collect()
    };
    if selected.is_empty() {
        return Err(CommandError::Argument(format!(
            "변수 이름이나 그룹을 찾을 수 없어요. ({query})"
        )));
    }
    if internal {
        return Ok(registry
            .iter()
            .filter(|spec| !spec.is_visible() || selected.contains(spec))
            .collect());
    }
    Ok(selected)
}

fn is_take(path: &Path) -> bool {
    tak::is_take_path(path) || takm::is_takm_path(path)
}

fn output_is_take(path: &Path) -> bool {
    if crate::take_paths::is_take_output(path) { return true; }
    if cfg!(windows) {
        if let Some(name) = path.file_name().and_then(|name| name.to_str()) {
            let base = name
                .split(':')
                .next()
                .unwrap_or(name)
                .trim_end_matches(['.', ' ']);
            return is_take(Path::new(base));
        }
    }
    is_take(path)
}

fn check_output(path: &Path) -> Result<PathBuf, CommandError> {
    let protected_take =
        || CommandError::Argument("JSON을 .tak, .takm 또는 .c3d 파일에 저장할 수 없어요.".into());
    if output_is_take(path) {
        return Err(protected_take());
    }
    let actual = takm::canonical_target(path).map_err(|error| {
        CommandError::Failure(format!("JSON을 저장할 경로를 확인하지 못했어요. ({error})"))
    })?;
    if output_is_take(&actual) {
        return Err(protected_take());
    }
    if takm::in_input(path) || takm::in_input(&actual) {
        return Err(CommandError::Argument(
            "input/ 폴더에는 JSON을 저장할 수 없어요.".into(),
        ));
    }
    Ok(actual)
}

#[derive(Serialize)]
struct Source<'a> {
    file: &'a Path,
    frames: FrameRange,
}

#[derive(Serialize)]
struct Variable<'a> {
    id: &'static str,
    group: &'static str,
    label: &'static str,
    unit: &'static str,
    components: &'static [&'static str],
    #[serde(skip_serializing_if = "Option::is_none")]
    component_units: Option<&'static [&'static str]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    definition: Option<AngleDefinition>,
    requires: RequireFlags,
    available: bool,
    missing_reason: Option<&'a str>,
}

#[derive(Serialize)]
struct RequireFlags {
    forceplate: bool,
    static_trial: bool,
    model: bool,
    body_mass: bool,
}

impl From<Requirements> for RequireFlags {
    fn from(requires: Requirements) -> Self {
        Self {
            forceplate: requires.forceplate,
            static_trial: requires.static_trial,
            model: requires.model,
            body_mass: requires.body_mass,
        }
    }
}

#[derive(Serialize)]
#[serde(bound(serialize = "T: Copy + Into<f64> + Serialize"))]
struct OutputSeries<'a, T> {
    id: &'static str,
    owner: &'static str,
    plate_order: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    segment: Option<SegmentId>,
    #[serde(skip_serializing_if = "Option::is_none")]
    side: Option<Side>,
    #[serde(skip_serializing_if = "Option::is_none")]
    joint: Option<Joint>,
    #[serde(skip_serializing_if = "Option::is_none")]
    joint_center_id: Option<&'static str>,
    method: &'static str,
    plates: Vec<Plate<'a>>,
    missing_reason: Option<&'a str>,
    reference: Option<Grid<'a, T>>,
    tak: Option<Grid<'a, T>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    raw: Option<Grid<'a, f32>>,
}

#[derive(Serialize)]
#[serde(untagged)]
enum ReportSeries<'a> {
    Existing(OutputSeries<'a, f32>),
    Geometry(OutputSeries<'a, f64>),
}

impl<'a> ReportSeries<'a> {
    fn missing_reason(&self) -> Option<&'a str> {
        match self {
            Self::Existing(row) => row.missing_reason,
            Self::Geometry(row) => row.missing_reason,
        }
    }
}

#[derive(Serialize)]
struct Plate<'a> {
    uid: String,
    order: u32,
    name: &'a str,
}

#[derive(Serialize)]
#[serde(bound(serialize = "T: Copy + Into<f64> + Serialize"))]
struct Grid<'a, T> {
    rate_hz: f64,
    samples_per_point_frame: usize,
    samples: Samples<'a, T>,
}

impl<'a, T> Grid<'a, T> {
    fn new(series: &'a Series<T>, frames: FrameRange, missing: Option<&'a MissingMarkers>) -> Self {
        Self {
            rate_hz: series.clock.rate_hz,
            samples_per_point_frame: series.clock.samples_per_point_frame,
            samples: Samples { series, frames, missing },
        }
    }
}

struct Samples<'a, T> {
    series: &'a Series<T>,
    frames: FrameRange,
    missing: Option<&'a MissingMarkers>,
}

#[derive(Serialize)]
struct Sample<'a, T> {
    frame: i64,
    subsample: usize,
    values: Option<&'a [T]>,
    /// Without these an angle row has no values here.
    #[serde(skip_serializing_if = "<[String]>::is_empty")]
    missing_markers: &'a [String],
}

impl<T: Copy + Into<f64> + Serialize> Serialize for Samples<'_, T> {
    fn serialize<S: Serializer>(&self, output: S) -> Result<S::Ok, S::Error> {
        let series = self.series;
        let stride = series.clock.samples_per_point_frame as i128;
        let first = i128::from(series.clock.first_frame);
        let index = |frame: i128| {
            let offset = (frame - first).saturating_mul(stride);
            offset.clamp(0, series.valid.len() as i128) as usize
        };
        let start = index(i128::from(self.frames.first));
        let end = index(i128::from(self.frames.last) + 1);
        let mut rows = output.serialize_seq(Some(end - start))?;
        for index in start..end {
            let (frame, subsample) = series
                .sample_position(index)
                .ok_or_else(|| S::Error::custom("Invalid sample frame"))?;
            let values = if series.valid[index] {
                series
                    .sample(index)
                    .filter(|row| row.iter().all(|&value| value.into().is_finite()))
            } else {
                None
            };
            rows.serialize_element(&Sample {
                frame,
                subsample,
                values,
                missing_markers: self.missing.map_or(&[], |missing| missing.at(frame)),
            })?;
        }
        rows.end()
    }
}

impl<'a, T> OutputSeries<'a, T> {
    fn new(
        result: &'a VariableResult<T>,
        frames: FrameRange,
        rate: Rate,
        raw: Option<&'a Series>,
        missing: Option<&'a MissingMarkers>,
    ) -> Self {
        let (owner, plate_order, segment, side, joint) = match result.owner {
            VariableOwner::Trial => ("trial", None, None, None, None),
            VariableOwner::Plate(order) => ("plate", Some(order), None, None, None),
            VariableOwner::CombinedPlates => ("combined_plates", None, None, None, None),
            VariableOwner::Segment(segment) => ("segment", None, Some(segment), None, None),
            VariableOwner::Medial(side, joint) => ("medial", None, None, Some(side), Some(joint)),
            VariableOwner::JointCenter(_) => ("joint_center", None, None, None, None),
        };
        let joint_center_id = match result.owner {
            VariableOwner::JointCenter(id) => Some(id),
            _ => None,
        };
        let plates = result
            .provenance
            .plates
            .iter()
            .map(|source| Plate {
                uid: tak::uid_hex(&source.uid),
                order: source.order,
                name: &source.name,
            })
            .collect();
        let grid = |rates: &'a RateSeries<T>| {
            rate.select(rates).map(|series| Grid::new(series, frames, missing))
        };
        let (reference, tak, missing_reason) = match &result.series {
            Err(reason) => (None, None, Some(reason.as_str())),
            Ok(series) => {
                let reference = grid(&series.reference);
                let tak = series.tak.as_ref().and_then(grid);
                let reason =
                    (reference.is_none() && tak.is_none()).then_some("This rate is unavailable");
                (reference, tak, reason)
            }
        };
        Self {
            id: result.spec.id,
            owner,
            plate_order,
            segment,
            side,
            joint,
            joint_center_id,
            method: result.provenance.method,
            plates,
            missing_reason,
            reference,
            tak,
            raw: raw
                .filter(|_| matches!(rate, Rate::Point))
                .map(|series| Grid::new(series, frames, None)),
        }
    }
}

#[derive(Serialize)]
struct Warning<'a> {
    code: &'static str,
    message: Cow<'a, str>,
    variable_id: Option<&'static str>,
    #[serde(flatten)]
    missing_blocks: Option<&'a MissingPlateBlocks>,
}

#[derive(Serialize)]
struct Report<'a> {
    com_model: &'static str,
    producer: Producer,
    schema: &'static str,
    source: Source<'a>,
    frames: FrameRange,
    marker_rate_hz: Option<f64>,
    rate: Rate,
    inputs: &'a backend::ResolvedInputs,
    skeleton_candidates: &'a [AssetCheck],
    markers: &'a MarkerReport,
    variables: Vec<Variable<'a>>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    segment_to_joint: BTreeMap<SegmentId, Vec<&'static str>>,
    series: Vec<ReportSeries<'a>>,
    warnings: Vec<Warning<'a>>,
}

fn report<'a>(
    file: &'a Path,
    calculation: &'a backend::Calculation,
    selected: &[&VariableSpec],
    rate: Rate,
) -> Report<'a> {
    let mut warnings: Vec<_> = calculation
        .read_warnings
        .iter()
        .map(|message| Warning {
            code: "take_read",
            message: message.as_str().into(),
            variable_id: None,
            missing_blocks: None,
        })
        .collect();
    warnings.extend(calculation.results.missing_plate_blocks.iter().map(|gap| Warning {
        code: "forceplate_missing_blocks",
        message: format!(
            "Forceplate #{} {} is missing sample blocks in {} of the requested frames (first missing TAK frames {:?}).",
            gap.plate_order, gap.plate_name, gap.missing_frame_count, gap.first_missing_frames
        )
        .into(),
        variable_id: None,
        missing_blocks: Some(gap),
    }));
    let markers = &calculation.results.markers;
    warnings.extend(markers.bindings.values().filter_map(|row| {
        Some(Warning {
            code: "designated_static_width",
            message: row.warning.as_deref()?.into(),
            variable_id: None,
            missing_blocks: None,
        })
    }));
    let mut variables = Vec::new();
    let mut series = Vec::new();
    for spec in selected {
        let start = series.len();
        series.extend(
            calculation
                .results
                .variables
                .iter()
                .filter(|result| result.spec.id == spec.id)
                .map(|result| {
                    OutputSeries::new(
                        result,
                        calculation.frames,
                        rate,
                        calculation.raw_angles.get(spec.id),
                        calculation.missing_markers.get(spec.id),
                    )
                })
                .map(ReportSeries::Existing),
        );
        series.extend(
            calculation
                .geometry
                .iter()
                .filter(|result| result.spec.id == spec.id)
                .map(|result| OutputSeries::new(result, calculation.frames, rate, None, None))
                .map(ReportSeries::Geometry),
        );
        let rows = &series[start..];
        for reason in rows.iter().filter_map(ReportSeries::missing_reason) {
            warnings.push(Warning {
                code: "series_unavailable",
                message: reason.into(),
                variable_id: Some(spec.id),
                missing_blocks: None,
            });
        }
        let available = rows.iter().any(|row| row.missing_reason().is_none());
        let missing_reason = (!available).then(|| {
            rows.first()
                .and_then(ReportSeries::missing_reason)
                .unwrap_or_else(|| calculation.missing_reason(spec))
        });
        if let Some(reason) = missing_reason.filter(|_| rows.is_empty()) {
            warnings.push(Warning {
                code: "variable_unavailable",
                message: reason.into(),
                variable_id: Some(spec.id),
                missing_blocks: None,
            });
        }
        variables.push(Variable {
            id: spec.id,
            group: spec.group.id(),
            label: spec.label,
            unit: spec.unit,
            components: spec.components,
            component_units: spec.component_units(),
            definition: spec.angle_definition(),
            requires: spec.requires.into(),
            available,
            missing_reason,
        });
    }
    let mut segment_to_joint: BTreeMap<_, Vec<_>> = BTreeMap::new();
    if selected.iter().any(|spec| {
        matches!(
            spec.compute,
            ComputeKey::Angle(..) | ComputeKey::JointCenter | ComputeKey::SegmentPose
        )
    }) {
        for spec in VARIABLES {
            if let Some(definition) = spec.angle_definition() {
                segment_to_joint
                    .entry(definition.moving_segment)
                    .or_default()
                    .push(spec.id);
                if definition.reference_segment == SegmentId::Pelvis {
                    segment_to_joint
                        .entry(SegmentId::Pelvis)
                        .or_default()
                        .push(spec.id);
                }
            }
        }
    }
    Report {
        com_model: "nine_segment",
        producer: PRODUCER,
        schema: "biomech/1",
        source: Source {
            file,
            frames: calculation.source_frames,
        },
        frames: calculation.frames,
        marker_rate_hz: calculation.marker_rate_hz,
        rate,
        inputs: &calculation.inputs,
        skeleton_candidates: calculation.inputs.skeleton_candidates(),
        markers,
        variables,
        segment_to_joint,
        series,
        warnings,
    }
}

fn execute(
    args: &[String],
    resolve: impl Fn(&str) -> PathBuf,
    stdout: &mut impl Write,
) -> Result<(), CommandError> {
    let mut command = parse(args)?;
    let file = resolve(command.file);
    command.inputs.static_path = command.static_file.map(&resolve);
    if crate::c3d::uses_c3d(&file)
        || command.inputs.static_path.as_deref().is_some_and(crate::c3d::uses_c3d)
    {
        return Err(CommandError::Argument("C3D에는 계산에 필요한 뼈대 정보가 없어요. 뼈대가 있는 TAK나 TAKM을 열어 주세요.".into()));
    }
    if !is_take(&file)
        || command
            .inputs
            .static_path
            .as_deref()
            .is_some_and(|path| !is_take(path))
    {
        return Err(CommandError::Argument(
            "입력 파일은 .tak 또는 .takm이어야 해요.".into(),
        ));
    }
    let selected = select_variables(VARIABLES, command.vars, command.internal)?;
    let destination = command
        .output
        .map(&resolve)
        .as_deref()
        .map(check_output)
        .transpose()?;
    let calculation = backend::calculate(&file, command.inputs, command.frames, &selected, command.combine.as_deref())?;
    let report = report(&file, &calculation, &selected, command.rate);
    let write = |out: &mut dyn Write| -> io::Result<()> {
        let mut buffer = BufWriter::new(out);
        serde_json::to_writer(&mut buffer, &report)?;
        buffer.write_all(b"\n")?;
        buffer.flush()
    };
    if let Some(path) = destination {
        replace_file_with(&path, |file| write(file)).map_err(|error| {
            CommandError::Failure(format!("JSON 파일을 저장하지 못했어요. ({error})"))
        })
    } else {
        write(stdout)
            .map_err(|error| CommandError::Failure(format!("JSON을 출력하지 못했어요. ({error})")))
    }
}

/// Run before any window or settings setup. `args` excludes the viewer's `--biomech` flag.
pub fn run(args: &[String], resolve: impl Fn(&str) -> PathBuf) -> i32 {
    cli_args::run_with_help(args, USAGE, || {
        execute(args, resolve, &mut io::stdout().lock()).map(|()| 0)
    })
}
