//! Undo, redo and action recording for the whole window.
pub(crate) mod watch;
pub(crate) mod action_log;
mod agent;
pub(crate) mod action_log_demo;
pub(in crate::app) mod action_log_writer;
pub(in crate::app) mod undo;
