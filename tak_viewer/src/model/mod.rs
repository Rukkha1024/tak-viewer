//! State and background work for open files, views and graphs.
pub(crate) mod action_replay;
pub(crate) mod action_source;
#[allow(dead_code)] // Remove when the replay editor connects.
pub(crate) mod action_studio;
pub(crate) mod activity;
pub(crate) mod body;
pub(crate) mod c3d_export;
pub(crate) mod camera;
pub(crate) mod comment_selection;
pub(crate) mod comment_types;
pub(crate) mod device_filter;
pub(crate) mod folder_browser;
pub(crate) mod graph_cells;
pub(crate) mod label_increment;
pub(crate) mod marker_order;
pub(crate) mod plates;
pub(crate) mod views;
