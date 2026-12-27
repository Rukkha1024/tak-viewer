//! One-based, newest first. A stable id pins a chooser or status-bar selection.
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
    let list = actions::list(path).map_err(|e| e.to_string())?;
    let choice = choice.unwrap_or("1");
    let info = if let Some(id) = choice.strip_prefix("id=") {
        list.iter().find(|i| i.id == id)
    } else {
        choice.parse::<usize>().ok().and_then(|n| n.checked_sub(1)).and_then(|n| list.get(n))
    }.ok_or("선택한 녹화가 없어요.")?;
    Ok((Box::new(actions::reader(path, &info.id).map_err(|e| e.to_string())?), Some(info.id.clone())))
}
