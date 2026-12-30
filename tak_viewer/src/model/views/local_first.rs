//! Adapt the packed reader's stages to the viewer's existing preview data.

use super::{egui, CommentsLoad, Path, Sender, ViewData};
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use tak_core::tak::fast_read::{
    read_take_fast, read_take_staged_local, read_take_staged_local_opened, FastRead, LocalStage,
    LocalStageKind,
};
use tak_core::tak::{Result, TakError, Uid};
use tak_core::takm::{self, v2::Decoder};

type Runs = Vec<Vec<(i64, i64)>>;

pub(super) enum Stage {
    First(ViewData, CommentsLoad),
    Preview(ViewData),
}

pub(super) fn read(
    path: &Path,
    ctx: &egui::Context,
    cancel: &AtomicBool,
    tx: Sender<Stage>,
) -> Result<FastRead> {
    read_with(path, None, None, ctx, cancel, tx)
}

/// Local display open using the file handle and parsed archive already open by the caller.
pub(super) fn read_opened(
    path: &Path,
    file: &std::fs::File,
    archive: &takm::v2::Archive<'_>,
    ctx: &egui::Context,
    cancel: &AtomicBool,
    tx: Sender<Stage>,
) -> Result<FastRead> {
    read_with(path, Some(file), Some(archive), ctx, cancel, tx)
}

fn read_with(
    path: &Path,
    file: Option<&std::fs::File>,
    archive: Option<&takm::v2::Archive<'_>>,
    ctx: &egui::Context,
    cancel: &AtomicBool,
    tx: Sender<Stage>,
) -> Result<FastRead> {
    let stopped = || TakError("파일 읽기를 멈췄어요.".into());
    let mut sent = false;
    let publish = |stage: LocalStage<'_>| send_stage(path, ctx, cancel, &tx, &mut sent, stage);
    let poll = || if cancel.load(Ordering::Acquire) { Err(stopped()) } else { Ok(()) };
    let result = match (file, archive) {
        (Some(file), Some(archive)) => read_take_staged_local_opened(path, file, archive, false, publish, poll),
        _ => read_take_staged_local(path, false, publish, poll),
    };
    if result.is_err() && !sent && !cancel.load(Ordering::Acquire) {
        // For example, a damaged journal can block the combined first pose and Comments.
        // Exact marker reads still validate the archive and each used member.
        return read_take_fast(path, false);
    }
    result
}

fn send_stage(
    path: &Path,
    ctx: &egui::Context,
    cancel: &AtomicBool,
    tx: &Sender<Stage>,
    sent: &mut bool,
    stage: LocalStage<'_>,
) -> Result<()> {
    if cancel.load(Ordering::Acquire) {
        return Err(TakError("파일 읽기를 멈췄어요.".into()));
    }
    let first_frame = i64::from(stage.first_frame);
    let runs = exact_runs(stage.decoder, stage.take.trajectories.iter().map(|t| t.uid))?;
    let first = matches!(stage.kind, LocalStageKind::FirstPose);
    let data = ViewData::build_local_preview(stage.take, first_frame, runs, first)
        .with_first_points(stage.first_points);
    let msg = match stage.kind {
        LocalStageKind::FirstPose => {
            let comments = CommentsLoad {
                parsed: Some(stage.comments.clone()),
                label: Some(tak_core::comments::file_label(path, stage.fixed_len)),
                target: takm::check_tail(path).map(|()| path.to_path_buf()),
            };
            Stage::First(data, comments)
        }
        LocalStageKind::Preview => Stage::Preview(data),
    };
    tx.send(msg).map_err(|_| TakError("파일 읽기를 멈췄어요.".into()))?;
    *sent = true;
    ctx.request_repaint();
    Ok(())
}

fn exact_runs(decoder: &Decoder, uids: impl Iterator<Item = Uid>) -> Result<Runs> {
    let mut by_uid: HashMap<Uid, VecDeque<_>> = HashMap::new();
    for (header, runs) in decoder.spatial_presence() {
        let Some(record) = header.strip_prefix(tak_core::tak::channels::TRANSLATION) else {
            continue;
        };
        let uid: Uid = record
            .get(..16)
            .and_then(|uid| uid.try_into().ok())
            .ok_or_else(|| TakError("Missing TAKM2 spatial channel UID".into()))?;
        by_uid.entry(uid).or_default().push_back(runs);
    }
    uids.map(|uid| {
        by_uid
            .get_mut(&uid)
            .and_then(VecDeque::pop_front)
            .map(|runs| {
                runs.iter()
                    .map(|&(first, count)| {
                        let first = i64::from(first);
                        (first, first + i64::from(count) - 1)
                    })
                    .collect()
            })
            .ok_or_else(|| TakError("Missing TAKM2 marker presence".into()))
    })
    .collect()
}
