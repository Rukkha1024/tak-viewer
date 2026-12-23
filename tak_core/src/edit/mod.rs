//! Marker editing contracts. Open creates a lightweight document; verified raw records are
//! loaded on a worker only when needed. No GUI type or file-writing implementation lives here.

mod document;
mod load;
pub mod rescue;
mod source;
mod source_check;
pub mod delete;
pub mod fill;
pub mod label;
#[doc(hidden)]
pub mod pattern;
pub mod save;
pub mod smooth;

pub use document::{
    AffectedFrames, DeclaredLabel, DefinitionEdit, DocumentId, DocumentInput, DocumentSnapshot, EditDocument,
    EditError, EditPatch, EditResult, EditSelection, LabelKey, PreparedInput, RawSample, RawTrack, RecordBytes,
    Revision, StreamRef, TrackChange, LeftOut, left_out_text,
};
pub(crate) use document::changed_text;
pub use source_check::NativeContentCheck;
