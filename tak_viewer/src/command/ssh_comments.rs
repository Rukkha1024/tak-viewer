//! SSH adapter for the same Comment rows and type choices as a local command.
use super::ssh_edit::Target;
use crate::{capture, comment_types, instances, workspace};
use serde_json::Value;
use tak_core::{cli_args::CommandError, comment_command::remote::{plan, Snapshot}, comments, remote::RemoteTake};
pub(crate) use tak_core::comment_command::remote::validate;

pub(super) fn remote(
    args: &[String], target: &Target, loaded: &RemoteTake,
) -> Result<(Value, Vec<comments::Event>), CommandError> {
    let types = if matches!(args.first().map(String::as_str), Some("--add-comments" | "--edit-comments")) {
        let data = instances::data_dir_override().map_err(CommandError::Argument)?;
        let snapshot = comment_types::read(comment_types::path(data.as_deref()).as_deref());
        if let Some(message) = snapshot.message().filter(|_| snapshot.is_broken()) { eprintln!("{message}"); }
        snapshot.types
    } else {
        tak_core::comment_types::TypeList::default()
    };
    let name = target.path.rsplit(['/', '\\']).next().unwrap_or_default();
    let size = if target.path.to_ascii_lowercase().ends_with(".takm") {
        loaded.fixed_len
    } else {
        loaded.source.file_size()
    };
    let source = Snapshot {
        path: &target.path,
        take: &loaded.take,
        tail: &loaded.comments,
        next_id: loaded.next_comment_id,
        label: format!("{name}|{size}"),
    };
    plan(args, source, target.save, &types, |from| {
        std::fs::read(workspace::resolve_path(from))
            .map_err(|e| format!("Comment 목록 JSON을 읽지 못했어요. ({e})"))
    }, capture::local_iso_time)
}

/// A converted TAK can import legacy events. Count live rows after replay.
pub(crate) fn refresh_added(receipt: &mut Value, tail: &[u8]) {
    let live = comments::parse(&String::from_utf8_lossy(tail)).comments();
    receipt["live_total"] = live.len().into();
    if let Some(added) = receipt["added"].as_array_mut() {
        for row in added {
            row["number"] = row["id"].as_u64()
                .filter(|&id| live.get(id).is_some() && !live.id_is_ambiguous(id))
                .map(|id| Value::from(live.number(id))).unwrap_or(Value::Null);
        }
    }
}

/// Retain proposed IDs for checking an interrupted save against --list-comments.
pub(crate) fn mark_unsaved(receipt: &mut Value) {
    receipt["live_total"] = Value::Null;
    if let Some(added) = receipt["added"].as_array_mut() {
        for row in added {
            row["number"] = Value::Null;
        }
    }
}
