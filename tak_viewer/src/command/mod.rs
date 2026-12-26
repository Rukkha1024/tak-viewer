//! Commands that run only from command-line flags and need no private app state.
pub(crate) mod bench_load;
pub(crate) mod check;
#[cfg(test)]
mod coverage_tests;

pub(crate) mod edit;
pub(crate) mod headless;
pub(crate) mod help_shot;
pub(crate) mod send;
pub(crate) mod ssh_probe;
pub(crate) mod ssh_progress_probe;
pub(crate) mod ssh_timeline;
pub(crate) mod takes;
pub(crate) mod window;
