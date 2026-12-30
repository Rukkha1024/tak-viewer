//! Commands that run only from command-line flags and need no private app state.
pub(crate) mod activity;
pub(crate) mod bench_load;
pub(crate) mod catalogue;
pub(crate) mod check;
#[cfg(test)]
mod coverage_tests;

pub(crate) mod edit;
pub(crate) mod frames;
pub(crate) mod headless;
pub(crate) mod help_shot;
pub(crate) mod read_actions;
pub(crate) mod reconstruct;
pub(crate) mod remove_recording;
pub(crate) mod recording;
pub(crate) mod send;
pub(crate) mod ssh_comments;
pub(crate) mod ssh_edit;
pub(crate) mod ssh_probe;
pub(crate) mod ssh_progress_probe;
pub(crate) mod ssh_timeline;
pub(crate) mod takes;
pub(crate) mod settings;
pub(crate) mod types;
pub(crate) mod update;
pub(crate) mod update_takm;
pub(crate) mod window;
