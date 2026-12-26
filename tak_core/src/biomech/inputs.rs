use crate::tak::Uid;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::model::{ExtraAssignments, Joint, SegmentId, Side};
use super::registry::VariableSpec;
use super::roles::{Designations, MarkerReport};
use super::static_find::{self, StaticSearch};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct BiomechInputs {
    /// Exact walking Skeleton asset name or hex UID. None accepts a sole profile match.
    pub skeleton: Option<String>,
    pub static_path: Option<PathBuf>,
    /// Index 0 is left, index 1 is right.
    pub knee_width_mm: [Option<f64>; 2],
    /// Index 0 is left, index 1 is right.
    pub ankle_width_mm: [Option<f64>; 2],
    pub body_mass_kg: Option<f64>,
    pub height_m: Option<f64>,
    pub markers: Designations,
    pub extra_segments: ExtraAssignments,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InputSource {
    Typed,
    FromStatic,
    Missing,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ResolvedInput<T> {
    pub source: InputSource,
    pub value: Result<T, String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct StaticSelection {
    pub path: ResolvedInput<PathBuf>,
    /// Populated when the path was resolved by searching on disk.
    pub search: Option<StaticSearch>,
}

/// Resolve on demand, outside the take reader and drawing thread.
pub fn resolve_static(walking: &Path, inputs: &BiomechInputs) -> StaticSelection {
    resolve_local(walking, None, inputs)
}

pub(crate) fn resolve_static_for_take(
    take: &crate::tak::Take,
    inputs: &BiomechInputs,
) -> StaticSelection {
    resolve_local(&take.path, Some(&take.metadata), inputs)
}

fn resolve_local(
    walking: &Path,
    metadata: Option<&[(String, String)]>,
    inputs: &BiomechInputs,
) -> StaticSelection {
    let explicit = inputs.static_path.as_deref();
    if explicit.is_some_and(|path| path.as_os_str().is_empty()) {
        return StaticSelection {
            path: missing("Typed static path is empty."),
            search: None,
        };
    }
    let (choice, search) = static_find::choose_local(walking, metadata, explicit);
    let source = if explicit.is_some() {
        InputSource::Typed
    } else if choice.is_ok() {
        InputSource::FromStatic
    } else {
        InputSource::Missing
    };
    let value = choice.map_err(|why| {
        search.as_ref().map_or_else(|| why.to_string(), |s| s.reason.clone())
    });
    StaticSelection {
        path: ResolvedInput { source, value },
        search,
    }
}

/// Optional subject measurements read from a verified static input by the caller.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct StaticMeasurements {
    pub body_mass_kg: Option<f64>,
    pub height_m: Option<f64>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ResolvedMeasurements {
    pub knee_width_mm: [ResolvedInput<f64>; 2],
    pub ankle_width_mm: [ResolvedInput<f64>; 2],
    pub body_mass_kg: ResolvedInput<f64>,
    pub height_m: ResolvedInput<f64>,
}

fn missing<T>(reason: &str) -> ResolvedInput<T> {
    ResolvedInput {
        source: InputSource::Missing,
        value: Err(reason.into()),
    }
}

pub(super) fn resolve_measurement(
    name: &str,
    typed: Option<f64>,
    derived: Result<f64, &str>,
) -> ResolvedInput<f64> {
    match typed {
        Some(value) if value.is_finite() && value > 0.0 => ResolvedInput {
            source: InputSource::Typed,
            value: Ok(value),
        },
        Some(_) => missing(&format!("Typed {name} must be positive and finite.")),
        None => match derived {
            Ok(value) if value.is_finite() && value > 0.0 => ResolvedInput {
                source: InputSource::FromStatic,
                value: Ok(value),
            },
            Ok(_) => missing(&format!("Static {name} must be positive and finite.")),
            Err(reason) => missing(reason),
        },
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SampleClock {
    pub rate_hz: f64,
    /// Absolute TAK point frame of the first sample, even on the analog grid.
    pub first_frame: i64,
    pub samples_per_point_frame: usize,
}

#[derive(Clone, Debug)]
pub struct Series<T = f32> {
    pub clock: SampleClock,
    /// Sample-major, in registry component order. Invalid rows use NaN.
    pub values: Vec<T>,
    pub component_count: usize,
    /// True when all components in the sample row are valid.
    pub valid: Vec<bool>,
}

impl<T> Series<T> {
    pub fn sample(&self, index: usize) -> Option<&[T]> {
        let start = index.checked_mul(self.component_count)?;
        self.values
            .get(start..start.checked_add(self.component_count)?)
    }

    /// Absolute TAK point frame and zero-based subsample within that frame.
    pub fn sample_position(&self, index: usize) -> Option<(i64, usize)> {
        let stride = self.clock.samples_per_point_frame;
        if index >= self.valid.len() || stride == 0 {
            return None;
        }
        let offset = i64::try_from(index / stride).ok()?;
        Some((self.clock.first_frame.checked_add(offset)?, index % stride))
    }

    pub(crate) fn with_capacity(clock: SampleClock, components: usize, samples: usize) -> Self {
        Self {
            clock,
            values: Vec::with_capacity(samples * components),
            component_count: components,
            valid: Vec::with_capacity(samples),
        }
    }

    pub(crate) fn push_row(&mut self, values: &[T], nan: T)
    where
        T: Copy + Into<f64>,
    {
        debug_assert_eq!(values.len(), self.component_count);
        let valid = values.iter().all(|&value| value.into().is_finite());
        self.valid.push(valid);
        if valid {
            self.values.extend_from_slice(values);
        } else {
            self.values
                .resize(self.values.len() + self.component_count, nan);
        }
    }
}

impl Series {
    pub(crate) fn push(&mut self, values: &[f32]) {
        self.push_row(values, f32::NAN);
    }
}

#[derive(Clone, Debug)]
pub struct RateSeries<T = f32> {
    pub analog: Series<T>,
    pub point: Series<T>,
}

impl<T> RateSeries<T> {
    pub(crate) fn point_only(point: Series<T>) -> Self {
        Self {
            analog: Series::with_capacity(point.clock, point.component_count, 0),
            point,
        }
    }
}

#[derive(Clone, Debug)]
pub struct VariableSeries<T = f32> {
    /// C3D LAB or floor coordinates, or joint-local angles.
    pub reference: RateSeries<T>,
    /// Corresponding positions or vectors in TAK axes, when applicable.
    pub tak: Option<RateSeries<T>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VariableOwner {
    Trial,
    Plate(u32),
    CombinedPlates,
    Segment(SegmentId),
    Medial(Side, Joint),
    JointCenter(&'static str),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlateSource {
    pub uid: Uid,
    pub order: u32,
    pub name: String,
}

#[derive(Clone, Debug)]
pub struct Provenance {
    pub method: &'static str,
    pub plates: Arc<[PlateSource]>,
}

#[derive(Clone, Debug)]
pub struct VariableResult<T = f32> {
    pub spec: &'static VariableSpec,
    pub owner: VariableOwner,
    pub provenance: Provenance,
    /// The error explains which required input is missing or unusable.
    pub series: Result<VariableSeries<T>, String>,
}

#[derive(Clone, Debug, Default)]
pub struct BiomechResult {
    pub markers: MarkerReport,
    pub variables: Vec<VariableResult>,
    pub missing_plate_blocks: Vec<MissingPlateBlocks>,
}

/// One warning per plate with at least one missing channel block in the requested range.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct MissingPlateBlocks {
    pub plate_order: u32,
    pub plate_name: String,
    pub missing_frame_count: usize,
    pub first_missing_frames: Vec<u32>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_path_uses_the_exact_choice_and_bypasses_discovery() {
        let inputs = BiomechInputs {
            static_path: Some(PathBuf::from("my-static.takm")),
            ..Default::default()
        };
        let resolved = resolve_static(Path::new("unparseable-motion.takm"), &inputs);
        assert!(resolved.search.is_none());
        assert_eq!(resolved.path.source, InputSource::Typed);
        assert_eq!(resolved.path.value.unwrap(), Path::new("my-static.takm"));
        let missing = resolve_static(
            Path::new("unparseable-motion.takm"),
            &BiomechInputs::default(),
        );
        assert_eq!(missing.path.source, InputSource::Missing);
        assert!(missing.path.value.is_err() && missing.search.is_some());
    }

    #[test]
    fn invalid_typed_value_has_a_reason_and_cannot_silently_use_static() {
        let invalid = resolve_measurement("width", Some(f64::NAN), Ok(80.));
        assert_eq!(invalid.source, InputSource::Missing);
        assert!(invalid.value.unwrap_err().contains("Typed width"));
        let measured = resolve_measurement("width", None, Ok(80.));
        assert_eq!(measured.source, InputSource::FromStatic);
        assert_eq!(measured.value.unwrap(), 80.);
    }

    #[test]
    fn series_keeps_absolute_frame_and_whole_row_validity() {
        let clock = SampleClock {
            rate_hz: 1000.0,
            first_frame: 101,
            samples_per_point_frame: 2,
        };
        let mut series = Series::with_capacity(clock, 2, 3);
        series.push(&[1.0, 2.0]);
        series.push(&[3.0, f32::INFINITY]);
        series.push(&[4.0, 5.0]);
        assert_eq!(series.valid, [true, false, true]);
        assert!(series.sample(1).unwrap().iter().all(|value| value.is_nan()));
        assert_eq!(series.sample_position(0), Some((101, 0)));
        assert_eq!(series.sample_position(1), Some((101, 1)));
        assert_eq!(series.sample_position(2), Some((102, 0)));
        assert_eq!(series.sample_position(3), None);
    }
}
