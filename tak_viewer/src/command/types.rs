//! Replace the same ordered definitions as the settings dialog.
use crate::{model::comment_types, platform::instances, storage::workspace};
use tak_core::{cli_args::{self, CommandError}, comment_types::TypeList};
use serde_json::json;

pub(crate) const USAGE: &str = "tak_viewer --comment-types --from types.json [--dry-run | --save]";

#[cfg(test)]
pub(super) fn validate_args(args: &[String]) -> Result<(), String> {
    parse(args).map(|_| ())
}

fn parse(args: &[String]) -> Result<(&str, bool), String> {
    if let [from, path, rest @ ..] = args {
        if from == "--from" && !path.starts_with("--") {
            match rest {
                [] => return Ok((path, false)),
                [flag] if flag == "--dry-run" => return Ok((path, false)),
                [flag] if flag == "--save" => return Ok((path, true)),
                _ => {}
            }
        }
    }
    Err(format!("종류 파일과 저장 옵션을 확인해 주세요. ({})", args.join(" ")))
}

pub(crate) fn run(args: &[String]) -> i32 {
    cli_args::run_with_help(args, USAGE, || {
        let (input, save) = parse(args).map_err(CommandError::Argument)?;
        let bytes = std::fs::read(workspace::literal_path(input))
            .map_err(|e| CommandError::Failure(format!("{input}: {e}")))?;
        let rows = serde_json::from_slice(&bytes).map_err(|e| CommandError::Argument(format!("{input}: {e}")))?;
        let types = TypeList::validate(rows).map_err(CommandError::Argument)?;
        let data = instances::data_dir_override().map_err(CommandError::Argument)?;
        let path = comment_types::path(data.as_deref())
            .ok_or_else(|| CommandError::Failure("종류 파일 위치를 찾지 못했어요.".into()))?;
        if save {
            let _guard = instances::exclusive(data.as_deref()).map_err(CommandError::Failure)?;
            comment_types::save(&path, types.clone(), None).map_err(CommandError::Failure)?;
        }
        println!("{}", json!({"producer": tak_core::cli_json::PRODUCER, "schema": 1,
            "path": path, "saved": save, "types": types}));
        Ok(0)
    })
}

#[test]
fn save_is_explicit_and_windows_exclude_it() {
    let args = |s: &str| s.split_whitespace().map(String::from).collect::<Vec<_>>();
    assert!(!parse(&args("--from a")).unwrap().1);
    assert!(parse(&args("--from a --save")).unwrap().1);
    assert!(parse(&args("--from a --save --dry-run")).is_err());
    let tmp = tak_core::test_support::TempDir::new("type_guard");
    let data = Some(tmp.as_path());
    let dir = instances::registry_dir(data).unwrap();
    let window = instances::register(Some(&dir), true).unwrap();
    assert!(instances::exclusive(data).is_err());
    drop(window);
    let _guard = instances::exclusive(data).unwrap();
    assert!(instances::register(Some(&dir), true).is_err());
}

#[test]
fn missing_registry_snapshot_cannot_enable_a_settings_save() {
    let tmp = tak_core::test_support::TempDir::new("type_guard_no_registry");
    let data = Some(tmp.as_path());
    let dir = instances::registry_dir(data).unwrap();
    std::fs::write(&dir, b"not a directory").unwrap();
    assert!(instances::exclusive(data).is_err());
    let window = instances::register(Some(&dir), false).unwrap();
    assert!(window.1.is_none());
    let store = comment_types::Store::start(tmp.join(comment_types::FILE_NAME), || {}).unwrap();
    assert!(matches!(store.updates.recv_timeout(std::time::Duration::from_secs(5)),
        Ok(comment_types::Update::Loaded(_))));
    std::fs::rename(&dir, tmp.join("blocker")).unwrap();
    std::fs::create_dir(&dir).unwrap();
    assert!(instances::exclusive(data).is_err());
    drop(store);
    drop(window);
    assert!(instances::exclusive(data).is_ok());
}
