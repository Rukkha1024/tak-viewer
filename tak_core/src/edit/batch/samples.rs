//! Translate explicit marker selections and raw frame ranges to editor operations.
use super::*;
use crate::edit::delete::{delete_samples, DeleteRequest};
use crate::edit::fill::{FillMethod, FillRequest, FillScope, NumericalFill, DEFAULT_MAX_GAP_FRAMES};
use crate::edit::smooth::{NumericalSmooth, SmoothRequest, SmoothScope, DEFAULT_UI_CUTOFF_HZ};

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum Operation {
    Delete { tracks: Vec<TrackRef>, range: [u32; 2] },
    Fill {
        tracks: Targets,
        range: Option<[u32; 2]>,
        method: Option<Method>,
        max_gap: Option<u32>,
    },
    Smooth {
        tracks: Targets,
        range: Option<[u32; 2]>,
        cutoff_hz: Option<f64>,
    },
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Method { Constant, Linear, Cubic, Pattern }

#[derive(Deserialize)]
#[serde(untagged)]
enum Targets {
    Selected(Vec<TrackRef>),
    Keyword(String),
}

impl Targets {
    fn resolve(self, s: &DocumentSnapshot, report: &mut Report) -> Result<(EditSelection, bool), String> {
        let mut selection = EditSelection::default();
        match self {
            Self::Keyword(word) if word == "all" => {
                for &uid in s.track_order() {
                    report.include(uid);
                }
                Ok((selection, true))
            }
            Self::Keyword(word) => Err(format!("tracks: {word:?} 대신 목록이나 \"all\"을 입력하세요.")),
            Self::Selected(tracks) => {
                for track in tracks {
                    let uid = report.resolve(s, &track)?;
                    if !selection.selected.insert(uid) {
                        return Err(format!("같은 마커를 두 번 선택했어요. {}", crate::tak::uid_hex(&uid)));
                    }
                    selection.order.push(uid);
                }
                selection.primary = Some(*selection.order.last().ok_or("마커를 선택해 주세요.")?);
                Ok((selection, false))
            }
        }
    }
}

pub(super) fn prepare(
    s: &DocumentSnapshot,
    row: Value,
    report: &mut Report,
) -> Result<Option<EditPatch>, String> {
    let operation: Operation = serde_json::from_value(row).map_err(|e| e.to_string())?;
    let error = |e: EditError| e.to_string();
    match operation {
        Operation::Delete { tracks, range: bounds } => {
            let (selection, _) = Targets::Selected(tracks).resolve(s, report)?;
            let AffectedFrames { first, last } = range(s, Some(bounds))?;
            // Walk observed samples only. Use u64 for the sentinel beyond u32::MAX.
            for &uid in &selection.selected {
                let samples = &s.track(&uid).ok_or("마커를 찾을 수 없어요.")?.samples;
                let start = samples.partition_point(|p| p.frame() < first);
                let mut next = u64::from(first);
                for frame in samples[start..].iter().map(|p| p.frame()).take_while(|&f| f <= last)
                    .map(u64::from).chain(std::iter::once(u64::from(last) + 1))
                {
                    if next < frame {
                        report.skip(uid, next as u32, (frame - 1) as u32, "지울 점이 없어요.");
                    }
                    next = frame + 1;
                }
            }
            let request = DeleteRequest { selection, range: Some((first, last)), current_frame: first };
            Ok(delete_samples(s, &request).map_err(error)?.patch)
        }
        Operation::Fill { tracks, range: bounds, method, max_gap } => {
            let (selection, all) = tracks.resolve(s, report)?;
            let scope = match (all, bounds.is_some()) {
                (false, true) => FillScope::Selected,
                (false, false) => FillScope::All,
                (true, false) => FillScope::Everything,
                (true, true) => return Err("전체 마커 채우기는 프레임 범위를 지정할 수 없어요.".into()),
            };
            let method = match method.unwrap_or(Method::Cubic) {
                Method::Constant => FillMethod::Constant,
                Method::Linear => FillMethod::Linear,
                Method::Cubic => FillMethod::Cubic,
                Method::Pattern => FillMethod::PatternBased,
            };
            let request = FillRequest::for_scope(
                s, method, scope, bounds.map(Into::into), max_gap.unwrap_or(DEFAULT_MAX_GAP_FRAMES), selection,
            ).map_err(error)?;
            let outcome = NumericalFill.fill_detailed(s, &request).map_err(error)?;
            for gap in outcome.skipped {
                report.skip(gap.uid, gap.first, gap.last, gap.reason);
            }
            Ok(outcome.patch)
        }
        Operation::Smooth { tracks, range: bounds, cutoff_hz } => {
            let (selection, all) = tracks.resolve(s, report)?;
            let scope = match (all, bounds.is_some()) {
                (false, true) => SmoothScope::Selection,
                (false, false) => SmoothScope::Track,
                (true, true) => SmoothScope::AllInRange,
                (true, false) => SmoothScope::AllTracks,
            };
            let rate = s.pattern_source().ok_or("파일의 프레임 속도를 확인할 수 없어요.")?.fps;
            let request = SmoothRequest::for_scope(
                s, scope, bounds.map(Into::into), cutoff_hz.unwrap_or(DEFAULT_UI_CUTOFF_HZ), rate, selection,
            ).map_err(error)?;
            let outcome = NumericalSmooth.smooth_detailed(s, &request).map_err(error)?;
            for run in outcome.skipped {
                report.skip(run.uid, run.first.max(request.range.0), run.last.min(request.range.1), run.reason);
            }
            Ok(outcome.patch)
        }
    }
}
