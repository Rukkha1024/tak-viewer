//! Marker editing contracts. Open creates a lightweight document; verified raw records are
//! loaded on a worker only when needed. No GUI type or file-writing implementation lives here.

mod document;
pub mod batch;
mod load;
pub mod rescue;
mod source;
mod source_check;
mod words;
pub mod delete;
pub mod fill;
pub mod label;
#[doc(hidden)]
pub mod pattern;
pub mod reconstruct;
pub mod save;
pub mod smooth;

pub use document::{
    validate_additional_name, validate_additional_set_name, validate_new_marker_name,
    AffectedFrames, DeclaredLabel, DefinitionEdit, DocumentId, DocumentInput, DocumentSnapshot, EditDocument,
    EditError, EditPatch, EditResult, EditSelection, LabelKey, MarkerBase, PreparedInput, RawSample, RawTrack, RecordBytes,
    Revision, StreamRef, TrackChange, LeftOut, left_out_text,
};
pub(crate) use document::changed_text;
pub use reconstruct::{
    read_reconstruct_input, reconstruct, reconstruct_with_selection, ReconstructInput, ReconstructOutcome,
    ReconstructRefusal, ReconstructTrack,
};
pub use source_check::NativeContentCheck;
pub use words::{edit_reason, SOURCE_CHANGED};

/// Move the first sample of the first track by `add` along x, once. Use the fixture's frame range.
#[cfg(test)]
pub(crate) fn shift_first_sample(doc: &mut EditDocument, add: f32) -> EditPatch {
    let snap = doc.snapshot();
    let input = snap.input().unwrap();
    let before = snap.track(&snap.track_order()[0]).unwrap().clone();
    let mut after = (*before).clone();
    let mut samples = after.samples.to_vec();
    let mut point = samples[0].xyz();
    point[0] += add;
    samples[0] = RawSample::new(samples[0].frame(), point);
    after.samples = samples.into();
    let patch = EditPatch::prepare(&snap, vec![TrackChange { uid: before.uid, before: Some(before), after: Some(std::sync::Arc::new(after)) }],
        EditSelection::default(), EditSelection::default(),
        AffectedFrames { first: input.first_frame, last: input.last_frame }, EditResult::default()).unwrap();
    doc.apply(&patch, true).unwrap();
    patch
}
