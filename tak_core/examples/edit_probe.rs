//! Read-only corpus check of the same edit commands the viewer runs on its worker.
use std::{
    env,
    io::{self, BufRead},
    path::Path,
};
use tak_core::{
    edit::{
        delete::{delete_samples, DeleteRequest},
        fill::{FillMethod, FillRequest, NumericalFill},
        label::{CreationStreams, LabelEditor, LabelRequest, LabelScope, UnlabelRequest},
        smooth::{NumericalSmooth, SmoothRequest},
        DocumentSnapshot, EditDocument, EditError, EditPatch, EditSelection, LabelKey,
        PreparedInput,
    },
    tak::{MarkerKind, Trajectory, Uid},
};

fn key(track: &Trajectory) -> Option<LabelKey> {
    let parent = track.parent_uid?;
    (parent != [0; 16]).then_some(LabelKey {
        parent,
        slot: track.slot?,
    })
}

fn selection(order: &[Uid]) -> EditSelection {
    EditSelection {
        selected: order.iter().copied().collect(),
        order: order.to_vec(),
        primary: order.last().copied(),
        ..EditSelection::default()
    }
}

fn result(
    operation: &str,
    case: Option<String>,
    run: impl FnOnce() -> Result<Option<EditPatch>, EditError>,
) {
    match case {
        None => println!("{operation}\tna"),
        Some(case) => match run() {
            Ok(Some(patch)) => println!("{operation}\tok\t{case}\t{}", patch.result.samples),
            Ok(None) => println!("{operation}\tno-op\t{case}"),
            Err(error) => println!("{operation}\trefused\t{case}\t{error}"),
        },
    }
}

fn assignment(
    editor: &LabelEditor<'_>,
    snapshot: &DocumentSnapshot,
    source: &Trajectory,
    target: LabelKey,
    frame: u32,
) -> Result<Option<EditPatch>, EditError> {
    editor.label(
        snapshot,
        &LabelRequest {
            source: source.uid,
            target,
            current_frame: frame,
            scope: LabelScope::SelectedOrAll {
                range: Some((frame, frame)),
            },
            backward: true,
            forward: true,
            increment: false,
            visible_labels: vec![],
            selection: selection(&[source.uid]),
        },
    )
}

fn probe(path: &Path) -> Result<(), EditError> {
    let (prepared, take) = PreparedInput::read_from_path(path)?;
    let creation = CreationStreams::read_from_path(path)?;
    let editor = LabelEditor::with_creation_streams(&creation);
    let mut document = EditDocument::unloaded(path.to_path_buf());
    document.install_prepared(document.revision(), prepared)?;
    let snapshot = document.snapshot();
    let input = snapshot.input().unwrap();
    println!(
        "markers\t{}\trecovered\t{}\tunknown\t{}",
        take.trajectories.len(),
        take.trajectories
            .iter()
            .filter(|t| t.lenient_membership)
            .count(),
        take.trajectories
            .iter()
            .filter(|t| t.kind == MarkerKind::Unknown)
            .count()
    );
    let mut ordered: Vec<_> = take
        .trajectories
        .iter()
        .filter(|t| !t.frames.is_empty())
        .collect();
    // Exercise recovered records first even when a canonical control is present.
    ordered.sort_by_key(|t| !t.lenient_membership);
    let named: Vec<_> = ordered
        .iter()
        .copied()
        .filter(|t| key(t).is_some())
        .collect();
    let unlabeled: Vec<_> = ordered
        .iter()
        .copied()
        .filter(|t| t.kind == MarkerKind::Unlabeled)
        .collect();
    let destinations: Vec<_> = take
        .trajectories
        .iter()
        .filter(|t| {
            key(t).is_some_and(|k| {
                take.trajectories
                    .iter()
                    .filter(|t| key(t) == Some(k))
                    .count()
                    == 1
            })
        })
        .collect();
    let pair =
        |sources: &[&Trajectory], collision| {
            for &source in sources {
                for &destination in &destinations {
                    if source.uid == destination.uid {
                        continue;
                    }
                    if let Some(&frame) = source.frames.iter().find(|&&frame| {
                        destination.frames.binary_search(&frame).is_ok() == collision
                    }) {
                        return Some((source.uid, destination.uid, frame));
                    }
                }
            }
            None
        };
    for (operation, case) in [
        ("quick_free", pair(&unlabeled, false)),
        ("relabel_free", pair(&named, false)),
        ("relabel_collision", pair(&named, true)),
    ] {
        let tracks = case.map(|(source, dest, frame)| {
            (
                take.trajectories.iter().find(|t| t.uid == source).unwrap(),
                take.trajectories.iter().find(|t| t.uid == dest).unwrap(),
                frame,
            )
        });
        result(
            operation,
            tracks.map(|(s, d, f)| format!("{} -> {} @{f}", s.name, d.name)),
            || {
                let (s, d, frame) = tracks.unwrap();
                assignment(&editor, &snapshot, s, key(d).unwrap(), frame)
            },
        );
    }
    let missing = input.labels.iter().find(|l| {
        !take
            .trajectories
            .iter()
            .any(|t| key(t) == Some(l.key) || t.name == l.name)
    });
    for (operation, source) in [
        ("quick_missing", unlabeled.first()),
        ("relabel_missing", named.first()),
    ] {
        let pair = source.zip(missing);
        result(
            operation,
            pair.map(|(t, l)| format!("{} -> {} @{}", t.name, l.name, t.frames[0])),
            || {
                let (source, target) = pair.unwrap();
                assignment(&editor, &snapshot, source, target.key, source.frames[0])
            },
        );
    }
    let one = |track: &Trajectory| format!("{} @{}", track.name, track.frames[0]);
    let named_source = named.first().copied();
    result("unlabel", named_source.map(one), || {
        let t = named_source.unwrap();
        let frame = t.frames[0];
        editor.unlabel(
            &snapshot,
            &UnlabelRequest {
                tracks: vec![t.uid],
                current_frame: frame,
                scope: LabelScope::SelectedOrAll {
                    range: Some((frame, frame)),
                },
                backward: true,
                forward: true,
                selection: selection(&[t.uid]),
            },
        )
    });
    let first = ordered.first().copied();
    result("remove", first.map(one), || {
        let t = first.unwrap();
        delete_samples(
            &snapshot,
            &DeleteRequest {
                selection: selection(&[t.uid]),
                range: None,
                current_frame: t.frames[0],
            },
        )
        .map(|o| o.patch)
    });
    let fill = ordered.iter().copied().find(|t| {
        t.frames
            .windows(2)
            .any(|f| (2..=76).contains(&(f[1] - f[0])))
    });
    let range = (input.first_frame, input.last_frame);
    result("fill", fill.map(|t| t.name.clone()), || {
        let t = fill.unwrap();
        let outcome = NumericalFill.fill_detailed(
            &snapshot,
            &FillRequest {
                method: FillMethod::Cubic,
                targets: vec![t.uid],
                range,
                max_gap: 75,
                selection: selection(&[t.uid]),
            },
        )?;
        numerical_outcome(
            outcome.patch,
            outcome.skipped.iter().map(|s| s.reason.as_str()),
        )
    });
    let smooth = ordered
        .iter()
        .copied()
        .find(|t| t.frames.windows(4).any(|f| f[3] - f[0] == 3));
    result("smooth", smooth.map(|t| t.name.clone()), || {
        let t = smooth.unwrap();
        let outcome = NumericalSmooth.smooth_detailed(
            &snapshot,
            &SmoothRequest {
                targets: vec![t.uid],
                range,
                ui_cutoff_hz: 6.0,
                sample_rate_hz: take.frame_rate,
                selection: selection(&[t.uid]),
            },
        )?;
        numerical_outcome(
            outcome.patch,
            outcome.skipped.iter().map(|s| s.reason.as_str()),
        )
    });
    Ok(())
}

fn numerical_outcome<'a>(
    patch: Option<EditPatch>,
    mut skips: impl Iterator<Item = &'a str>,
) -> Result<Option<EditPatch>, EditError> {
    if patch.is_none() && skips.any(|reason| reason == "marker layout is not verified for editing")
    {
        return Err(EditError::Other("Unverified marker records: 1".into()));
    }
    Ok(patch)
}

fn main() -> io::Result<()> {
    let paths = env::args_os().skip(1).collect::<Vec<_>>();
    let probe_one = |path: &Path| {
        println!("file\t{}", path.display());
        if let Err(error) = probe(path) {
            println!("prepare\trefused\t{error}");
        }
    };
    if paths.is_empty() {
        for path in io::stdin().lock().lines() {
            probe_one(Path::new(&path?));
        }
    } else {
        for path in paths {
            probe_one(Path::new(&path));
        }
    }
    Ok(())
}
