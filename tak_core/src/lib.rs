//! Backend core of the TAK viewer: file reading, editable marker documents and view data.
//! No GUI code here: the `tak_viewer` program draws; this crate reads and computes.
//!
//! - [`tak`]: TAK file reader (container, metadata, nodes, channels, skeleton).
//! - [`view_data`]: per-marker lookup, gaps, groups, sticks, force plates for the screen.
//! - [`playback`]: frame stepping and real-time playback clock.
//! - [`frame_ranges`]: frame ranges: order, limits, typed text, merging, missing runs.
//! - [`geom`]: 3D point type.
//! - [`marker_sets`]: standard marker-set data seen in files (default Marker Sticks).
//! - [`dump`]: JSON dump compared against the Python reader (`apps/checks/`).
//! - [`comments`]: comments (주석): the append-only event lines (in a `.takm`'s tail since
//!   `.takm` step ③; before that `<stem>.comments.csv` next to a take, now only read to import),
//!   folding, refusals, background writer.
//! - [`takm`]: `.takm` = a TAK without its camera record + a Comment tail (`docs/takm.md`):
//!   conversion (`--to-takm`), reading (same `Take` as the TAK), tail read / append / verify.
//! - [`edit`]: revision-checked marker documents and atomic patches, separate from view data.
//! - [`biomech`]: secondary variables computed on demand from validated inputs.
pub mod anatomy;
pub mod biomech;
pub mod biomech_command;
pub mod c3d;
pub mod cli_args;
pub mod cli_json;
pub mod comment_command;
pub mod comment_types;
pub mod comments;
pub mod comparison;
pub mod dump;
pub mod edit;
pub mod file_stamp;
pub mod frame_ranges;
pub mod geom;
pub mod marker_sets;
pub(crate) mod par;
pub use par::for_each_cpu;
mod numbers_com;
mod numbers_plates;
pub mod numbers_command;
pub mod playback;
/// Signal processing for device graphs and marker smoothing.
pub mod signal;
pub mod shared_vec;
pub mod summary;
pub mod summary_command;
/// Memory-only read-only SSH access; connects only when explicitly requested.
pub mod remote;
#[doc(hidden)]
pub mod sample_tak;
pub mod tak;
pub mod take_paths;
pub mod takm;
pub mod view_data;
#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub mod test_support;
