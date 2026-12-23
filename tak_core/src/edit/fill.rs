//! Atomic gap filling for one editable document. Run on a worker thread.
use super::{
    AffectedFrames, DocumentSnapshot, EditError, EditPatch, EditResult, EditSelection, RawSample,
    RawTrack, TrackChange, changed_text,
};
use crate::tak::Uid;
use std::collections::HashSet;
use std::sync::Arc;

#[doc(hidden)]
pub use super::pattern;
#[path = "pattern/document_fill.rs"]
mod document_fill;
pub use document_fill::PreparedPattern;

pub const DEFAULT_MAX_GAP_FRAMES: u32 = 1000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FillMethod {
    Constant,
    Linear,
    Cubic,
    PatternBased,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FillScope {
    Selected,
    All,
    Everything,
}
#[derive(Clone, Debug)]
pub struct FillRequest {
    pub method: FillMethod,
    pub targets: Vec<Uid>,
    pub range: (u32, u32),
    pub max_gap: u32,
    pub selection: EditSelection,
}
impl FillRequest {
    /// Resolve the UI scope against this document, retaining its original marker order.
    pub fn for_scope(
        input: &DocumentSnapshot,
        method: FillMethod,
        scope: FillScope,
        range: Option<(u32, u32)>,
        max_gap: u32,
        selection: EditSelection,
    ) -> Result<Self, EditError> {
        let doc = input.input().ok_or(EditError::NotLoaded)?;
        if method == FillMethod::PatternBased && scope == FillScope::Everything {
            return Err(EditError::Other(
                "Pattern Fill Everything is disabled".into(),
            ));
        }
        let actual_range = if scope == FillScope::Selected {
            range.ok_or_else(|| EditError::Other("Fill Selected requires a range".into()))?
        } else {
            (doc.first_frame, doc.last_frame)
        };
        if scope != FillScope::Everything
            && selection
                .selected
                .iter()
                .any(|id| input.track(id).is_none())
        {
            return Err(EditError::Other(
                "Selected marker is not in the active document".into(),
            ));
        }
        let chosen: Vec<_> = input
            .track_order()
            .iter()
            .copied()
            .filter(|id| scope == FillScope::Everything || selection.selected.contains(id))
            .collect();
        if chosen.is_empty() {
            return Err(EditError::Other("Select at least one marker".into()));
        }
        Ok(Self {
            method,
            targets: chosen,
            range: actual_range,
            max_gap,
            selection,
        })
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FillSkip {
    pub uid: Uid,
    pub first: u32,
    pub last: u32,
    pub reason: String,
}
#[derive(Clone, Debug)]
pub struct FillOutcome {
    pub patch: Option<EditPatch>,
    pub result: EditResult,
    pub skipped: Vec<FillSkip>,
}

/// Compatibility contract. Use `fill_detailed` to retain skip reasons even when no patch exists.
pub trait FillOperations {
    fn fill(
        &self,
        input: &DocumentSnapshot,
        request: &FillRequest,
    ) -> Result<Option<EditPatch>, EditError>;
}
#[derive(Clone, Copy, Debug, Default)]
pub struct NumericalFill;
impl FillOperations for NumericalFill {
    fn fill(
        &self,
        input: &DocumentSnapshot,
        request: &FillRequest,
    ) -> Result<Option<EditPatch>, EditError> {
        Ok(self.fill_detailed(input, request)?.patch)
    }
}

fn point(sample: RawSample) -> Result<[f64; 3], &'static str> {
    let p = sample.xyz().map(f64::from);
    if p.iter().all(|v| v.is_finite()) {
        Ok(p)
    } else {
        Err("non-finite input")
    }
}
fn sample_at(track: &RawTrack, frame: u32) -> Option<RawSample> {
    track
        .samples
        .binary_search_by_key(&frame, |s| s.frame())
        .ok()
        .map(|i| track.samples[i])
}
fn packed(frame: u32, p: [f64; 3]) -> Result<RawSample, &'static str> {
    if !p.iter().all(|v| v.is_finite()) {
        return Err("non-finite result");
    }
    let out = p.map(|v| v as f32);
    if !out.iter().all(|v| v.is_finite()) {
        return Err("result exceeds float32 range");
    }
    Ok(RawSample::new(frame, out))
}
fn validate_request(
    input: &DocumentSnapshot,
    request: &FillRequest,
) -> Result<(), EditError> {
    let doc = input.input().ok_or(EditError::NotLoaded)?;
    if request.range.0 > request.range.1
        || request.range.0 < doc.first_frame
        || request.range.1 > doc.last_frame
    {
        return Err(EditError::InvalidRange);
    }
    if request.max_gap == 0 {
        return Err(EditError::Other("Max. Gap Size must be positive".into()));
    }
    if request.targets.is_empty() {
        return Err(EditError::Other("Select at least one marker".into()));
    }
    let mut seen = HashSet::new();
    for uid in &request.targets {
        if !seen.insert(*uid) {
            return Err(EditError::DuplicateUid);
        }
        if input.track(uid).is_none() {
            return Err(EditError::Other(
                "Target is not in the active document".into(),
            ));
        }
    }
    Ok(())
}

impl NumericalFill {
    /// Build at most one atomic patch. Every skipped intersecting gap has an explicit reason.
    pub fn fill_detailed(
        &self,
        input: &DocumentSnapshot,
        request: &FillRequest,
    ) -> Result<FillOutcome, EditError> {
        self.fill_detailed_with_patch_events(input, request, |_| {})
    }

    /// Same fill path with phase boundaries for the viewer action benchmark.
    #[doc(hidden)]
    pub fn fill_detailed_with_patch_events(
        &self,
        input: &DocumentSnapshot,
        request: &FillRequest,
        patch_event: impl FnMut(bool),
    ) -> Result<FillOutcome, EditError> {
        self.fill_with_preparation(input, request, None, None, patch_event)
    }

    /// Reuse worker-prepared observations if they match the current document exactly.
    pub fn fill_with_preparation(
        &self,
        input: &DocumentSnapshot,
        request: &FillRequest,
        prepared: Option<&PreparedPattern>,
        profile: Option<&mut pattern::Profile>,
        mut patch_event: impl FnMut(bool),
    ) -> Result<FillOutcome, EditError> {
        validate_request(input, request)?;
        if request.method == FillMethod::PatternBased {
            return document_fill::fill(input, request, prepared, profile, patch_event);
        }
        let doc = input.input().ok_or(EditError::NotLoaded)?;
        let (lo, hi) = request.range;
        let mut skipped = Vec::new();
        let mut changes = Vec::new();
        let mut result = EditResult::default();
        let mut affected: Option<(u32, u32)> = None;
        for uid in &request.targets {
            let track = input.track(uid).expect("validated target");
            let mut additions = Vec::new();
            // u64 cursor permits a take ending at u32::MAX without wrapping.
            let mut cursor = u64::from(doc.first_frame);
            for next in track
                .samples
                .iter()
                .map(|s| u64::from(s.frame()))
                .chain(std::iter::once(u64::from(doc.last_frame) + 1))
            {
                if next > cursor {
                    let a = cursor as u32;
                    let b = (next - 1) as u32;
                    if b >= lo && a <= hi {
                        let size = u64::from(b) - u64::from(a) + 1;
                        let rejected = if a < lo || b > hi {
                            Some("gap not wholly inside selection")
                        } else if size > u64::from(request.max_gap) {
                            Some("gap exceeds Max. Gap Size")
                        } else if a == doc.first_frame || b == doc.last_frame {
                            Some("boundary gap has no two-sided anchors")
                        } else if !track.records.serialization_verified {
                            Some("marker layout is not verified for editing")
                        } else {
                            None
                        };
                        let pending = match rejected {
                            Some(reason) => Err(reason),
                            None => interpolate_gap(track, a, b, request.method),
                        };
                        match pending {
                            Ok(samples) => {
                                result.gaps += 1;
                                result.samples += samples.len();
                                affected = Some(match affected {
                                    Some((first, last)) => (first.min(a), last.max(b)),
                                    None => (a, b),
                                });
                                additions.extend(samples);
                            }
                            Err(reason) => skipped.push(FillSkip {
                                uid: *uid,
                                first: a,
                                last: b,
                                reason: reason.into(),
                            }),
                        }
                    }
                }
                cursor = next + 1;
            }
            if !additions.is_empty() {
                let mut samples = track.samples.to_vec();
                samples.extend(additions);
                samples.sort_unstable_by_key(|s| s.frame());
                let mut after = (**track).clone();
                after.samples = samples.into();
                changes.push(TrackChange {
                    uid: *uid,
                    before: Some(track.clone()),
                    after: Some(Arc::new(after)),
                });
                result.tracks += 1;
            }
        }
        result.skipped = skipped.len();
        result.message = format!(
            "Fill · {:?} · {}{} gaps · {} frames · {} skipped",
            request.method, if changes.len() == 1 { format!("{} · ", changed_text(&changes)) } else { String::new() },
            result.gaps, result.samples, result.skipped
        );
        let patch = match affected {
            Some((first, last)) => {
                patch_event(true);
                let patch = EditPatch::prepare(
                    input,
                    changes,
                    request.selection.clone(),
                    request.selection.clone(),
                    AffectedFrames { first, last },
                    result.clone(),
                )?;
                patch_event(false);
                Some(patch)
            }
            None => None,
        };
        Ok(FillOutcome {
            patch,
            result,
            skipped,
        })
    }
}

/// Natural spline with Python's exact anchor choice and tridiagonal solve.
fn spline(xs: &[f64], ys: &[f64], query: f64) -> f64 {
    let n = xs.len();
    let h: Vec<_> = xs.windows(2).map(|w| w[1] - w[0]).collect();
    let mut second = vec![0.0; n];
    let (mut diag, mut rhs, mut upper): (Vec<f64>, Vec<f64>, Vec<f64>) = (vec![], vec![], vec![]);
    for i in 1..n - 1 {
        let mut d = 2.0 * (h[i - 1] + h[i]);
        let mut r = 6.0 * ((ys[i + 1] - ys[i]) / h[i] - (ys[i] - ys[i - 1]) / h[i - 1]);
        if !diag.is_empty() {
            let scale = h[i - 1] / diag[diag.len() - 1];
            d -= scale * upper[upper.len() - 1];
            r -= scale * rhs[rhs.len() - 1];
        }
        diag.push(d);
        rhs.push(r);
        upper.push(h[i]);
    }
    for j in (0..diag.len()).rev() {
        second[j + 1] = (rhs[j] - upper[j] * second[j + 2]) / diag[j];
    }
    let i = (0..n - 1)
        .find(|&i| xs[i] <= query && query <= xs[i + 1])
        .expect("query lies between anchors");
    let width = h[i];
    let a = (xs[i + 1] - query) / width;
    let b = (query - xs[i]) / width;
    a * ys[i]
        + b * ys[i + 1]
        + ((a.powi(3) - a) * second[i] + (b.powi(3) - b) * second[i + 1]) * width.powi(2) / 6.0
}
fn cubic_point(track: &RawTrack, a: u32, b: u32, frame: u32) -> Result<[f64; 3], &'static str> {
    let anchors: Vec<_> = [
        a.checked_sub(2),
        a.checked_sub(1),
        b.checked_add(1),
        b.checked_add(2),
    ]
    .into_iter()
    .flatten()
    .filter_map(|f| sample_at(track, f).map(|s| (f, s)))
    .collect();
    if anchors.len() < 2 {
        return Err("missing spline anchors");
    }
    let xs: Vec<_> = anchors.iter().map(|(f, _)| f64::from(*f)).collect();
    let points: Vec<_> = anchors
        .iter()
        .map(|(_, s)| point(*s))
        .collect::<Result<_, _>>()?;
    Ok(std::array::from_fn(|axis| {
        spline(
            &xs,
            &points.iter().map(|p| p[axis]).collect::<Vec<_>>(),
            f64::from(frame),
        )
    }))
}
fn interpolate_gap(track: &RawTrack, a: u32, b: u32, method: FillMethod) -> Result<Vec<RawSample>, &'static str> {
    if method == FillMethod::Cubic {
        return (a..=b).map(|f| packed(f, cubic_point(track, a, b, f)?)).collect();
    }
    // Boundary gaps were excluded before dispatch.
    let anchor = |frame| point(sample_at(track, frame).ok_or("missing spline anchors")?);
    let left = anchor(a - 1)?;
    let right = anchor(b + 1)?;
    (a..=b).map(|frame| {
        let t = f64::from(frame - a + 1) / f64::from(b - a + 2);
        let xyz = match method {
            FillMethod::Constant => left,
            FillMethod::Linear => std::array::from_fn(|i| left[i] + t * (right[i] - left[i])),
            FillMethod::Cubic | FillMethod::PatternBased => unreachable!(),
        };
        packed(frame, xyz)
    }).collect()
}


#[cfg(test)]
mod tests {
    use super::super::{DocumentInput, EditDocument, RecordBytes};
    use super::*;
    use std::path::PathBuf;
    fn uid(n: u8) -> Uid {
        [n; 16]
    }
    fn track(
        n: u8,
        frames: impl IntoIterator<Item = u32>,
        f: impl Fn(u32) -> [f32; 3],
    ) -> RawTrack {
        RawTrack {
            uid: uid(n),
            name: format!("marker{n}"),
            label: None,
            records: RecordBytes {
                node: Arc::from([]),
                translation_header: Arc::from([]),
                serialization_verified: true,
            },
            samples: frames
                .into_iter()
                .map(|frame| RawSample::new(frame, f(frame)))
                .collect::<Vec<_>>()
                .into(),
        }
    }
    fn document(tracks: Vec<RawTrack>, first: u32, last: u32) -> EditDocument {
        let input = DocumentInput {
            streams: Arc::from([]),
            nodes_prefix: Arc::from([]),
            channels_prefix: Arc::from([]),
            tracks,
            labels: vec![],
            first_frame: first,
            last_frame: last,
        };
        let mut doc = EditDocument::unloaded(PathBuf::from("fixture.tak"));
        let prepared = super::super::PreparedInput::new(input)
            .unwrap()
            .with_pattern_source(100.0, vec![uid(7)]);
        doc.install_prepared(doc.revision(), prepared).unwrap();
        doc
    }
    fn request(
        method: FillMethod,
        targets: Vec<Uid>,
        range: (u32, u32),
        max_gap: u32,
    ) -> FillRequest {
        FillRequest {
            method,
            targets,
            range,
            max_gap,
            selection: EditSelection::default(),
        }
    }
    fn pts(doc: &DocumentSnapshot, id: Uid) -> Vec<RawSample> {
        doc.track(&id).unwrap().samples.to_vec()
    }
    #[test]
    fn cubic_partial_success_is_one_reversible_patch_and_preserves_raw_samples() {
        let t1 = track(1, [0, 1, 4, 5, 6, 7, 8, 9], |f| {
            [f as f32, 2.0 * f as f32, 3.0]
        });
        let t2 = track(2, [0, 1, 6, 7, 8, 9], |f| [f as f32, 0.0, 0.0]);
        let mut doc = document(vec![t1, t2], 0, 9);
        let before = doc.snapshot();
        let out = NumericalFill
            .fill_detailed(
                &before,
                &request(FillMethod::Cubic, vec![uid(1), uid(2)], (2, 5), 3),
            )
            .unwrap();
        assert_eq!(
            (
                out.result.tracks,
                out.result.gaps,
                out.result.samples,
                out.result.skipped
            ),
            (1, 1, 2, 1)
        );
        assert!(out.skipped[0].reason.contains("Max"));
        let patch = out.patch.unwrap();
        doc.apply(&patch, true).unwrap();
        let after = doc.snapshot();
        let result = pts(&after, uid(1));
        assert_eq!(
            result.iter().map(|s| s.frame()).collect::<Vec<_>>(),
            (0..10).collect::<Vec<_>>()
        );
        for s in pts(&before, uid(1)) {
            assert_eq!(sample_at(after.track(&uid(1)).unwrap(), s.frame()), Some(s));
        }
        assert_eq!(
            sample_at(after.track(&uid(1)).unwrap(), 2).unwrap().xyz(),
            [2.0, 4.0, 3.0]
        );
        assert_eq!(pts(&after, uid(2)), pts(&before, uid(2)));
        doc.apply(&patch, false).unwrap();
        assert_eq!(pts(&doc.snapshot(), uid(1)), pts(&before, uid(1)));
        doc.apply(&patch, true).unwrap();
        assert_eq!(pts(&doc.snapshot(), uid(1)), result);
    }
    #[test]
    fn edit1214_probe29_constant_and_linear_samples_and_undo() {
        for (method, expected) in [
            (FillMethod::Constant, [[0., 2., 4.], [0., 2., 4.]]),
            (FillMethod::Linear, [[1., 1., 4.], [2., 0., 4.]]),
        ] {
            let t = track(1, [0, 3], |f| [f as f32, 2. - f as f32, 4.]);
            let mut doc = document(vec![t], 0, 3);
            let before = doc.snapshot();
            let out = NumericalFill.fill_detailed(&before, &request(method, vec![uid(1)], (1, 2), 2)).unwrap();
            let patch = out.patch.unwrap();
            doc.apply(&patch, true).unwrap();
            let samples = pts(&doc.snapshot(), uid(1));
            assert_eq!([samples[1].xyz(), samples[2].xyz()], expected);
            doc.apply(&patch, false).unwrap();
            assert_eq!(pts(&doc.snapshot(), uid(1)), pts(&before, uid(1)));
        }
    }
    #[test]
    fn edit1214_probe09_default_accepts_1000_and_skips_1001() {
        let t = track(1, [0, 1001, 2003], |f| [f as f32, 1., 2.]);
        let doc = document(vec![t], 0, 2003);
        let req = request(FillMethod::Cubic, vec![uid(1)], (0, 2003), DEFAULT_MAX_GAP_FRAMES);
        let out = NumericalFill.fill_detailed(&doc.snapshot(), &req).unwrap();
        assert_eq!((out.result.samples, out.result.skipped), (1000, 1));
        assert_eq!((out.skipped[0].first, out.skipped[0].last), (1002, 2002));
    }

    #[test]
    fn edit1214_probe09_cubic_honors_raised_limit_selection_and_boundary_gaps() {
        let t = track(1, [1, 77, 154], |f| [f as f32, 0.0, 0.0]);
        let doc = document(vec![t], 0, 155);
        let snap = doc.snapshot();
        let out = NumericalFill
            .fill_detailed(
                &snap,
                &request(FillMethod::Cubic, vec![uid(1)], (0, 155), 100),
            )
            .unwrap();
        assert_eq!(
            (out.result.gaps, out.result.samples, out.result.skipped),
            (2, 151, 2)
        );
        assert_eq!(
            out.skipped
                .iter()
                .filter(|s| s.reason.contains("boundary"))
                .count(),
            2
        );
        let out = NumericalFill
            .fill_detailed(
                &snap,
                &request(FillMethod::Cubic, vec![uid(1)], (3, 20), 75),
            )
            .unwrap();
        assert!(out.patch.is_none());
        assert_eq!(out.result.skipped, 1);
        assert!(out.skipped[0].reason.contains("wholly"));
        let out = NumericalFill
            .fill_detailed(
                &snap,
                &request(FillMethod::Cubic, vec![uid(1)], (2, 76), 74),
            )
            .unwrap();
        assert!(out.patch.is_none());
        assert_eq!(out.result.skipped, 1);
    }
    #[test]
    fn two_anchors_are_linear_and_unverified_or_nonfinite_are_skipped() {
        let t = track(1, [0, 4], |f| [f as f32, -(f as f32), 1.0]);
        let doc = document(vec![t], 0, 4);
        let out = NumericalFill
            .fill_detailed(
                &doc.snapshot(),
                &request(FillMethod::Cubic, vec![uid(1)], (0, 4), 3),
            )
            .unwrap();
        let after = out.patch.unwrap().after_snapshot();
        assert_eq!(
            sample_at(after.track(&uid(1)).unwrap(), 2).unwrap().xyz(),
            [2.0, -2.0, 1.0]
        );
        let mut t = track(2, [0, 4], |f| [f as f32, 0.0, 0.0]);
        t.records.serialization_verified = false;
        let t3 = track(3, [0, 4], |f| {
            [if f == 0 { f32::NAN } else { 0.0 }, 0.0, 0.0]
        });
        let doc = document(vec![t, t3], 0, 4);
        let out = NumericalFill
            .fill_detailed(
                &doc.snapshot(),
                &request(FillMethod::Cubic, vec![uid(2), uid(3)], (0, 4), 3),
            )
            .unwrap();
        assert!(out.patch.is_none());
        assert_eq!(out.result.skipped, 2);
    }

    #[test]
    fn scope_construction_and_validation() {
        let doc = document(
            vec![
                track(1, [0, 2], |_| [0.0; 3]),
                track(2, [0, 1, 2], |_| [0.0; 3]),
            ],
            0,
            2,
        );
        let snap = doc.snapshot();
        let mut selection = EditSelection::default();
        selection.selected.extend([uid(1), uid(2)]);
        selection.primary = Some(uid(1));
        let selected = FillRequest::for_scope(
            &snap,
            FillMethod::Cubic,
            FillScope::Selected,
            Some((1, 1)),
            75,
            selection.clone(),
        )
        .unwrap();
        assert_eq!(selected.targets, vec![uid(1), uid(2)]);
        assert_eq!(selected.range, (1, 1));
        let all = FillRequest::for_scope(
            &snap,
            FillMethod::PatternBased,
            FillScope::All,
            Some((1, 1)),
            75,
            selection.clone(),
        )
        .unwrap();
        assert_eq!(all.targets, vec![uid(1), uid(2)]);
        assert_eq!(all.range, (0, 2));
        assert!(FillRequest::for_scope(
            &snap,
            FillMethod::PatternBased,
            FillScope::Everything,
            None,
            75,
            selection.clone()
        )
        .is_err());
        assert!(FillRequest::for_scope(
            &snap,
            FillMethod::Cubic,
            FillScope::Selected,
            None,
            75,
            selection
        )
        .is_err());
        assert!(NumericalFill
            .fill(
                &snap,
                &request(FillMethod::Cubic, vec![uid(1), uid(1)], (0, 2), 1)
            )
            .is_err());
        assert!(NumericalFill
            .fill(
                &snap,
                &request(FillMethod::Cubic, vec![uid(1)], (0, 2), 0)
            )
            .is_err());
        assert!(NumericalFill
            .fill(
                &snap,
                &request(FillMethod::Cubic, vec![uid(1)], (0, 3), 1)
            )
            .is_err());
    }


    #[test]
    fn empty_track_and_last_representable_frame_do_not_overflow() {
        let empty = track(1, [], |_| [0.0; 3]);
        let doc = document(vec![empty], 0, 9);
        let out = NumericalFill
            .fill_detailed(
                &doc.snapshot(),
                &request(FillMethod::Cubic, vec![uid(1)], (0, 9), 10),
            )
            .unwrap();
        assert!(out.patch.is_none());
        assert_eq!(out.result.skipped, 1);
        assert!(out.skipped[0].reason.contains("boundary"));
        let last = u32::MAX;
        let edge = track(2, [last - 2, last], |f| {
            [if f == last { 2.0 } else { 0.0 }, 0.0, 0.0]
        });
        let doc = document(vec![edge], last - 2, last);
        let out = NumericalFill
            .fill_detailed(
                &doc.snapshot(),
                &request(FillMethod::Cubic, vec![uid(2)], (last - 2, last), 1),
            )
            .unwrap();
        let post = out.patch.unwrap().after_snapshot();
        assert_eq!(
            sample_at(post.track(&uid(2)).unwrap(), last - 1)
                .unwrap()
                .xyz(),
            [1.0, 0.0, 0.0]
        );
    }

    #[test]
    fn pattern_uses_one_snapshot_for_mixed_targets_and_clips_at_range_edges() {
        let path = |f: u32, y: f32| [f as f32 * 0.005, y, 0.0];
        let mut set = track(1, (4..80).filter(|&f| f != 30), |f| path(f, 0.03));
        set.label = Some(super::super::LabelKey { parent: uid(7), slot: 1 });
        let mut extra = track(2, (0..76).filter(|&f| f != 30), |f| path(f, 0.08));
        extra.label = Some(super::super::LabelKey { parent: uid(7), slot: -1 });
        let reference = track(3, (0..80).filter(|&f| f != 30), |f| path(f, 0.0));
        let mut doc = document(vec![set, extra, reference], 0, 79);
        let before = doc.snapshot();
        let mut request = request(FillMethod::PatternBased, vec![uid(2), uid(1)], (1, 78), 75);
        request.selection.selected.extend([uid(1), uid(2)]);
        request.selection.order.extend([uid(2), uid(1)]);
        request.selection.primary = Some(uid(1));
        let first = NumericalFill.fill_detailed(&before, &request).unwrap();
        let prepared = PreparedPattern::new(&before).unwrap().unwrap();
        let ready = NumericalFill
            .fill_with_preparation(&before, &request, Some(&prepared), None, |_| {}).unwrap();
        assert_eq!(ready.result, first.result);
        assert_eq!(ready.skipped, first.skipped);
        assert_eq!(ready.patch.unwrap().changes, first.patch.as_ref().unwrap().changes);
        let repeated = NumericalFill
            .fill_with_preparation(&before, &request, Some(&prepared), None, |_| {}).unwrap();
        assert_eq!(repeated.result, first.result);
        assert_eq!(repeated.skipped, first.skipped);
        assert_eq!(repeated.patch.unwrap().changes, first.patch.as_ref().unwrap().changes);
        assert_eq!((first.result.tracks, first.result.samples, first.result.skipped), (2, 6, 2));
        // The largest estimate says whose gap it is, by name and written frames.
        let name = |id| before.track(&uid(id)).unwrap().name.clone();
        let worst = first.result.message.split("가장 큰 오차 추정 ").nth(1).unwrap();
        assert!(worst.ends_with(" mm") && [format!("{} 1–3 ", name(1)), format!("{} 76–78 ", name(2))]
            .iter().any(|place| worst.starts_with(place)), "{}", first.result.message);
        let patch = first.patch.unwrap();
        assert_eq!(patch.selection_before, patch.selection_after);
        let after = patch.after_snapshot();
        for (target, filled, clipped) in [(uid(1), 1..4, 0), (uid(2), 76..79, 79)] {
            let track = after.track(&target).unwrap();
            assert!(sample_at(track, 30).is_none(), "frame with every marker missing");
            assert!(sample_at(track, clipped).is_none());
            for frame in filled {
                let actual = sample_at(track, frame).unwrap().xyz();
                let expected = path(frame, if target == uid(1) { 0.03 } else { 0.08 });
                for (a, b) in actual.into_iter().zip(expected) {
                    assert!((a - b).abs() < 1e-6, "frame {frame}, {actual:?}");
                }
            }
        }
        request.targets.reverse();
        request.selection.order.reverse();
        request.selection.primary = Some(uid(2));
        let reverse = NumericalFill.fill_detailed(&before, &request).unwrap().patch.unwrap();
        assert_eq!(patch.changes, reverse.changes);
        doc.apply(&patch, true).unwrap();
        assert!(!prepared.matches(&doc.snapshot()));
        let updated = PreparedPattern::new(&doc.snapshot()).unwrap().unwrap();
        assert!(updated.matches(&doc.snapshot()));
        doc.apply(&patch, false).unwrap();
        assert_eq!(doc.revision(), before.revision());
        assert!(!updated.matches(&doc.snapshot()));
        assert!(prepared.matches(&doc.snapshot()));
    }

    #[test]
    fn pattern_long_document_gate_preserves_prepared_bits_and_mixed_targets() {
        use crate::edit::pattern::{long, Profile};
        let parent = uid(100);
        let hide = |index| match index {
            0 => 100..400,
            2 | 39 => 100..500,
            _ => 0..0,
        };
        let mut tracks = (0..40).map(|i| {
            let mut t = track(i as u8 + 1, (0..840).filter(|f| !hide(i).contains(f)), |f| {
                let phase = f as f32 * 0.014;
                let offset = i as f32;
                [
                    offset * 0.021 + 0.034 * (phase + offset * 0.47).sin(),
                    (offset * 1.9).cos() * 0.3 + 0.025 * (phase + offset * 0.26).cos(),
                    (offset * 1.37).sin() * 0.21 + 0.031 * phase.sin(),
                ]
            });
            if i < 39 { t.name = format!("Subject:{}", long::MARKERS[i].0); }
            t.label = Some(super::super::LabelKey { parent, slot: if i < 39 { i as i32 + 1 } else { -1 } });
            t
        }).collect::<Vec<_>>();
        tracks.rotate_left(7);
        let make_document = |mut tracks: Vec<RawTrack>, declared: bool, signature: bool| {
            if !signature { tracks[1].name = "Subject:unknown".into(); }
            let input = DocumentInput {
                streams: Arc::from([]), nodes_prefix: Arc::from([]), channels_prefix: Arc::from([]),
                tracks, labels: vec![], first_frame: 0, last_frame: 839,
            };
            let mut input = super::super::PreparedInput::new(input).unwrap();
            input.set_pattern_source(20.0, vec![parent], if declared { vec![parent] } else { vec![] });
            let mut doc = EditDocument::unloaded(PathBuf::from("named.tak"));
            doc.install_prepared(doc.revision(), input).unwrap();
            doc
        };
        let mut doc = make_document(tracks.clone(), true, true);
        let before = doc.snapshot();
        let mut request = request(FillMethod::PatternBased, vec![uid(1), uid(3), uid(40)], (0, 839), 500);
        let mut profile = Profile::default();
        let patch = NumericalFill.fill_with_preparation(&before, &request, None, Some(&mut profile), |_| {})
            .unwrap().patch.unwrap();
        assert!(!profile.composition["n02"].is_zero());
        let prepared = PreparedPattern::new(&before).unwrap().unwrap();
        request.targets.reverse();
        let warm = NumericalFill.fill_with_preparation(&before, &request, Some(&prepared), None, |_| {})
            .unwrap().patch.unwrap();
        assert_eq!(patch.changes, warm.changes);
        let incumbent = make_document(tracks.clone(), false, true);
        let fallback = NumericalFill.fill_detailed(&incumbent.snapshot(), &request).unwrap().patch.unwrap();
        let failed_signature = make_document(tracks, true, false);
        let failed = NumericalFill.fill_detailed(&failed_signature.snapshot(), &request).unwrap().patch.unwrap();
        for (old, invalid) in fallback.changes.iter().zip(failed.changes.iter()) {
            assert_eq!(old.after.as_ref().unwrap().samples, invalid.after.as_ref().unwrap().samples);
        }
        // Composition includes the eligible through-15-second set rule.
        assert_ne!(pts(&patch.after_snapshot(), uid(1)), pts(&fallback.after_snapshot(), uid(1)));
        assert_eq!(pts(&patch.after_snapshot(), uid(40)), pts(&fallback.after_snapshot(), uid(40)));
        assert_ne!(pts(&patch.after_snapshot(), uid(3)), pts(&fallback.after_snapshot(), uid(3)));
        doc.apply(&patch, true).unwrap();
        doc.apply(&patch, false).unwrap();
        assert_eq!(doc.revision(), before.revision());
        assert!(prepared.matches(&doc.snapshot()));
    }

    #[test]
    fn pattern_reports_only_the_unsupported_runs_inside_the_selection() {
        let path = |f: u32| [f as f32 * 0.01, 0.0, 0.05];
        let target = track(1, (0..80).filter(|f| !(20..30).contains(f)), path);
        let donor = track(2, (0..80).filter(|f| !matches!(f, 21 | 24 | 25 | 29)), path);
        let doc = document(vec![target, donor], 0, 79);
        let req = request(FillMethod::PatternBased, vec![uid(1)], (21, 29), 75);
        let outcome = NumericalFill.fill_detailed(&doc.snapshot(), &req).unwrap();
        assert_eq!(outcome.result.samples, 5);
        let runs: Vec<_> = outcome.skipped.iter().map(|s| (s.uid, s.first, s.last)).collect();
        assert_eq!(runs, [(uid(1), 21, 21), (uid(1), 24, 25), (uid(1), 29, 29)]);
        assert_eq!(outcome.result.skipped, 3);
    }

    #[test]
    fn preparation_requires_the_metadata_bound_to_the_observations() {
        let coords = |f: u32| [f as f32 * 0.01, (f as f32 * 0.1).sin(), 0.0];
        let mut target = track(1, (0..100).filter(|f| !(30..45).contains(f)), coords);
        target.label = Some(super::super::LabelKey { parent: uid(7), slot: 1 });
        let input = document(vec![target, track(2, 0..100, coords)], 0, 99);
        let records = super::super::PreparedInput::new(input.snapshot().input().unwrap().clone()).unwrap();
        let unloaded = EditDocument::unloaded(PathBuf::from("synthetic"));
        let install = |source| {
            let mut doc = unloaded.clone();
            doc.install_prepared(doc.revision(), source).unwrap();
            doc.snapshot()
        };
        let original = install(records.clone().with_pattern_source(10.0, vec![uid(7)]));
        let req = request(FillMethod::PatternBased, vec![uid(1)], (30, 44), 15);
        for rebound in [
            records.clone().with_pattern_source(100.0, vec![uid(7)]),
            records.clone().with_pattern_source(10.0, vec![]),
        ] {
            let other = install(rebound);
            let old = PreparedPattern::new(&original).unwrap().unwrap();
            assert!(!old.matches(&other));
            let fresh = NumericalFill.fill_detailed(&other, &req).unwrap();
            let refreshed = old.refresh(&other).unwrap().unwrap();
            let actual = NumericalFill.fill_with_preparation(&other, &req, Some(&refreshed), None, |_| {}).unwrap();
            assert_eq!(actual.result, fresh.result);
            assert_eq!(actual.skipped, fresh.skipped);
            assert_eq!(actual.patch.unwrap().changes, fresh.patch.unwrap().changes);
        }
    }

    #[test]
    fn pattern_enforces_max_gap_before_clipping_or_routing() {
        for (length, limit) in [(50, 50), (2000, 2100)] {
            let first = 40;
            let stop = first + length;
            let end = stop + 60;
            let path = |f: u32| [f as f32 * 0.005, 0.0, 0.0];
            let target = track(1, (0..end).filter(|f| !(first..stop).contains(f)), path);
            let donor = track(2, 0..end, path);
            let doc = document(vec![target, donor], 0, end - 1).snapshot();
            let range = (first + 1, stop - 1);
            let mut req = request(FillMethod::PatternBased, vec![uid(1)], range, length - 1);
            let skipped = NumericalFill.fill_detailed(&doc, &req).unwrap();
            assert!(skipped.patch.is_none());
            assert_eq!(skipped.result.skipped, 1);
            assert_eq!((skipped.skipped[0].first, skipped.skipped[0].last), range);
            assert_eq!(skipped.skipped[0].reason, "gap exceeds Max. Gap Size");

            req.max_gap = limit;
            let filled = NumericalFill.fill_detailed(&doc, &req).unwrap();
            assert!(filled.patch.is_some());
            assert_eq!(filled.result.samples, (length - 1) as usize);
            assert_eq!(filled.result.skipped, 0);
        }
    }

    #[test]
    fn pattern_with_no_reference_produces_no_patch() {
        let t = track(1, (0..65).filter(|&f| f != 10), |f| [f as f32, 1.0, 0.0]);
        let doc = document(vec![t], 0, 64);
        let request = request(FillMethod::PatternBased, vec![uid(1)], (10, 10), 75);
        let outcome = NumericalFill.fill_detailed(&doc.snapshot(), &request).unwrap();
        assert!(outcome.patch.is_none());
        assert_eq!(outcome.result.skipped, 1);
    }
}

#[cfg(test)]
mod numeric_crosscheck {
    use super::super::smooth::{NumericalSmooth, SmoothRequest};
    use super::super::{DocumentInput, EditDocument, RecordBytes};
    use super::*;
    use serde_json::{json, Value};
    use std::path::PathBuf;
    fn uid(n: usize) -> Uid {
        [(n + 1) as u8; 16]
    }
    fn track(n: usize, rows: &Value) -> RawTrack {
        let samples: Vec<_> = rows
            .as_array()
            .unwrap()
            .iter()
            .map(|row| {
                let a = row.as_array().unwrap();
                RawSample::new(
                    a[0].as_u64().unwrap() as u32,
                    [
                        a[1].as_f64().unwrap() as f32,
                        a[2].as_f64().unwrap() as f32,
                        a[3].as_f64().unwrap() as f32,
                    ],
                )
            })
            .collect();
        RawTrack {
            uid: uid(n),
            name: format!("marker{n}"),
            label: None,
            records: RecordBytes {
                node: Arc::from([]),
                translation_header: Arc::from([]),
                serialization_verified: true,
            },
            samples: samples.into(),
        }
    }
    fn number_points(track: &RawTrack, a: u32, b: u32) -> Vec<[f64; 3]> {
        (a..=b)
            .map(|f| sample_at(track, f).unwrap().xyz().map(f64::from))
            .collect()
    }
    /// Used by the Python check only when its private temporary paths are provided.
    #[test]
    fn export_real_sample_numeric_comparisons() {
        let Ok(in_path) = std::env::var("TAK_2B_NUMERIC_INPUT") else {
            return;
        };
        let out_path = std::env::var("TAK_2B_NUMERIC_OUTPUT").unwrap();
        let root: Value = serde_json::from_slice(&std::fs::read(in_path).unwrap()).unwrap();
        let mut results = vec![];
        for case in root["cases"].as_array().unwrap() {
            let a = case["a"].as_u64().unwrap() as u32;
            let b = case["b"].as_u64().unwrap() as u32;
            let first = case["first"].as_u64().unwrap() as u32;
            let last = case["last"].as_u64().unwrap() as u32;
            let tracks: Vec<_> = case["tracks"]
                .as_array()
                .unwrap()
                .iter()
                .enumerate()
                .map(|(i, t)| track(i, t))
                .collect();
            let input = DocumentInput {
                streams: Arc::from([]),
                nodes_prefix: Arc::from([]),
                channels_prefix: Arc::from([]),
                tracks,
                labels: vec![],
                first_frame: first,
                last_frame: last,
            };
            let mut doc = EditDocument::unloaded(PathBuf::from("numeric_fixture.tak"));
            doc.install_input(doc.revision(), input).unwrap();
            let snap = doc.snapshot();
            let target = snap.track(&uid(0)).unwrap();
            let mut fills = serde_json::Map::new();
            let request = FillRequest {
                method: FillMethod::Cubic,
                targets: vec![uid(0)],
                range: (a, b),
                max_gap: 75,
                selection: EditSelection::default(),
            };
            let double: Vec<_> = (a..=b)
                .map(|frame| cubic_point(target, a, b, frame).unwrap())
                .collect();
            let out = NumericalFill.fill_detailed(&snap, &request).unwrap();
            assert_eq!(out.result.gaps, 1);
            let post = out.patch.unwrap().after_snapshot();
            fills.insert("cubic".into(), json!({
                "double": double, "stored": number_points(post.track(&uid(0)).unwrap(), a, b),
            }));
            let smooth_track = snap.track(&uid(1)).unwrap();
            let sa = first + 2;
            let sb = last - 2;
            assert_eq!(smooth_track.samples.len(), (last - first + 1) as usize);
            let mut smooths = serde_json::Map::new();
            for cutoff in [5.0, 6.0] {
                let mut curves = Vec::new();
                for axis in 0..3 {
                    let values: Vec<_> = smooth_track
                        .samples
                        .iter()
                        .map(|s| f64::from(s.xyz()[axis]))
                        .collect();
                    curves.push(
                        super::super::smooth::crosscheck_butterworth(&values, 100.0, cutoff)
                            .unwrap(),
                    );
                }
                let double: Vec<[f64; 3]> = (sa..=sb)
                    .map(|f| {
                        let i = (f - first) as usize;
                        [curves[0][i], curves[1][i], curves[2][i]]
                    })
                    .collect();
                let req = SmoothRequest {
                    targets: vec![uid(1)],
                    range: (sa, sb),
                    ui_cutoff_hz: cutoff,
                    sample_rate_hz: 100.0,
                    selection: EditSelection::default(),
                };
                let out = NumericalSmooth.smooth_detailed(&snap, &req).unwrap();
                let post = out
                    .patch
                    .as_ref()
                    .map(|p| p.after_snapshot())
                    .unwrap_or_else(|| snap.clone());
                smooths.insert(format!("{cutoff:.0}"),json!({"double":double,"stored":number_points(post.track(&uid(1)).unwrap(),sa,sb)}));
            }
            results.push(json!({"name":case["name"],"fills":fills,"smooth":smooths}));
        }
        std::fs::write(
            out_path,
            serde_json::to_vec(&json!({"cases":results})).unwrap(),
        )
        .unwrap();
    }
}
