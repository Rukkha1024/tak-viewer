//! Walking marker bindings and virtual point diagnostics.

use crate::tak::{Take, Trajectory};

use super::super::inputs::{BiomechInputs, SampleClock, StaticMeasurements};
use super::super::profile::{self, ProfileReport, Selection};
use super::super::roles::{
    frames_present, BoundRoles, MarkerBinding, MarkerReport, MarkerSource, Role,
};
use super::extras;
use super::{track_bound, Fits, Joint, MedialSource, ModelCalibration, Side, TrackedModel};

pub struct WalkingMarkers<'a> {
    bound: BoundRoles<'a>,
    inputs: &'a BiomechInputs,
    pub report: MarkerReport,
}

impl<'a> WalkingMarkers<'a> {
    pub fn new(take: &'a Take, inputs: &'a BiomechInputs) -> Self {
        let selection = profile::select(take, Selection::Walking(inputs.skeleton.as_deref()));
        Self {
            bound: BoundRoles::new(take, &inputs.markers, selection),
            inputs,
            report: MarkerReport::default(),
        }
    }

    pub fn track<'model>(
        &self,
        calibration: &'model ModelCalibration,
    ) -> Result<TrackedModel<'model>, String> {
        track_bound(calibration, &self.bound, Fits::Everything, false, &|| false)
    }

    /// Joint angles reuse the pelvis. Only bars need head and thorax too.
    pub(crate) fn track_angles<'model>(
        &self,
        calibration: &'model ModelCalibration,
        bars: bool,
        manual: bool,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<TrackedModel<'model>, String> {
        let fits = if bars { Fits::Bars } else { Fits::Angles };
        track_bound(calibration, &self.bound, fits, manual, cancelled)
    }

    pub(crate) fn profile_reason(&self) -> Option<&str> {
        self.profile().reason.as_deref()
    }

    pub fn profile(&self) -> &ProfileReport {
        &self.bound.profile_report
    }

    /// Select a matching static asset using the already selected walking Skeleton.
    pub fn calibrate_static(
        &self,
        static_take: &Take,
        measurements: StaticMeasurements,
    ) -> Result<ModelCalibration, ProfileReport> {
        let walking = self.bound.selected.ok_or_else(|| self.profile().clone())?;
        super::calibrate_using(
            static_take,
            self.inputs,
            measurements,
            Selection::Static(walking),
        )
    }

    pub(crate) fn match_static(
        &self,
        calibration: &ModelCalibration,
        manual: bool,
    ) -> Result<&'static str, String> {
        calibration.match_walking(&self.bound, manual)
    }

    /// Record walking marker bindings and virtual diagnostics across the take.
    pub fn resolve(
        &mut self,
        calibration: Option<&ModelCalibration>,
        tracked: Option<&TrackedModel<'_>>,
        unavailable: Option<&str>,
    ) {
        self.report = calibration.map_or_else(MarkerReport::default, |model| model.markers.clone());
        self.report.walking_profile = Some(self.bound.profile_report.clone());
        if let Some(model) = calibration {
            match self.match_static(model, false) {
                Ok(method) => self.report.static_match = Some(method),
                Err(reason) => self.report.static_match_reason = Some(reason),
            }
        }
        let unavailable = unavailable.unwrap_or("No tracked static model is available.");
        let extra_report = tracked
            .is_none()
            .then(|| extras::unavailable(&self.bound, &self.inputs.extra_segments, unavailable));
        let extra_report = tracked
            .map(|model| &model.extra_report)
            .or(extra_report.as_ref())
            .expect("extra report from either path");
        self.report.extras.clone_from(&extra_report.rows);
        self.report
            .extra_assignment_issues
            .clone_from(&extra_report.assignment_issues);
        for &role in Role::ALL {
            let row = self.report.row(role);
            row.designated_display_name = self.inputs.markers.get(role).map(str::to_owned);
            row.walking_slot_default = self.bound.slot_default(role);
            let designated = self.inputs.markers.get(role).is_some();
            if calibration.is_none() {
                row.static_reason = Some(unavailable.to_owned());
                row.static_source = Some(if designated {
                    MarkerSource::Designated
                } else if role.spec().default_display_name.is_some() {
                    MarkerSource::Default
                } else {
                    MarkerSource::StaticGeometry
                });
            }
            if role.spec().default_display_name.is_none() {
                continue;
            }
            row.source = if designated {
                Some(MarkerSource::Designated)
            } else {
                Some(MarkerSource::Default)
            };
            row.walking_reason = self.bound.reason(role, &self.inputs.markers);
            if let Some(track) = self.bound.get(role).track() {
                record_track(row, track);
            }
        }

        for side in Side::ALL {
            for joint in Joint::ALL {
                let row = self.report.row(Role::medial(side, joint));
                row.source = Some(MarkerSource::Virtual);
                let Some(model) = tracked else {
                    row.walking_reason = Some(unavailable.to_owned());
                    continue;
                };
                match model.calibration.medial_source(side, joint) {
                    Ok(source) => {
                        if source == MedialSource::TypedWidth {
                            row.source = Some(MarkerSource::TypedWidth);
                        }
                        row.frames_present = (0..model.frame_count())
                            .filter(|&index| model.virtual_medial_lab(side, joint, index).is_some())
                            .count();
                    }
                    Err(reason) => row.walking_reason = Some(reason.to_owned()),
                }
            }
        }
    }
}

fn record_track(row: &mut MarkerBinding, track: &Trajectory) {
    row.walking_display_name = Some(track.name.clone());
    row.walking_uid = Some(crate::tak::uid_hex(&track.uid));
    row.frames_present = frames_present(track);
}

pub(in crate::biomech) fn point_clock(
    take: &Take,
) -> Result<(SampleClock, u32, u32, usize), String> {
    let first = u32::try_from(take.start_frame).map_err(|_| "Invalid first point frame.")?;
    let last = u32::try_from(take.end_frame).map_err(|_| "Invalid last point frame.")?;
    if first > last || !take.frame_rate.is_finite() || take.frame_rate <= 0. {
        return Err("Invalid walking point rate or frame range.".into());
    }
    let count = usize::try_from(u64::from(last) - u64::from(first) + 1)
        .map_err(|_| "Point frame count does not fit in memory.")?;
    let clock = SampleClock {
        rate_hz: take.frame_rate,
        first_frame: first.into(),
        samples_per_point_frame: 1,
    };
    Ok((clock, first, last, count))
}
