
mod observe;
mod records;
mod replay;

pub(in crate::app) use self::records::{EditorBatchArchive, History, Part, MAX_UNDO};

// Shared by the parts through `use super::*`. A name with one user is imported there.
use self::observe::Base;
use self::records::{
    layout_document, layout_edit_selection, layout_overlays, layout_playback_controls, layout_range, layout_source_stamp,
    layout_spot, pending_view, Folders, LayoutSnap, Options, TabSnapshot,
};
use super::action_log;
use crate::app::*;
use crate::model::views::{Range, Selection};
use crate::ui::panels::FoldKey;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use tak_core::edit::{DocumentId, EditPatch};
use tak_core::playback::PlaybackControls;

#[cfg(test)]
mod marker_edit_tests;
