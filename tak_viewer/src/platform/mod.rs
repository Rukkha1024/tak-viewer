//! Process and operating system services, user folders and drives, window tracking, clocks, threads and updates.
pub(crate) mod bench_timing;
pub(crate) mod control;
#[cfg(windows)]
pub(crate) mod cpu_graphics;
pub(crate) mod desktop_drop;
#[cfg(windows)]
pub(crate) mod gpu_choice;
pub(crate) mod instances;
pub(crate) mod places;
pub(crate) mod update;
pub(crate) mod version;
pub(crate) mod work_queue;
