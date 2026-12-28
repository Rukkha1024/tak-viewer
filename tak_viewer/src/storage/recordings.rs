//! The oldest recording is 1 and keeps that number. Without a choice take the newest. A stable id pins a chooser or status-bar selection.
use std::{io::Read, path::Path};
use tak_core::takm::{actions, is_takm_path};

pub(crate) fn input(path: &Path, choice: Option<&str>) -> Result<Box<dyn Read>, String> {
    open(path, choice).map(|(reader, _)| reader)
}

pub(crate) fn open(path: &Path, choice: Option<&str>) -> Result<(Box<dyn Read>, Option<String>), String> {
    if !is_takm_path(path) {
        if choice.is_some() { return Err("녹화 번호는 TAKM 파일에만 쓸 수 있어요.".into()); }
        return Ok((Box::new(std::fs::File::open(path).map_err(|e| e.to_string())?), None));
    }
    let id = select(path, choice)?;
    Ok((Box::new(actions::reader(path, &id).map_err(|e| e.to_string())?), Some(id)))
}

pub(crate) fn select(path: &Path, choice: Option<&str>) -> Result<String, String> {
    let list = actions::list(path).map_err(|e| e.to_string())?;
    let info = match choice {
        None => list.first(),
        Some(choice) => match choice.strip_prefix("id=") {
            Some(id) => list.iter().find(|i| i.id == id),
            None => list.iter().find(|i| choice.parse() == Ok(i.number)),
        },
    }.ok_or_else(|| missing(&list))?;
    Ok(info.id.clone())
}

/// The numbers that can be asked for, after a script used one that is not there.
pub(crate) fn missing(list: &[actions::Info]) -> String {
    if list.is_empty() { return "이 파일에는 녹화가 없어요.".into(); }
    let numbers: Vec<_> = list.iter().rev().map(|i| i.number.to_string()).collect();
    format!("선택한 녹화가 없어요. 이 파일에 있는 녹화 번호 {}", numbers.join(", "))
}
