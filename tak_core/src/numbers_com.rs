//! Viewer COM values plus the recorded evidence behind each exported frame.
use serde_json::{json, Value};

use crate::biomech::display_com::{series_with_sources, DisplayFrame, DisplaySeries, Evidence, Unavailable};
use crate::biomech::profile;
use crate::cli_args::CommandError;
use crate::tak::{uid_hex, Take};
use crate::view_data::capture_xyz_mm;

pub(crate) struct Centre {
    series: Result<DisplaySeries, Unavailable>,
    sources: Vec<Evidence>,
}

pub(crate) fn prepare(take: &Take, scale: f32, skeleton: Option<&str>) -> Result<Centre, CommandError> {
    let selected = if let Some(key) = skeleton {
        let report = profile::inspect(take, Some(key));
        let asset = take.assets.iter().find(|asset| {
            report.selected_asset_uid.as_ref().is_some_and(|uid| uid_hex(&asset.uid) == *uid)
        }).ok_or_else(|| CommandError::Argument(format!(
            "이름이 하나인 뼈대나 뼈대 고유 번호를 지정해 주세요. ({key})"
        )))?;
        Some(asset.uid)
    } else {
        None
    };
    let mut sources = Vec::new();
    let series = series_with_sources(take, selected, scale, &|| false, Some(&mut sources))
        .ok_or_else(|| CommandError::Failure("무게중심 계산이 중단됐어요.".into()))?;
    Ok(Centre { series, sources })
}

impl Centre {
    pub(crate) fn write_row(&self, frame: i64, row: &mut Value) {
        let series = self.series.as_ref().ok();
        let index = series.and_then(|s| usize::try_from(frame.checked_sub(s.first_frame)?).ok());
        let evidence = index.and_then(|i| self.sources.get(i));
        let xyz = match series.and_then(|s| s.at(frame)) {
            Some(DisplayFrame::Position(p)) => Some(capture_xyz_mm(p)),
            _ => None,
        };
        let source = xyz.and(evidence).map(|e| {
            if e.centre_filled { "centre_filled" }
            else if e.all_recorded { "recorded" }
            else { "markers_filled" }
        });
        let reason = match &self.series {
            Err(Unavailable::MultipleSkeletons) => Some("multiple_skeletons"),
            Err(Unavailable::NoSkeleton) => Some("no_skeleton"),
            Err(Unavailable::NoTrunk) => Some("no_trunk"),
            Ok(_) if xyz.is_none() => Some("missing_markers"),
            Ok(_) => None,
        };
        let graph = series.and_then(|s| s.facing.get(index?)).map(|f| format!("{f:?}"));
        row["display_com_8_xyz_mm"] = json!(xyz);
        row["display_com_8_source"] = json!(source);
        row["display_com_8_unavailable"] = json!(reason);
        row["front_back"] = json!(series.and_then(|s| s.front_back));
        row["graph_facing"] = json!(graph);
        row["facing"] = json!(graph.filter(|_| evidence.is_some_and(|e| e.pelvis_recorded)));
    }
}
