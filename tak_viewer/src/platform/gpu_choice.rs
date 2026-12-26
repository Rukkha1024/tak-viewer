//! Asks the graphics drivers for the faster of two devices. The drivers look these names up in the
//! running program file (`build.rs` publishes them) before the first drawing context is made.
#![allow(non_upper_case_globals)]

#[no_mangle]
#[used]
pub static NvOptimusEnablement: u32 = 1;

#[no_mangle]
#[used]
pub static AmdPowerXpressRequestHighPerformance: u32 = 1;
