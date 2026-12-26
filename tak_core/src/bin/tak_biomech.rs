//! Headless biomechanics export without the viewer crate.
use std::path::PathBuf;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args = if args.first().is_some_and(|arg| arg == "--biomech") {
        &args[1..]
    } else {
        &args
    };
    std::process::exit(tak_core::biomech_command::run(args, |arg| {
        PathBuf::from(arg)
    }));
}
