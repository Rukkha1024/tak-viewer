//! Windows only. Publishes two names in the program file so that a computer with two graphics
//! devices runs the viewer on the faster one (`gpu_choice.rs`). Loads `opengl32.dll` at its first
//! use, so that a computer without a graphics driver can use another one (`cpu_graphics.rs`).
fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    let is = |key: &str, value: &str| std::env::var(key).as_deref() == Ok(value);
    if is("CARGO_CFG_TARGET_OS", "windows") && is("CARGO_CFG_TARGET_ENV", "msvc") {
        for name in ["NvOptimusEnablement", "AmdPowerXpressRequestHighPerformance"] {
            println!("cargo:rustc-link-arg-bins=/EXPORT:{name},DATA");
        }
        println!("cargo:rustc-link-arg-bins=/DELAYLOAD:opengl32.dll");
        println!("cargo:rustc-link-arg-bins=delayimp.lib");
    }
}
