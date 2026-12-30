//! Adapt loaded takes and registered calculations to the headless command.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde::{Serialize, Serializer};

use crate::biomech::cop::{self, PointRange};
use crate::biomech::inputs::{
    resolve_static_for_take, BiomechInputs, BiomechResult, InputSource, Provenance, RateSeries,
    ResolvedInput, ResolvedMeasurements, Series, StaticSelection, VariableOwner, VariableResult,
    VariableSeries,
};
use crate::biomech::profile::{AssetCheck, ProfileReport, SkeletonSource};
use crate::biomech::registry::{ComputeKey, ModelProduct, VariableSpec};
use crate::biomech::{angles, com, model, static_find};
use crate::summary::FrameRange;
use crate::tak::fast_read::{self, FastRead};
use crate::tak::{self, nodes, TakError};

use super::CommandError;

#[derive(Serialize)]
pub(super) struct Resolved<T> {
    value: Option<T>,
    #[serde(serialize_with = "serialize_source")]
    source: InputSource,
    reason: Option<String>,
}

fn serialize_source<S: Serializer>(source: &InputSource, output: S) -> Result<S::Ok, S::Error> {
    output.serialize_str(match source {
        InputSource::Typed => "typed",
        InputSource::FromStatic => "from_static",
        InputSource::Missing => "missing",
    })
}

impl<T> Resolved<T> {
    fn typed_or_missing(value: Option<T>, reason: &str) -> Self {
        let (source, reason) = if value.is_some() {
            (InputSource::Typed, None)
        } else {
            (InputSource::Missing, Some(reason.to_owned()))
        };
        Self {
            value,
            source,
            reason,
        }
    }
}

impl<T> From<ResolvedInput<T>> for Resolved<T> {
    fn from(input: ResolvedInput<T>) -> Self {
        let (value, reason) = match input.value {
            Ok(value) => (Some(value), None),
            Err(reason) => (None, Some(reason)),
        };
        Self {
            value,
            source: input.source,
            reason,
        }
    }
}

#[derive(Serialize)]
struct ResolvedSkeleton {
    value: Option<String>,
    source: Option<SkeletonSource>,
    candidates: Vec<AssetCheck>,
    reason: Option<String>,
}

impl From<&ProfileReport> for ResolvedSkeleton {
    fn from(profile: &ProfileReport) -> Self {
        Self {
            value: profile.selected_asset_uid.clone(),
            source: profile.selection_source,
            candidates: profile.candidates().cloned().collect(),
            reason: profile.reason.clone(),
        }
    }
}

#[derive(Serialize)]
pub(super) struct ResolvedInputs {
    skeleton: ResolvedSkeleton,
    static_skeleton: Option<ResolvedSkeleton>,
    static_trial: Resolved<PathBuf>,
    static_candidates: Vec<PathBuf>,
    knee_width_l_mm: Resolved<f64>,
    knee_width_r_mm: Resolved<f64>,
    ankle_width_l_mm: Resolved<f64>,
    ankle_width_r_mm: Resolved<f64>,
    mass_kg: Resolved<f64>,
    height_m: Resolved<f64>,
}

impl ResolvedInputs {
    fn new(inputs: &BiomechInputs, selection: StaticSelection, profile: &ProfileReport) -> Self {
        let static_candidates = selection.search.map_or_else(
            || inputs.static_path.iter().cloned().collect(),
            |search| search.candidates,
        );
        let numeric = |value| Resolved::typed_or_missing(value, "No value was supplied");
        Self {
            skeleton: profile.into(),
            static_skeleton: None,
            static_trial: selection.path.into(),
            static_candidates,
            knee_width_l_mm: numeric(inputs.knee_width_mm[0]),
            knee_width_r_mm: numeric(inputs.knee_width_mm[1]),
            ankle_width_l_mm: numeric(inputs.ankle_width_mm[0]),
            ankle_width_r_mm: numeric(inputs.ankle_width_mm[1]),
            mass_kg: numeric(inputs.body_mass_kg),
            height_m: numeric(inputs.height_m),
        }
    }

    pub(super) fn skeleton_candidates(&self) -> &[AssetCheck] {
        &self.skeleton.candidates
    }

    fn apply_measurements(&mut self, measurements: ResolvedMeasurements) {
        let [left, right] = measurements.knee_width_mm;
        self.knee_width_l_mm = left.into();
        self.knee_width_r_mm = right.into();
        let [left, right] = measurements.ankle_width_mm;
        self.ankle_width_l_mm = left.into();
        self.ankle_width_r_mm = right.into();
        self.mass_kg = measurements.body_mass_kg.into();
        self.height_m = measurements.height_m.into();
    }
}

pub(super) struct Calculation {
    pub source_frames: FrameRange,
    pub frames: FrameRange,
    pub marker_rate_hz: Option<f64>,
    pub inputs: ResolvedInputs,
    pub results: BiomechResult,
    pub geometry: Vec<VariableResult<f64>>,
    pub raw_angles: HashMap<&'static str, Series>,
    pub missing_markers: HashMap<&'static str, angles::MissingMarkers>,
    pub read_warnings: Vec<String>,
    plate_reason: Option<String>,
    model_reason: Option<String>,
}

impl Calculation {
    pub fn missing_reason(&self, spec: &VariableSpec) -> &str {
        let requires = spec.requires;
        if requires.forceplate {
            if let Some(reason) = &self.plate_reason {
                return reason;
            }
        }
        if requires.model {
            if let Some(reason) = self.model_reason.as_deref() {
                return reason;
            }
            if matches!(
                spec.compute,
                ComputeKey::Model(
                    ModelProduct::Position | ModelProduct::Velocity | ModelProduct::Acceleration
                )
            ) && self
                .results
                .markers
                .walking_profile
                .as_ref()
                .and_then(|profile| profile.selected_set)
                == Some(crate::biomech::profile::LOWER_BODY_16)
            {
                return crate::biomech::profile::UPPER_BODY_MISSING;
            }
        }
        if requires.static_trial {
            if let Some(reason) = &self.inputs.static_trial.reason {
                return reason;
            }
        }
        if requires.body_mass {
            if let Some(reason) = &self.inputs.mass_kg.reason {
                return reason;
            }
        }
        "This variable has no calculation result"
    }
}

pub(super) fn calculate(
    file: &Path,
    inputs: BiomechInputs,
    requested: Option<FrameRange>,
    selected: &[&VariableSpec],
    combine: Option<&[u32]>,
) -> Result<Calculation, CommandError> {
    let mut read_warnings = Vec::new();
    let FastRead { take, analog, .. } =
        fast_read::read_take_fast_with_fallback(file, false, |why| {
            read_warnings.push(format!("Used the full take reader. {why}"));
        })
        .map_err(|error| CommandError::Failure(format!("파일을 읽을 수 없어요. ({error})")))?;

    let source_frames = FrameRange {
        first: take.start_frame,
        last: take.end_frame,
    };
    if source_frames.first > source_frames.last {
        return Err(CommandError::Failure(
            "파일의 프레임 범위를 읽을 수 없어요.".into(),
        ));
    }
    let frames = requested.unwrap_or(source_frames);
    if frames.first < source_frames.first || frames.last > source_frames.last {
        return Err(CommandError::Argument(format!(
            "--frames는 파일 범위 {} 안에 있어야 해요.",
            source_frames
        )));
    }

    let mut markers = model::WalkingMarkers::new(&take, &inputs);
    let selection = resolve_static_for_take(&take, &inputs);
    if let Some(search) = &selection.search {
        read_warnings.extend(search.warnings.iter().cloned());
    }
    let mut calculation = Calculation {
        source_frames,
        frames,
        marker_rate_hz: (take.frame_rate.is_finite() && take.frame_rate > 0.0)
            .then_some(take.frame_rate),
        inputs: ResolvedInputs::new(&inputs, selection, markers.profile()),
        results: BiomechResult::default(),
        geometry: Vec::new(),
        raw_angles: HashMap::new(),
        missing_markers: HashMap::new(),
        read_warnings,
        plate_reason: None,
        model_reason: markers.profile_reason().map(str::to_owned),
    };
    calculation
        .read_warnings
        .extend(take.warnings.iter().cloned());
    if selected.iter().any(|spec| spec.requires.forceplate) {
        let unavailable = "Forceplate channel mapping is unavailable";
        let no_plates = "No forceplates were found";
        let streams = match &analog {
            Some(job) => match job.plate_devices() {
                Some([]) => Err(no_plates.into()),
                Some(_) => Ok(job.biomech_plate_streams().map_err(plate_read_error)?),
                None => Err(job.fallback_reason().map_or_else(
                    || unavailable.to_owned(),
                    |why| format!("{unavailable}. {why}"),
                )),
            },
            None => {
                let (nodes, channels) =
                    fast_read::biomech_full_plate_streams(file).map_err(plate_read_error)?;
                match nodes::biomech_device_nodes(&nodes) {
                    Ok(plates) if plates.is_empty() => Err(no_plates.into()),
                    Ok(_) => Ok((nodes, channels)),
                    Err(error) => Err(format!("{unavailable}. {error}")),
                }
            }
        };
        match streams {
            Ok((nodes, channels)) => {
                calculation.results = calculate_plates(&nodes, &channels, take.frame_rate, frames, combine)?;
            }
            Err(reason) => calculation.plate_reason = Some(reason),
        }
    }
    let mut calibration = None;
    let mut static_profile = None;
    let mut static_match_reason = None;
    if let Some(path) = calculation
        .inputs
        .static_trial
        .value
        .as_deref()
        .filter(|_| calculation.model_reason.is_none() || inputs.static_path.is_some())
    {
        match tak::read_take(path) {
            Ok(static_take) => {
                calculation.read_warnings.extend(
                    static_take
                        .warnings
                        .iter()
                        .map(|warning| format!("Static take: {warning}")),
                );
                if let Err(mismatch) = static_find::validate_capture_days(&take, &static_take) {
                    let trial = &mut calculation.inputs.static_trial;
                    trial.value = None;
                    trial.reason = Some(mismatch.to_string());
                    if inputs.static_path.is_none() {
                        trial.source = InputSource::Missing;
                    }
                } else if calculation.model_reason.is_none() {
                    match markers.calibrate_static(&static_take, Default::default()) {
                        Ok(model) => match markers.match_static(&model, false) {
                            Ok(_) => {
                                calculation
                                    .inputs
                                    .apply_measurements(model.measurements.clone());
                                calibration = Some(model);
                            }
                            Err(reason) => {
                                static_profile = model.markers.static_profile;
                                static_match_reason = Some(reason.clone());
                                calculation.model_reason.get_or_insert(reason);
                            }
                        },
                        Err(report) => {
                            let reason = report.reason.clone().expect("selection refused");
                            static_profile = Some(report);
                            static_match_reason = Some(reason.clone());
                            calculation.model_reason = Some(reason);
                        }
                    }
                }
            }
            Err(error) => {
                calculation.inputs.static_trial.reason = Some(format!(
                    "정적 파일을 읽을 수 없어요. ({}: {error})",
                    path.display()
                ));
            }
        }
    }
    let tracked = calibration
        .as_ref()
        .and_then(|calibration| match markers.track(calibration) {
            Ok(tracked) => Some(tracked),
            Err(reason) => {
                calculation.model_reason = Some(reason);
                None
            }
        });
    let unavailable = calculation.model_reason.as_deref().or(calculation
        .inputs
        .static_trial
        .reason
        .as_deref());
    markers.resolve(calibration.as_ref(), tracked.as_ref(), unavailable);
    if static_profile.is_some() {
        markers.report.static_profile = static_profile;
    }
    markers.report.static_match_reason = static_match_reason;
    calculation.inputs.static_skeleton = markers.report.static_profile.as_ref().map(|profile| {
        let mut resolved = ResolvedSkeleton::from(profile);
        resolved
            .reason
            .clone_from(&markers.report.static_match_reason);
        resolved
    });
    if let Some(tracked) = tracked.as_ref() {
        calculate_model(&mut calculation, tracked, selected);
    }
    calculation.results.markers = markers.report;
    if calculation.geometry.is_empty() {
        calculation.geometry = angles::unavailable_geometry(selected, |spec| {
            calculation.missing_reason(spec).to_owned()
        });
    }
    Ok(calculation)
}

fn calculate_model(
    calculation: &mut Calculation,
    tracked: &model::TrackedModel<'_>,
    selected: &[&VariableSpec],
) {
    let selected_key = |key| selected.iter().any(|spec| spec.compute == key);
    if selected
        .iter()
        .any(|spec| matches!(spec.compute, ComputeKey::Model(_)))
    {
        if let Err(reason) = append_model(calculation, tracked, &selected_key) {
            calculation.model_reason = Some(reason);
        }
    }
    if selected.iter().any(|spec| {
        matches!(
            spec.compute,
            ComputeKey::Angle(..) | ComputeKey::JointCenter | ComputeKey::SegmentPose
        )
    }) {
        append_angles(calculation, tracked, selected, &selected_key);
    }
}

fn append_model(
    calculation: &mut Calculation,
    tracked: &model::TrackedModel<'_>,
    selected_key: impl Fn(ComputeKey) -> bool,
) -> Result<(), String> {
    let centroids = selected_key(ComputeKey::Model(ModelProduct::SegmentCentroid));
    for variable in com::compute(tracked, centroids)? {
        if !selected_key(variable.spec.compute) {
            continue;
        }
        let owner = match variable.owner {
            com::PointOwner::Model => VariableOwner::Trial,
            com::PointOwner::Segment(segment) => VariableOwner::Segment(segment),
            com::PointOwner::Medial(side, joint) => VariableOwner::Medial(side, joint),
        };
        let series = variable.series.map(|point| {
            let mut reference =
                Series::with_capacity(point.tak.clock, 3, point.reference_lab.len());
            for row in point.reference_lab {
                reference.push(&row.map(|value| value as f32));
            }
            VariableSeries {
                reference: RateSeries::point_only(reference),
                tak: Some(RateSeries::point_only(point.tak)),
            }
        });
        calculation.results.variables.push(VariableResult {
            spec: variable.spec,
            owner,
            provenance: Provenance {
                method: "hjr/independent-rigid/v1",
                plates: [].into(),
            },
            series,
        });
    }
    Ok(())
}

fn append_angles(
    calculation: &mut Calculation,
    tracked: &model::TrackedModel<'_>,
    selected: &[&VariableSpec],
    selected_key: impl Fn(ComputeKey) -> bool,
) {
    let output = angles::compute_with_geometry(tracked, selected);
    calculation.geometry = output.geometry;
    for variable in output.angles {
        if !selected_key(variable.spec.compute) {
            continue;
        }
        calculation.missing_markers.insert(variable.spec.id, variable.missing);
        let series = variable.series.map(|angle| {
            calculation.raw_angles.insert(variable.spec.id, angle.raw);
            VariableSeries {
                reference: RateSeries::point_only(angle.public),
                tak: None,
            }
        });
        calculation.results.variables.push(VariableResult {
            spec: variable.spec,
            owner: VariableOwner::Trial,
            provenance: Provenance {
                method: angles::METHOD,
                plates: [].into(),
            },
            series,
        });
    }
}

fn calculate_plates(
    nodes: &[u8],
    channels: &[u8],
    rate_hz: f64,
    frames: FrameRange,
    combine: Option<&[u32]>,
) -> Result<BiomechResult, CommandError> {
    let range = PointRange {
        rate_hz,
        first_frame: frames.first,
        last_frame: frames.last,
    };
    cop::compute_from_streams(nodes, channels, range, combine)
        .map(|cop| cop.result)
        .map_err(|error| CommandError::Failure(format!("힘판 값을 계산할 수 없어요. ({error})")))
}

fn plate_read_error(error: TakError) -> CommandError {
    CommandError::Failure(format!("힘판 자료를 읽을 수 없어요. ({error})"))
}
