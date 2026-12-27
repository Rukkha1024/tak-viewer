//! A removed recording leaves one mark where its first row was, so every number stays.
//! The mark is an edit row, revision 1, of a recording that started at time zero, with the number as
//! its random half. Viewers since 0.134.0 pass over it.
use super::*;

const ERA: &str = "0000000000000000";

/// The number a removed recording had.
pub(super) fn marked(line: &str) -> Option<usize> {
    if !edits::is_edit(line) { return None; }
    let number = line.strip_prefix("@AR1,edit,")?.strip_prefix(ERA)?.get(..32)?;
    // A clock before 1970 also gives time zero. Its random half is never this small.
    u32::from_str_radix(number.get(24..)?, 16).ok()
        .filter(|&n| n > 0 && number[..24].bytes().all(|b| b == b'0')).map(|n| n as usize)
}
