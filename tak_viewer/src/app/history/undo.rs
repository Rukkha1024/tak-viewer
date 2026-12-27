//! Ctrl+Z / Ctrl+Y take back changes of content: marker data, Comments, files and the lists and
//! names a person made. Looking around (camera, frame, playback, tabs, panels, selections,
//! display options) is no step. One history for the whole app, in the order things were done.
//!
//! How changes are found: at the end of every frame (`observe`), the state a person can change
//! is compared with the state last recorded (`Base`), in place and without copying: numbers and
//! small sets of each shown file (frame, camera, selection, range, plate, speed, Labels folds,
//! device channels), one hash of the pane layout (`dock::shape`), the files in the views, the
//! display options and the saved folders. Only what changed is copied into an action. Nothing is
//! compared while a mouse button is down (a drag is one action when it is let go), while a text
//! field has the keyboard (a typed number is one action when the field is left) or while a
//! capture runs; the frame of a playing view is not compared (a play run is one action when it
//! stops). What the app changes on its own (a file shown with its spot, a file that could not
//! be read, the Explorer revealing the open file, the end of a capture) is taken into the base
//! without an action. Comments are written to their file, so their actions are pushed where
//! they happen (`push_comment`).
//!
//! `push_history` writes every action to the action log and keeps only those that change content
//! (`split_content`). The other parts exist for the log: nothing puts them back. A marker edit or
//! a Comment keeps the selection, range and frame that belong to it. Undo puts the "before" side
//! back, redo the "after" side, and the tab, view and frame of the change come into sight. An
//! action on a file that is being read waits (`a.tak 파일을 다 읽은 뒤 다시 해 주세요.`), one on a
//! closed file stays until the file is open again. Command runs compare (so `--bench` measures
//! it) but record nothing.

mod observe;
mod records;
mod replay;

pub(in crate::app) use self::records::{EditorBatchArchive, History, Part, MAX_UNDO};

// Shared by the parts through `use super::*`. A name with one user is imported there.
pub(in crate::app) use self::observe::Base;
pub(in crate::app) use self::records::{SourceKey, Origin};
use self::records::{Folders, LayoutSnap, Options, TabSnapshot};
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
