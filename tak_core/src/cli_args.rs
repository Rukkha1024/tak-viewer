//! Shared syntax for headless commands. Callers own flag order, repeats and bounds.

use std::iter::Peekable;

pub fn ssh_command(args: &[String]) -> bool {
    (5..=6).contains(&args.len()) && matches!(args[0].as_str(), "list" | "read")
        && (args.len() == 5 || args[5] == "--dump")
}

#[derive(Clone, Copy)]
pub struct OutputPath {
    pub flag: &'static str,
    pub optional: bool,
    pub replace: bool,
}

#[derive(Debug)]
pub enum CommandError {
    Argument(String),
    Failure(String),
}

/// Only commands accepting help as their sole argument use this entry point.
pub fn run_with_help(
    args: &[String],
    usage: &str,
    execute: impl FnOnce() -> Result<i32, CommandError>,
) -> i32 {
    if matches!(args, [help] if help == "--help" || help == "-h") {
        println!("{usage}");
        return 0;
    }
    finish(execute(), usage)
}

/// A completed check or batch may have printed a report and still return 1.
pub fn finish(result: Result<i32, CommandError>, usage: &str) -> i32 {
    match result {
        Ok(code) => code,
        Err(CommandError::Argument(message)) => {
            eprintln!("{message}\n{usage}");
            2
        }
        Err(CommandError::Failure(message)) => {
            eprintln!("{message}");
            1
        }
    }
}

#[derive(Clone, Copy)]
pub enum ValuePolicy {
    AllowEmpty,
    NonEmpty,
}

/// A single dash can start a value, including a negative frame number.
pub fn next_value<'a>(
    args: &mut Peekable<impl Iterator<Item = &'a str>>,
    flag: &str,
    policy: ValuePolicy,
) -> Result<&'a str, String> {
    args.next_if(|s| !s.starts_with("--") && (matches!(policy, ValuePolicy::AllowEmpty) || !s.is_empty()))
        .ok_or_else(|| format!("{flag} 뒤에 값을 써 주세요."))
}

pub(crate) fn names(value: &str, flag: &str) -> Result<Vec<String>, String> {
    let names: Vec<_> = value.split(',').map(|s| s.trim().to_owned()).collect();
    if names.iter().any(String::is_empty) {
        return Err(format!("{flag}에 마커 이름을 쉼표로 나눠 써 주세요."));
    }
    Ok(names)
}

/// `1,2`: numbers of force plates as they stand on the floor, each once, lowest first.
pub fn plate_numbers(value: &str) -> Option<Vec<u32>> {
    let mut numbers = value.split(',').map(|n| n.parse().ok().filter(|&n| n > 0)).collect::<Option<Vec<u32>>>()?;
    let count = numbers.len();
    numbers.sort_unstable();
    numbers.dedup();
    (numbers.len() == count).then_some(numbers)
}

/// Lowercase x, no whitespace trimming. Also used for rows x columns.
pub fn size(value: &str) -> Option<[usize; 2]> {
    let (w, h) = value.split_once('x')?;
    Some([w.parse().ok()?, h.parse().ok()?])
}

pub fn scaled_size(value: &str) -> Option<([usize; 2], f32)> {
    let (pixels, scale) = value.split_once('@').unwrap_or((value, "1"));
    Some((size(pixels)?, scale.parse().ok()?))
}
