//! Everything drawn on screen. Data comes from `tak_core`; these files only draw and handle input.
//!
//! - `scene`: 3D viewport (floor, markers, sticks, plates, selection, HUD) and click picking.
//! - `panels`: rows, folds and selection of the marker lists, and the selected marker.
//! - `playback`: timeline, Comment band and buttons under each 3D view.
//! - `graph`: Motive Graph View lanes (X/Y/Z).
//! - `graph_float`: the selected marker's graph floating over its 3D view (name tag handle,
//!   move, resize, fold, back to the pane).
//! - `comment_list`: COMMENTS pane (v0.17.0): the comments of the active view's file, sortable,
//!   with notes and delete.
//! - `channel_table`: Settings → Channels, the short name, muscle and side of each device channel.
//! - `scrub`: drag a frame number up / down to change it (v0.17.3, "hot text"), used by the
//!   playback bar's frame box and the COMMENTS pane's frame boxes.
//! - `explorer`: VS Code style folder tree (Workspace, up to 10 saved folders).
//! - `c3d_export` and `folder_browser`: the export window, its lower and its folder part.
//! - `dock`: pane layout (VS Code arrangement, side toggles, drag titles to move panes; saved
//!   with the settings) and the tab look.
//! - `input`: drags and wheel of the 3D and the graphs, whole-text selection of name fields.
//! - `key_focus`: the region clicked last, which owns Delete and the list keys, and open popups.
//! - `action_queue`: widget events on their way to the action log.
//! - `theme`: all colors and fonts (VS Code frame, Motive inside; `apps/docs/design.md`).
pub(crate) mod c3d_export;
pub(crate) mod action_queue;
pub(crate) mod channel_table;
pub mod comment_list;
pub mod dock;
pub mod explorer;
pub mod edit_tools;
pub mod empty;
pub(crate) mod folder_browser;
pub mod graph;
use self::graph::float as graph_float;
pub(crate) mod help_window;
pub(crate) mod input;
pub(crate) mod key_focus;
pub mod labeling;
pub mod marker_order;
pub mod panels;
pub mod playback;
pub mod replay;
pub mod scene;
pub mod scrub;
pub mod theme;
pub(crate) mod working_range;
