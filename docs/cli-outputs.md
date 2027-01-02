# CLI outputs

For `c3d-v1`, verification checks the sealed motion member against its descriptor and compares source identity separately. A different motion digest counts as an edited stream.

App-tagged JSON carries `producer` with `name: "tak_viewer"` and the app `version`. `schema` is an integer scoped to the output kind or the string `biomech/1`. Array commands keep their default shape. `--envelope` gives `{producer, schema, items}` on the supported array commands. Additive fields can appear within a schema version.

Syntax → [Agent commands](../tak_viewer/README.md#agent-commands).

| Output | Shape | Schema | Exit |
|---|---|---|---|
| `--commands [NAME ...]` | JSON producer, schema, defaults, commands. No names → index (name, purpose, effects, needs_window, details). Names → full entries (syntax, options, effects, systems, output, exit_codes, example, rows). `only` adds `guide`, the Markdown text of [agent-windows.md](agent-windows.md). Edit, recording edit and settings add request_examples with task, command, request and optional requires. `all` → every entry, controls, edit_example, help | 1 | 0 success, 2 unknown name or mixed all |
| `--headless --save-c3d` | Fresh OUT.c3d only. JSON object with producer, schema, dry_run, output, frames, markers | 1 | 0 saved or previewed, 1 read/write failure, 2 arguments |
| `--help`, `--version` | Help text or one version line to stdout | — | 0 |
| `--settings` | JSON producer, schema, group, op, saved and result. Changes return result.old and result.value. Requests | 1 | 0 success, 1 file or window conflict, 2 request |
| `--comment-types` | JSON path, saved, types (ordered name and meaning) | 1 | 0 success, 1 file or window conflict, 2 input |
| `--check-update`, `--install-update --dry-run` | [Viewer updates](#viewer-updates), plain or JSON | 1 | 0 success, 1 failed, 2 input or real install |
| `--activity-numbers` | JSON Lines with absolute frame, `turnSpeed` in degrees/s for LHip, LKnee, LAnkle, RHip, RKnee, RAnkle, Trunk, Neck and unclipped `emgOfMaxSmooth` by muscle or electrode site ID. Each row includes `jointBarScale` (string, e.g. `"auto"` or `"800"`) and `jointBarStep` (number, degrees/s). Missing values are null. Unmapped IDs omitted. First row also gives devices, `fileMaxSmooth` and absolute `peakFrame` per assigned ID. A typed `--static` of another person or date prints one Korean note to stderr; stdout is unchanged. | 1 | 0 success, 1 calculation or I/O failure, 2 arguments |
| `--body-numbers` | JSON Lines frame, joints (name, position_m, turn, matrix), stretch_percent rows (kind group or muscle, stable id, parent id or null at root, name, left, right). Use id for repeated names. Null for missing data. JSON summary to stdout. A typed `--static` of another person or date prints one Korean note to stderr; stdout is unchanged. | 1 | 0 success, 1 file or fit, 2 input |
| `--overlay-numbers` | JSON Lines frame, other_frame, pairs (name, index, other_index, distance_mm or null, missing flags). Zero-based indices. Summary missing counts each missing marker frame once in first_only, second_only or both | 1 | 0 success, 1 file, 2 input or mismatch |
| `--send PID` | JSON with `pid`, ordered `results` entries (`id`, `ok` and `state`, `state_omitted` or `error`), or top-level `error` on input/connection failure. `ids` available even after transport failure. [Live control](../tak_viewer/README.md#control-an-open-window) | 1 | 0 all succeeded, 1 request/connection failed, 2 invalid input |
| `--dump`, `--dump-fast`, `tak_dump` | Reader object in requested file. Motive C3D sets `file_kind` to `c3d`. | 1 | 0 exported, 1 read/write failure, 2 arguments or protected extension |
| `--send PID --select uid:HEX` | `selected_uids` pairs with `selected` in the same order. Empty while loading. Bare numbers are names. | 1 | 0 selected, 1 unknown or ambiguous, 2 arguments |
| `--send PID --picture` or `--picture-view` | Poll `--lookup ID` until pending is false. JSON input uses picture or picture_view. Final state gives path, width and height in pixels, bytes, painted frame, active view (from 1), scope (window or view) and unsaved_edits for active markers. Refuse changed target or incomplete paint with reason. Dry run gives path and dry_run only alongside job fields. | 1 | 0 accepted or complete, 1 refused, 2 arguments |
| `--send PID --export-c3d` or `--export-c3d-batch` | Poll `--lookup ID`. Read `complete` and `items` as for batch export. Every item reports `origin` (`open_document` or `disk`). Each saved or planned item reports `unsaved_edits` for the captured document. Batch continues on failure with `complete:false` and per-file errors. JSON uses `export_c3d` or `export_c3d_batch` with argument strings in order and optional sibling `dry_run`. Headless reads saved files only. | 1 | 0 accepted or report available, 1 refused or single export failed, 2 arguments |
| `--send PID` file actions | Open, next, previous, edit and save return `state.job` and `pending:true`. Repeat `--lookup ID` for completion (pending false and file, edit rows or save path) or error. State includes unsaved items (file, overlay, markers, comments, held_elsewhere) and discard_token per view and exit_discard_token for the window. Open returns file and loading. Close returns closed. Exit returns exiting. | 1 | 0 accepted or complete, 1 failure, 2 invalid input |
| `--numbers` | stdout JSON Lines, one object per frame with producer, schema, frame, coordinate_units, markers (name, kind, uid_hex, xyz_mm), missing (timeline names), missing_count. Optional distance_mm, angle_deg, gap_from, previous_gap and next_gap (inclusive pairs), display_com_8_xyz_mm, front_back (X/Z), facing (Along/Back/Turning). Missing values null. Along means +X or −Z. Separate from `--biomech` com_model = nine_segment. | 1 | 0 done, 1 I/O, 2 arguments |
| `--numbers` sample fields | sample_status = valid, absent (no frame record), invalid (unusable coordinate). Only valid samples have xyz_mm. Both other states count toward missing for timeline markers. | 1 | As above |
| `--numbers` display COM | graph_facing preserves the graph category. facing null without both recorded pelvis points. display_com_8_source = recorded, markers_filled, centre_filled or null. display_com_8_unavailable = multiple_skeletons, no_skeleton, no_trunk, missing_markers or null on success. | 1 | As above |
| `--numbers` chosen plates | With `--combine`: plates (floor numbers, lowest first), plate_load = loaded, no_load (no plate reaches the minimum force) or missing (a plate without a complete sample), plate_force (Fx, Fy, Fz in the recorded axes of the lowest number), plate_cop_xy_mm (X = scene X, Y = −scene Z). Last two null unless loaded. Same calculation as the combined and COP cells without a filter. Minimum = value of each plate in the file, or `--minimum-force`. | 1 | As above |
| `--list-takes` | stdout JSON object with producer, schema, items (paths). No match gives empty items. | 1 | 0 done, 1 I/O, 2 arguments |
| `--edit-recording` | JSON with producer, schema, id, revision, token (exact canonical path, recording ID, ordered recording rows and latest edit, excludes requested operations, null for logs), dry_run, saved, output_ms, state (clips and display settings, no zooms since schema 2), actions, files, warning and storage. Save with `--recording N --if-edit TOKEN`. Refusals give the current token for the selected recording. Only changed TAKM decisions persist. | 2 | 0 read, preview or commit, 1 row or file failure, 2 arguments |
| `--watch-actions` | Separate player for a format 2 log. Edits of the recording go into the same TAKM. No output file. | 2 | 0 window closed, 2 arguments |
| `--read-actions` | [Action log](#action-log) rows or function counts on stdout. JSON object with `producer`, `schema`, `items` and `cut_line` (one-based or null). For `--at`, replace `items` with `at_ms`, `known` and `state` (null if unknown). Discard partial output on failure | 1 | 0 read, including cut tail with warning, 1 data or I/O error including format 1 with `--at`, 2 arguments |
| `--remove-recording` | Removed recordings and the file size before and after. Preview includes a permanent removal warning (`warning` in JSON). With `--json` one [object](#action-log), also for a refusal | 1 | 0 removed or possible with `--dry-run`, 1 refused with the file unchanged, 2 arguments |
| `--summary` | English text or `--json` array in input order, optional envelope | 1 in envelope | 0 exported, 1 read/write failure, 2 arguments |
| `--biomech`, `tak_biomech` | One JSON object to stdout or an explicit file | `biomech/1` | 0 completed, 1 read/calculation/output failure, 2 arguments or protected destination |
| `--headless --export-c3d` | `--dry-run` prints `planned` without writing. Otherwise new `.c3d` file and one line to stdout: `saved: PATH (N frames, N markers, N plates, N analog channels)`. Options and examples: `c3d-export.md` | C3D | 0 saved, 1 read/write failure, frames outside the take or existing file, 2 arguments |
| `--check` | English text, `check.json` object, optional per-file capture folders | 1 | 0 complete, 1 incomplete or I/O failure, 2 arguments |
| `--capture` | Shot PNGs, optional sheet, `captures.json` object and printed location. With Joint Bars include `jointBarScale` and `jointBarStep` per shot. | 1 | 0 completed run, 1 load/render/write failure, 2 arguments. Inspect notes and files for per-shot evidence |
| `--screenshot` | Full PNG, optional crop PNG and `--regions` object. With Joint Bars include `jointBarScale` and `jointBarStep` in a JSON line on stdout and at the top of the regions object. | Unversioned | 0 verified, 1 load/render/write failure, 2 arguments |
| `--headless --screenshot … --shot-c3d-export`, `--shot-c3d-sample STATE` | Ordinary PNG once the folders of the export window have been read. Its region is `Export to C3D` | Unversioned | Same as screenshot. 2 for an unknown state |
| `--anatomy-probe` | CPU and available macOS GL PNGs, `timing.json` with physical pixels, atlas counts, load time and per-case frame statistics. `motion` on macOS: three-view PNG per second frame and `motion.json` with visibility counts. | Unversioned | 0 complete, 1 read/render/output failure |
| `--anatomy-window` | Native diagnostic window, `window.png` and `window_timing.json` with frame count/mean/p95/max ms (frames 10–129), plus every completed frame from startup. Pose copy, UI submission, graphics initialization, target allocation, uploads and draw submission are timed on the CPU. The interval from final paint callback to next update includes remaining rendering, swap and event processing. | Unversioned | 0 closed, 1 runtime failure, 2 invalid arguments |
| `--headless --screenshot … --anatomy` | Ordinary PNG, optional `anatomy pose` JSON line on stderr with requested frame, calibration and pose times, `lower_only` (no upper body markers), `notes` (Korean checks of the marker names, usually empty), model joint positions and pose matrices. Missing static → short Korean reason | Unversioned | Same as screenshot. 2 and no picture for an unknown name in `--anatomy-pick` or `--anatomy-hide` |
| `--action-log-demo` | Action JSON Lines file, menu PNG and capture folder. Prints the log path | Unversioned | 0 finished, 1 load, edit, render or write failure, 2 arguments |
| `checks/compare_png.py` | Text or `--json` object to stdout, optional diff PNG | Unversioned | 0 equal outside ignored regions, 1 size mismatch or differing pixels outside ignores, 2 invalid args/file |
| `--to-takm` | Per-file line and TAKM output. TAK conversion writes `hybrid-compact-fp-v1` when the take fits the hybrid layout and the complete file is smaller, else ordinary layout 2. `--verify` adds verdict to the line | — | 0 complete, 1 conversion or verification failure, 2 arguments |
| `--verify-takm` | One object or array, optional envelope. Reads layout 1 and layout 2 including both profiles | 1 per object or envelope | 0 all fixed verdicts pass, 1 any failed verdict or write failure, 2 arguments |
| `--list-comment-types` | Ordered names and meanings, settings path and load status. Text or optional JSON export | 1 | 0 listed, 1 export error, 2 arguments or data directory error |
| `--list-comments` | Legacy single object or batch array, optional envelope | 1 in envelope | 0 read, 1 any file or export failure, 2 option syntax |
| `--add-comments` | One object for row-array input. Receipt array for file-to-rows input, optional envelope | 1 per success object or envelope | 0 done or dry-run, 1 refused or I/O failure, 2 option syntax |
| `--edit-comments`, `--delete-comments` | Same grouping as add. Success gives `file`, `dry_run`, `fixed_unchanged`, `live_total` (current on preview), `changes` with `id`, `old`, `new` (null on delete). Failure gives file, error and status `not_written`, `restored` or `restore_failed`. Write-stage failures include `changes` with old and requested content | 1 per success object or envelope | 0 done or dry-run, 1 refused or I/O failure, 2 option syntax |
| `--convert-folder` | `dry_run` and `items` with source, output, `imported` and `dropped` CSV row counts (zero on skip or failure), nullable error and status `would_convert`, `converted`, `skipped` or `failed` | 1 | 0 complete including skips, 1 dropped rows, folder or file failure, 2 arguments |
| `--headless --export-c3d-batch` | `items` with `origin: disk`, source, output, status `planned` or `saved` and counts (frames, markers, plates, analog_channels), or `failed` and error | 1 | 0 complete, 1 any file failure, 2 arguments |
| `--list-windows` | PID-sorted array, optional envelope. `--wait` prints one unwrapped window object | 1 in envelope | List: 0 listed, 1 I/O failure, 2 bad args or settings root. Wait: 0 ready, 1 file failure/timeout/I/O, 2 absent PID or bad args/settings root |
| `--only` | Decimal PID line when the window initializes | — | 0 normal close, 1 file/registration failure, 2 arguments (also a tab without a span) or Session 0 |
| `--dump-device-signal` | Signal object in requested file | Unversioned | 0 exported, 1 error (including arguments) |
| `--bench` | Timing text and optional `bench-trace-json:` line | Trace 1 | 0 done, 1 failure, 2 arguments |
| `--bench-value-zoom`, `--bench-time-zoom`, `--bench-pan`, `--bench-paging` | Gesture timing and final extent text, per lane a `PRESENT cell= lane= whole= exact= part= none=` line (share of frames with the curve in all, part or none of the view), `MEMORY pictures_peak_mb= process_peak_mb=` (process 0 on Windows), optional `bench-trace-json:` line and settled PNG | Trace 1 | 0 done, 1 failure, 2 arguments |
| `--bench-load` | Timing text and `bench-load-json:` line | 1 | 0 done, 1 load failure, 2 arguments |
| `--bench-progress` | One progress timing line per readable file | — | 0 done, 1 read failure, 2 no files |
| `--bench-edit` | Stdout line prefixed `bench-edit-json:` | 1 | 0 done, 1 failed, 2 arguments |
| `--ssh-list`, `--ssh-open` | JSON stage lines to stdout. Open can save screenshot and `--ssh-dump` JSON | Unversioned stages. Dump 1 | 0 done, 1 failure, 2 arguments |
| `--ssh-test-progress` | JSON stage lines to stdout for two test files and an optional saved mark | Unversioned | 0 done, 1 failure, 2 missing or invalid arguments before SSH |
| `--ssh-workspace` | Restart screenshot PNG and JSON restart line | Unversioned | 0 saved, 1 failure, 2 missing/invalid required arguments |
| `--edit` | [Marker edit receipt](#marker-edits) and optional new TAKM. Keeps the written form | 1 | 0 saved or previewed, 1 file or edit failure, 2 arguments |
| `--update-takm` | One result line per file: `updated: PATH (BEFORE -> AFTER bytes)`, `would-update: ...` with `--dry-run`, `already-current: PATH`, `would-grow: PATH (BEFORE -> AFTER bytes)` or `refused: PATH: REASON`. [Details](#takm-form-update) | — | 0 all processed including already current and would grow, 1 any refused, 2 arguments |
| `--reconstruct` | [Reconstruct receipt](#reconstruct-markers) and a new TAKM. Keeps compact form, first points, Comments and Progress; removes names | 1 | 0 saved or previewed, 1 failure or refusal, 2 arguments |

Fields required unless marked optional. `null` means the field exists without a value. Frames use viewer numbering and inclusive endpoints. Marker kinds (where present) = `template`, `skeleton_extra`, `other_parent`, `unlabeled`, `unknown`. UIDs = hex strings. Paths use host syntax unless a WSL field is supplied.

`--summary` and `--check` use simple English for results and help. Reasons for refusals, failed reads and failed writes stay in Korean. Use JSON fields and codes for scripts. Human notes, error details and view labels can change wording.

## Viewer updates

Plain lines or one JSON object with `producer`, `schema: 1`, `running`, `newest`, `ready`, `installed`, `log`, `steps` (ordered objects with `name` and `ms`) and `error`. Unknown fields are null. Readiness describes the release or source check. A source update may have the same version and newer commits. Both commands leave installed and log null.

## Server edits

One stdout object, schema 1. Same row fields as the local single-file command plus `host`. Lists include all live Comment fields. Writes include `source`, `out`, `dry_run`, `saved`, `verified`, `source_unchanged`. Server supplies both paths. Before resolution `out` can be null. Publication adds `output_bytes`, `existing` and `imported_comments` (event count).

- Preview `checked` covers path, container, destination and applicable rows. `save_only` lists lock, write access, final source check, publication and verification. Existing sibling gives exit 1.
- Marker commands set `verified` only after comparing the reopened destination with the checked temporary file. Comment append verifies the journal in place. A lost reply or interrupted append can leave a partial tail. Check all proposed IDs before retry.

- Exit 0 for list, preview, no changes or verified save. Only `saved: true` confirms publication. In-place updates set `source_unchanged` false.
- Exit 1 for failure. `saved: false` means no publication. Existing sibling stays intact. A lost final reply gives `saved: null` and `recovery`. Inspect `out` before retry. Compare proposed IDs with `--list-comments` or reopen markers. A failed recount after conversion leaves `saved: true` and adds `warning`.
- Exit 2 for invalid arguments. Read errors before planning can omit row fields.

## Marker edits

`--edit FILE --from EDITS.json --out NEW.takm [--dry-run]` → stdout object, schema 1. C3D input requires NEW.c3d. Same receipt. Marker saves keep the written form: compact stays `hybrid-compact-fp-v1` and keeps its first points; ordinary layout 2 stays ordinary layout 2; layout 1 Save As writes ordinary layout 2; a `.tak` input follows conversion.
Exit 0 success, 1 file or edit failure, 2 bad arguments. Use a nonempty JSON array.
Rows run in order. Resolve exact, unique names or `{"uid":"32 hex digits"}` against current tracks each time.
Ranges use inclusive source frame numbers. Any invalid row cancels the list. Row numbers start at 1.
Omit optional fields to use defaults. Reject null, wrong types and duplicate keys, including keys inside UID objects.
Supply `range` as exactly two unsigned integer frames.

| op | Required fields | Optional fields and defaults |
|---|---|---|
| `assign` | `source`, `target` (existing label or unique empty declaration) | Label options below |
| `add_additional` | `source` (one Unlabeled track), `name` | `group` (1-based position in `label_groups`) or `new_group` (new set name), `range`, `frame`, `backward`, `forward` |
| `unlabel` | `tracks` array | Label options below |
| `merge` | `tracks` pair, `direction` = `up` or `down` | `range`, default whole take. Document order, named above unnamed. Destination keeps overlaps |
| `exchange` | `tracks` pair | `range`, default whole take. Swap points and gaps, keep identities |
| `delete` | `tracks` array, `range` = [first,last] | Use [n,n] for one sample |
| `fill` | `tracks` array or `"all"` | `range`, `method` = `constant`, `linear`, `cubic` (default) or `pattern`, `max_gap` = 1000 frames. All tracks excludes range and pattern |
| `smooth` | `tracks` array or `"all"` | `range`, `cutoff_hz` = 6 |
| `move` | `target`, `index` (final zero-based group position) | Same group only |
| `rename` | `target`, `name` | Definition and associated track |
| `delete_definition` | `target` | Release points, retain samples |

Label options include `frame` (first source sample in scope, else scope start),
`backward`, `forward` and `fragment` (each true), `max_gap` (10) and `max_spike_mm` (45).
Explicit `range` takes priority. Assigning a name to a free point spans its whole track across gaps and jumps.
Named sources and unlabel use fragments unless `fragment` is false. Direction limits still apply.
Assign and unlabel receipts give the effective `frame`. The window uses the current frame.
Pass that frame explicitly to match its choice of fragment and direction.
For assign and unlabel, skip a missing reference point and report the single frame.
For `add_additional`, create or select a LabelGroup, append the definition and move points in one step.
Omit both choices to create `Additional` when no set exists or to use the only set.
With several sets, specify one choice. Supplying both always fails.
The receipt gives `definition.set_created` and the resulting `set` and `set_uid`.
Without `range`, move the whole track. With `range`, apply direction limits at `frame` even in a gap.
Reject out-of-range group numbers, blank names, control characters, duplicate set names and repeated marker names within the chosen set.
Fill and smooth default to full tracks. Example with a later reference to a renamed track

```json
[{"op":"rename","target":"A","name":"Left"},{"op":"delete","tracks":["Left"],"range":[4,6]}]
```

Receipt includes producer, schema, source, out, dry_run, source_unchanged, saved, verified and rows.
Each row gives row, op, changed, tracks (uid, name before/after and changed frame ranges),
changed_frames (union of inclusive ranges), skipped (uid, range, reason) and message.
Definition changes can leave all sample bytes intact. Even without a track, `definition` gives
`set`, `set_uid`, `before` and `after`. Each side gives `name` and zero-based `index`. Addition sets `before` to null. Deletion sets `after` to null.
Dry run reports edits with saved and verified false. A late source conflict returns exit 1 without a success receipt.

## TAKM form update

`--update-takm FILE... [--dry-run]` rewrites each ordinary layout 1 or layout 2 TAKM to `hybrid-compact-fp-v1` with `tak_core::takm::update_form`. Files run in argument order and one line prints per file:

| Line | Meaning |
|---|---|
| `updated: PATH (BEFORE -> AFTER bytes)` | Rewritten in place. |
| `would-update: PATH (BEFORE -> AFTER bytes)` | `--dry-run` would rewrite it; nothing was written. |
| `already-current: PATH` | Already compact; file unchanged. |
| `would-grow: PATH (BEFORE -> AFTER bytes)` | Compact form would be larger; file unchanged. |
| `refused: PATH: REASON` | Refused with the core Korean reason; file unchanged. |

Exit 0 when every file is processed, including `already-current` and `would-grow`. Exit 1 if any file is refused. Exit 2 for bad arguments. `--dry-run` writes nothing. Compact conversion keeps the same markers, Progress, Comments and recorded actions and adds first points.

## Reconstruct markers

`--reconstruct FILE.takm --out NEW.takm [--dry-run]` writes a new compact TAKM whose marker tracks are the saved first points of FILE.takm. Every track is renamed to `Unlabeled N`, so names are removed. The first points are kept, and Comments and Progress stay unchanged. It uses the same core steps as the window command (`first_points`, `PreparedInput::read_from_path`, `CreationStreams::read_from_path`, `EditDocument`, `reconstruct_with_selection`, apply the patch and `TakmSave.save`).

Refuses a file without first points, an existing `--out` path or symlink, server paths, `input/`, non-TAKM output and any path that `take_paths::check_output` refuses. A TAKM output is accepted only when both the typed and canonical targets are `.takm` and not `.tak` or `.c3d`. `--dry-run` writes nothing.

Receipt is one JSON object, schema 1: `producer`, `source`, `out`, `dry_run`, `saved`, `verified`, `source_unchanged`, `changed`, `tracks`, `samples` and `message`. `changed` is false when the markers already match the first points. Exit 0 saved or previewed, 1 failure or refusal, 2 arguments.

## Action log

- Record plate display settings in `panels.scene` and restore them on replay. Older rows missing the new fields use light off, arrows and numbers on, and per-plate values.

- Layout tabs stay below floating windows, including Settings. A click in the overlap goes to the window.

- `--send PID --state` returns `state.recordings` for the active local take. Null while loading, unavailable or unreadable. Otherwise `count` and newest-first `items` with `number` (oldest = 1, [never changes](takm.md#recording-numbers)), `id`, Unix `start_ms`, `elapsed_ms` and `complete` (false for a cut recording). A missing sibling TAKM gives zero. TAK and C3D use the same sibling as Watch, zero when it was made from another file (name, size and SHA-256, on a worker, only when it has recordings). Excludes logs from other files and standalone logs. Check file size and modification time on a worker every second. Refresh after recording finishes.

- Anatomy replay reads the recorded channel assignments, short names and display switches from [action rows](takm.md#anatomy-in-action-rows). Only the separate player uses them.

- Count one request per input. Pair menu choices with their matching requests, including old recordings where the source and sequence identify the pair. Keep refused Undo and Redo requests.
- Under My actions show the highest priority notice and the number of others. Hover for all. Save failures precede recording damage, missing edits and omitted screen items. Suppress the reopen warning for verified saves.
- Skip captions, click effects and automatic focus from removed actions. Keep original edit times and restore them with the clip.

- Replace other take names with stable per-recording labels (`other file 1`, `other file 2`, …). Read older names unchanged.
- Stop at 256 MiB expanded per recording or 60 MiB shared recording space. Keep complete actions through the last fitting row. Start another recording in the same file if space remains. Measured synthetic workloads give about 143 minutes ordinary or 32 minutes busy (8.3 MB expanded, 0.6 MB stored per busy minute).

- Keep recording across marker saves. Save As ends recording in the original TAKM. Show its name when done.
- Read-only or hard-linked TAK and C3D inputs can supply a writable TAKM. Keep output checks. Stop on a full journal. After Stop retry other write failures for up to five seconds per pending part.
- Save replay edits only over the revision loaded or last saved by this window. On failure show the reason and close on the next click.
- Recording and cut rows alone leave marker edits and Progress available. Use one computer at a time. Separate computers may not share the append lock.
- Read picks from the action itself. Keep marker names and indices for this take, counts for other takes. Never infer a pick from a later screen. A legacy pick without names gets a generic caption. Watch lists missing takes and omitted graph cells in the editor notice.

Embedded [action rows](takm.md#action-rows) and recording edits count together, separately from malformed Comments. Both commands take a TAKM and optional `--recording N`. The oldest is 1 and every recording keeps its number. Omit the option for the newest. Through v0.136.0 the newest was 1, so scripts that asked for 1 now get the oldest and must omit the option. An unknown number lists the numbers in the file. A missing end row marks a cut recording. Old JSON Lines files remain readable.
`--remove-recording FILE.takm N[,N…]` removes all named recordings or none. The command has no undo, × in the viewer's list has. `--dry-run` runs every check and gives the new size without writing. `--json` prints one object with `producer`, `schema: 1`, `file`, `dry_run`, `removed` (`number`, `id`, `start_ms`, `elapsed_ms`, `complete`), `size_before` and `size_after`. A refusal gives `refused` and `message` with an empty `removed`. Names are NotTakm, Server, InputFolder, Missing, ReadOnly, FolderReadOnly, TwoNames, NoSuchRecording, BeingMade, BeingPlayed, Changed, Damaged, DiskFull, InUse and Other. Exit 0 = done or possible, 1 = refused with the file unchanged, 2 = wrong arguments. A viewer window with this file open must reopen it, as after a save by another program.
Compare `start.details.marker_digest` with current sorted marker content. On mismatch show current markers with a warning and skip edit reconstruction. Legacy logs keep size and time checks.

- Watch draws the recorded window above separate captions. Only the editor receives input. Always show the whole recorded window. No video output.

- Returning to the same file ID after a tab switch keeps its marker history. Ignore refused and no-change requests when deciding which edits are missing. Name files with unverified marker changes.

- Warn when the final stop row is absent, even if all preceding rows parse. Keep verified edits.

- Edit result `marker_sha256` covers changed track IDs, names, parent and slot, sample keys and all declared labels sorted by parent and slot. Store declarations in `marker_start.labels`. Whole-take identity stays unchanged.

- Replay checks compare device settings per device, overlays per take and warning text. A warning about one take leaves checks for other takes intact.

- Replay hidden bone IDs and length colors of the body. Report open windows, menus and capture indicators that the player cannot show.

- Validate and index array columns once per path row. Object samples use their own keys. Adjacent seek checkpoints share identical sections of the screen state. Reuse hidden tabs directly across blocks of path samples.

- Prepare marker pictures on the reader thread. Share unchanged sample and display buffers. Seeking picks the last picture at or before the requested time.

- Show verified edits before the first missing sequence. Hold the last verified marker picture and mark edits as not shown from the gap onward. A full screen state does not recover marker edits.

- Replay restores saved markers at the discard time. A `marker_discard` row identifies the file and saved marker state. Warn on a reopen with unresolved edits in older logs, including same-path reloads with a new file ID.

- Marker history parts may include `marker_start`. First part per document lists tracks in display order with UID, name, label and sample checksum. Changes reference before and after images by checksum. Null means absent. Store each distinct image once per document. Pack sparse frame and XYZ bytes with zstd and Base64 in blocks of at most 60 KiB encoded. Limit image data to 8 MiB per recording. If a batch does not fit, omit that batch and keep space for later changes.
- Embedded writer adapter `split_row` takes a projected row. Each `marker_part` repeats the logical seq and time. Join contiguous zero-based indices through count minus one before timeline indexing and every `--read-actions` mode. Count and display the original edit once with its own source. Report incomplete edits on stderr and in replay. Skip their fragments. Read packed parts one at a time with a 1 MiB expansion cap per part. Limit command input lines and reconstructed rows to 16 MiB. Check SHA-256 of joined UTF-8 data. Discard incomplete groups and warn. Standalone JSONL writer still emits whole rows.
- On replay, match present tracks against the recorded list. Use verified images for changed tracks, including undo of edits made before recording. Hide unverified tracks and list their names. Legacy logs still require the original file for recalculation.

- While recording only, use `--read-actions LOG --all --json` to see `path` groups with `what=pointer`, view and gesture 0. Read columns by name. Window points x,y rounded to whole points, shape (egui 0.29 CursorIcon::ALL index), buttons (primary, secondary, middle, extra1, extra2 bits from low to high). One position per moving draw plus button transitions and shape changes. Null x,y on exit. No outside position. Under pressure skip pointer samples before numbering them. No caption, count or screen change.
- Mouse sources may carry `rect` [left, top, right, bottom] from the widget response or `pos` [x,y] for a scene click. Missing means unknown.

- `--watch-actions LOG` reads the recorded states and samples on a worker. Missing take → choose a file. Changed take → warning. Captions show the source and action. Treat edits marked “not shown” as missing from the picture.
- Replay rows omit recording switches. Show up to four selected names, then a count. Use camera changes for turn, pan and zoom direction. Keep command names for requests. Show the storage warning after the first edit.
- Keep replay text density fixed. Always show the whole recorded window.
- Save cuts, speed and hidden shortcuts inside the selected TAKM recording. Old JSONL edits last only until close. Recorded times and `--read-actions` output stay unchanged.
- Match picture and pointer to the recorded window at each moment. Hide only estimated arrows without a take. Place a mouse action at the widget centre, then the recorded point, then visible selected markers projected at the recorded frame.
- Keep playback spans separate from key captions. Show typed input as Keyboard. Preserve viewer styles on rewind. End timeline drags on release. Validate saved zooms against the original recording length, ignore them and write them back unchanged.
- Version 1 edit bytes contain clip intervals, speeds, zooms of older viewers, recorded canvas size, click points, hidden shortcut log sequence numbers and display settings. Show the original on damage. Allow replacement after an edit. Never overwrite newer versions. Queue writes after one quiet second. Flush pending changes and wait for the writer on close.
- Embedded discard rows keep only the owner token and saved track checksum. Preserve parent and slot in typed track labels and declarations for result verification.
- Check the latest edit header version before decoding the payload and again under the write lock. Protect newer edits even when their compression format is unknown.
- Keep playing through seeks, steps and cuts.
- Editor component uses recorded milliseconds for seeks, In and Out, and edited time for the ruler and clocks. Start at 1×. Only Clean Up speeds pauses to 8×. Trim, remove or extract parts, restore missing time at a cut, then join adjacent parts of one speed. Speed range 0.5–16×. Undo covers edits including per-key hides. Cursor and caption settings persist across undo. Keys
- Restore device display steps in recorded order, raw visibility, marker order, Comment sort, Explorer folds and active editor selection. Leave the folder tree empty during replay. “Not shown” lists unavailable folder contents, inactive tab editors, detached panels, open windows or menus and unsupported filters. File rows, window contents and past Comment text cannot be reconstructed from the screen state.
- Check edits independently per take. Rebuild the recorded start before comparing marker digests. Show verified tracks and name missing ones. Skip refused and unchanged requests. Gaps or failed checks can leave edits out. Replay never writes markers.

- A window command that is refused or fails logs `agent_result` with `details.data.ok` false and `source.cause` at its `agent` line, without the reason. `--read-actions` prints `Window command was refused or failed`. Edit rows sent by a command are never quoted.
- Each new live window command that requests a change gets one `agent` action (`actor: agent`, `via: command`), even if the window is busy. Read `details.data.command` and the setting name when present. Omit request IDs, edit payloads and setting values. Read-only requests and retries using the same ID add none. Delayed results keep the agent and link to the original request through `source.cause`. A drag or playback keeps its own starter.
- `views[].file.unsaved` follows the file title star. Include pending or failed remote Comments. A busy edit document can leave the value null until the next draw.
- Raw log keeps gesture pairs, candidates in `details.keys` and the original playback starter in both sources. Only `source.shortcut` names a confirmed press. Paste on V release without a matching press has no stroke. Simultaneous layer or range keys each keep their own result. During a held button compare a separate log snapshot. Keep undo grouping unchanged.
- Printed `--read-actions` rows show playback start and end separately. Read the end from `details.stopper` and `details.reason` when available. Range keys name the end and frame, e.g. `Set range end to frame 42`. Use `--all --json` for raw events including paths and snapshots.
- Printed `--counts` groups requests by input route. Changed counts confirmed edits. Automatic actions follow separately. A missing stop warns even after a complete line. Beyond the last known event or sample, `--at` then reports unknown.
- Count a gap search once from its range row, including `details.data.no_gap` when nothing matched. Skip the frame change it caused. In `playback_pause`, `details.pause_requested` distinguishes a pause command from a seek that also stopped playback. For marker edits match `source.cause` to the request and count a change only for `details.changed = true`. JSON counts keep the route columns and add `changed` (null outside marker edits).
- Old playback pairs without a stopper show an unknown reason. Ending the recording while playback continues closes the logged pair only. The normal JSON event list keeps the original filter. Use `--all --json` to include starts.

- Start with `View → Record my actions`. Append to the active writable local TAKM every five seconds and at stop. For TAK or C3D, convert first or verify the sibling against the source name, size and SHA-256. Recording alone adds no undo step or dirty mark.
- Stop to see `녹화를 이 파일에 저장했어요.` and a white `Watch` for 12 seconds. A crash can lose the last buffered part.
- `state.recording_list` gives `open` and `old_logs_open` of the list above the status bar. Both count a recording still running. Its clicks are `recordings` rows with the mouse as source: `Open recordings`, `Close recordings`, `Watch newest recording`, `Watch a recording`, `Old logs`, `Choose a log`, `Delete a recording`. `data.recordings` of the watched or deleted one = its number, null for an old log or the file before Save As. Never its ID (viewers up to 0.138.0 wrote `data.id`). `Undo` in a row is an `undo` row. Names of other files stay out. The recorded screen keeps the bar in [`panels.recordings`](takm.md#recordings-bar-in-action-rows).
- After each verified append, advance the open viewer's file stamp only if it still matches the file just before that append. Starting a marker edit after the five-second flush must work. Keep rejecting unrelated file changes.
- Each line has `local_time` (ISO 8601), `elapsed_ms` (monotonic from start), `kind`, `text`, `window` (process ID), and `details`. `start` carries version, tabs and files, active view, frame, selection and camera. `stop` gives the number of complete lines including start and stop. `dropped` counts events skipped when the queue filled. Close waits at most ten seconds across recording writers. A surviving `incomplete` file or a missing stop line indicates an unfinished log. `text` names Comments by the shown number, `details` keep IDs.
- Format 2 adds `start.details.format = 2`, `seq` and `source`. Queue time sets both clocks, including stop. Count from 1 per recording, one number per event or path sample. Missing numbers mark dropped values. A full state is due after a drop.
- `source.actor` = user, agent, program or unknown. `by` = mouse, keyboard, unknown or null for agent and program. `via` names the control or route when known. Only a shortcut that ran a function gets a `shortcut` stroke. Results keep the request source and set `cause` to its sequence number. Other lines use null. Read the tag at the end of `text`, e.g. `[key C]`, `[mouse · menu]` or `[unknown]`.
- Enter or Space on a focused button uses `keyboard` and `button`. Enter in a field uses `keyboard` and `text_field`. Clicking away uses `mouse` and `text_field`. Record the stroke shown in Hotkey, including changed Comment bindings. Ctrl+Tab keeps its original stroke even when routed as PageDown. M and Shift+F keep the press through completion. Merged Copy, Cut and Paste events omit the physical key and use `keyboard`, `via: shortcut` and a null stroke. Count them under shortcuts. OS window changes and unmatched observations can report unknown.
- A change of file, release method, known actor or device closes a gesture. Keep the first source through release. Match deferred undo changes by tab, view, file and changed property. Multiple origins can produce separate lines inside one undo step.
- Keep shortcut changes separate while a mouse button stays down. Camera paths keep the source of F, G or the double click through the next draw. A pause names the stopping control without an extra frame seek. A Comment edit cancelled because its file or row disappeared belongs to the program.
- Read `start.details.state` first. Replace it with `state.details.state` when `full` is true (tab switch, file arrival or loss recovery). Otherwise replace only supplied fields. View slots in `views` start at index zero. `active_view` starts at 1. `frame` is the drawn frame, `cursor` the playback position. Camera `center` includes follow. `rect` gives left, top, right and bottom in points. `scale` is focal length in points. Unavailable geometry is null.
- Read `path.details` with `gesture`, `view`, `what` and up to 15 `samples` as numeric rows. `fields` names columns once, starting with `seq` and elapsed `ms`. Keep target identifiers and columns changed in any row. Omitted values stay as drawn before the group. Read camera values as single precision. Path line number and time match its first sample. Group by gesture, view and path. Flush all groups by first sequence number at 15 samples in one group, before another event or at stop. Merge neighbouring path lines by sample sequence before checking gaps.
- Widget clicks take their number at frame end or before stopping. Retry a dropped full state after 250 ms. At stop include a final full state if still due. Results keep the actor across recordings. A dropped request or a request outside this recording leaves `cause` null.
- Fold in sequence order. Include every sample through the requested millisecond, even inside a group. Partial `state.views` maps zero-based slot strings to changed fields. Partial `state.panels` lists changed fields only. Other supplied top-level fields replace their whole value. After a gap, mark state unknown until the next full snapshot. Hidden tabs carry saved views. Pointer paths advance sequence only. Hover, uncommitted text, directory contents, Comment rows and edited sample data stay out.
- Window scroll and splitter paths use view 0. Per-view paths start at 1. Gesture 0 means no gesture ticket. Camera `px/py/pz` give pivot, `cx/cy/cz` drawn center. Mode 0–6 means Perspective, Front, Back, Left, Right, Top or Bottom. Add 8 for follow. Playback, scrub and step carry frame and cursor. Range `present` zero clears the bounds. Graph time pairs 0–3 cover Tracks, channels, floating marker and plate. A null pair clears zoom. Graph value uses zero-based cell and lanes a–f. Splitter and panel scroll fields apply to the window.
- Gesture kinds end in `_start` / `_end`. Read `before` and `after` in the end line. Held step keys use `step_start` and `step_end` with the key name. Timeline and frame-field seeks remain visible during playback. Playback ticks update the final frame in `playback_end`. A wheel burst ends after a short pause. An undo or redo line names the action, including its parts when available.
- Marker commands add `edit_request.details.request` with target, scope, range, method, settings and selection. UIDs use byte arrays. Match `edit_result.source.cause` to the request number. Read `details.status` (accepted, refused or failed), `accepted` and `reason`. Accepted results include `changed`. Changed results add `details.marker_sha256`, lowercase SHA-256 over the resulting tracks in change order. Feed byte 0 for deletion. For each surviving track feed byte 1, UTF-8 name byte count (u64 little-endian), name bytes, present sample count (u64 little-endian), then frame and XYZ (u32 and three f32, little-endian) per present sample. Exclude generated IDs and file metadata. Require an exact match on replay. For older results without the field require the same viewer version and matching recorded change details. Window exit ends pending edits with `window closed`. Manual stop can precede a result.
- Embedded rows keep program titles, input sources, playback stopper and reason, graph cells, filters and panel state. Identify the owner as `this file`. Hide paths, hosts, account names, searches and destinations. Keep placeholders for saved roots and hosts so Watch reports missing folder contents. Old logs may contain private fields. Older embedded recordings may lack graph state and stop controls.
- Explorer records visible SSH aliases and folder paths shown in tooltips, with totals for the lists. Folder history reports counts and scope presence. Omit marker search, file rows, file selection and clipboard, Comment bodies and sample edits. `panels.marker_order` holds legacy names and scoped orders. Each view carries sorted `group_folds`. The Anatomy list keeps its choice, open rows, scroll place and [a search that names a part](takm.md#anatomy-in-action-rows). Partial coverage includes visible folders without the full folder tree, search scope only when displayed, and named menus without all popup contents. Splitter samples with `surface` and `node` update a fraction or leaf rectangle.
- Free text comes from committed fields such as Comments and searches. SSH failures identify the host, action and a short Korean reason category. SSH login fields, Python command contents, raw subprocess diagnostics and raw input events stay private. Capture completion gives the folder path. Lines flush about once a second.
- `--bench-record-actions` with `--bench` writes a normal action log on the same read-only workload. See [benchmarks](../tak_viewer/README.md#benchmarks).
- `--action-log-demo TAKE OUT_DIR` prints the completed log path. `OUT_DIR` must be new. Contains `recording-menu.png` and the `capture/` folder. Take edits stay in memory. Destination guards apply to the output folder.

## Reader dump

| Field | Meaning |
|---|---|
| `path`, `file_size`, `file_kind` | Read path, bytes, optional `takm` (absent for TAK) |
| `metadata`, `frame_rate`, `start_frame`, `end_frame`, `warnings` | String map, Hz, bounds, read notes. Nonfinite rate → null |
| `trajectories[]` | `uid_hex`, `name`, `kind`, nullable `parent_uid_hex`, `asset_uid_hex`, `slot_raw` (unsigned), `slot_signed`. Strict reader fields |
| Trajectory recovery | `viewer_kind`, nullable `viewer_parent_uid_hex` and signed `viewer_slot`, `viewer_lenient_membership`. Use for viewer structural decisions |
| Trajectory samples | `n_samples`, nullable `first_frame` and `last_frame`, `raw16_sha256`, `gaps` as inclusive `[first,last]` pairs |
| `assets[]` | `uid_hex`, `name`, nullable `markerset_name` and `model`, `sticks[]` (`slot_a`, `slot_b`, `rgb`), `marker_colors[]` (`slot`, `rgb`) |
| Asset model | `serialization_version`, `template_code`, `joints[]` (`id`, `parent`, `offset`), `constraints[]` (`joint_id`, `slot_raw`, `slot`, `name`, `local`, `enabled`, `primary`) |
| `label_groups[]` | `uid_hex`, `name`, `labels[]` pairs of name and index, `member_rgb[]` (`slot`, `rgb`) |
| `plates[]`, `analog[][]` | Plate `name` and `corners`. Device channel arrays with `name`, `kind`, `dim`, `n_samples` |

Dump geometry = stored float values, coordinate unit unverified. Nonfinite vector components serialize as null. `gaps` covers the whole take, including frames before the first and after the last sample. Presence at frame f = f outside those runs. Count viewer template presence using `viewer_kind`. Match recorded trajectories by UID. A changed `raw16_sha256` means the raw samples differ. The digest cannot identify which samples were measured or created.

## Take summary

| Field | Meaning |
|---|---|
| `file` | `name`, `kind` (`tak` / `takm`), `size_bytes`, `progress` (`value` nullable integer, `meaning`), `frames` (`first`, `last`), `frame_count`, nullable `frame_rate` (Hz) and `duration_seconds` |
| `takm` | `seal_ok`, `comment_count`, `source_name`. Null for TAK |
| `markers` | `template`, `extra`, `unlabeled`, `unknown` counts. `assets[]` has `name`, nullable `markerset_name`, `template_count` |
| `coverage`, `window_coverage` | `frames`, `marker_total`, `min_present`, `median_present`, `complete_frames`, `missing_cells`. Window null without a range. Even-count median averages the middle pair |
| `gaps` | `frames` searched, `template`, `extra`, `other` arrays, `template_more` and `extra_more` omitted counts |
| Gap row | `name`, `uid_hex`, `kind`, `gap_count`, `missing_frames`, nullable `longest_gap` (`frames`, `length`) and `ranges` (all bounds only with `--markers`) |
| `devices`, `warnings` | `force_plate_count`, `analog_device_count`, `analog[]` with nullable device `name`, `channel_count` and `channels[]` (`name`, nullable `samples_per_frame`). Read notes array |
| `xyz` | Optional. `coordinate_units` note, `trajectories[]` with `name`, `uid_hex`, `kind`, nullable `parent_uid_hex` and signed `slot`, `samples[]` |
| XYZ sample | `frame`, `present`, `xyz_mm` ([x,y,z] rounded to 0.01 mm, null when absent, null components for nonfinite values). Coordinate unit unverified |

Coverage denominator = recorded template trajectories in that file. Empty template set gives present 0 and complete frames 0. Extra includes `skeleton_extra` and `other_parent`. Summary Progress mapping: 1 = Recorded, 4 = Labeled, other values = Unknown. Explorer's six-state menu applies to viewer rows. Static files can already contain labels at Progress 1. Analog samples per frame = 1 for scalar or verified device sampling for packed channels. Unverified packed sampling → null.

XYZ order = requested names, source trajectory order within each name, ascending unique frames. A frame list applies to XYZ only. A frame range also drives window coverage and gap search. Missing name, out-of-range frame or cap refusal → exit 2.

## Biomechanics

| Field | Meaning |
|---|---|
| `source` | Take `file` and inclusive recorded `frames` with `first` and `last` |
| `frames`, `marker_rate_hz`, `rate` | Inclusive emitted window, marker Hz (null if unknown), requested grid (`point` or `analog`) |
| `inputs` | `static_trial`, `knee_width_l_mm`, `knee_width_r_mm`, `ankle_width_l_mm`, `ankle_width_r_mm`, `mass_kg`, `height_m`. Each has `value`, `source` (`typed`, `from_static`, `missing`) and nullable `reason`. `static_candidates[]` gives ranked paths, or the typed path alone. A selected static can have a read-error reason |
| `inputs.skeleton`, `inputs.static_skeleton` | Selection `value` (asset UID or null), `source`, `candidates[]` and nullable `reason`. Walking source is `user` for an explicit request, `only_match` for a unique default, or null. Static source is `same_name`, `only_match` or null. `static_skeleton` is null until a static take is checked |
| `skeleton_candidates[]` | Walking Skeletons that match a supported profile. Same list as `inputs.skeleton.candidates`. Each row gives `asset_name`, hex `asset_uid`, `set_name`, `declared_positive_slots`, `observed_positive_slots`, `observed_positive_tracks` and `frames_with_any_set_track` (full-take frames with at least one finite XYZ in a positive-slot track owned by that asset) |
| `markers` | `role_table[]` (`id`, nullable `default_display_name`, nullable `side`, `used_by`), and `bindings` keyed by role ID. Each binding gives `source`, `static_source`, selected `static_display_name` and `walking_display_name`, hex IDs `static_uid` and `walking_uid`, counts `static_frames_present` and `frames_present`, and nullable `static_reason`, `walking_reason` and `warning` |
| `variables[]` | Selected registry rows in registry order. `id`, `group`, `label`, `unit`, `components`, `requires` (`forceplate`, `static_trial`, `model`, `body_mass` flags), `available`, nullable `missing_reason`. Pose rows add `component_units` in component order. Angle rows add `definition` |
| `series[]` | One row per selected variable and result owner. `id`, `owner` (`trial`, `plate`, `combined_plates`, `segment`, `medial`, or `joint_center`), nullable `plate_order`, `method`, `plates[]` (`uid`, `order`, `name`), nullable `missing_reason`, `reference`, `tak`. Segment rows add `segment`. Medial rows add `side` (`left` or `right`) and `joint` (`knee` or `ankle`). Joint-center rows add `joint_center_id` |
| `segment_to_joint` | Map from segment IDs to angle variable IDs. Each leg segment maps to its proximal angle. `pelvis` maps to both hip angles. Present when an angle or angle geometry is selected |
| `reference`, `tak` | Nullable grid objects with `rate_hz`, `samples_per_point_frame` and `samples[]`. Reference coordinates follow the registered calculation. TAK coordinates appear when the calculation supplies them |
| `raw` | Point grid on angle rows when available. Intrinsic XYZ degrees before applying public signs. `reference` carries the signed joint-local degrees |
| `samples[]` | Absolute point `frame`, zero-based `subsample` and `values` in registry component order. Missing row → `values: null`. Order = frame, then subsample. `reference` rows of a joint angle add `missing_markers` (track names, pelvis first) on frames without an angle because these markers are missing. Left out on every other row |
| `warnings[]` | `code`, `message` and nullable `variable_id` |

A variable is available when at least one owner supplies a grid at the requested rate. A grid can contain missing rows. Unavailable inputs or a missing rate can still yield a completed report. Missing grids and reasons stay visible. Point-only calculations have no analog grid. A file export leaves stdout empty.

If any of a forceplate's six channel blocks is absent for a frame, all of that plate's rows for the frame are missing on both grids. Nonfinite values in a present block affect only their own subsample and its point row, if any. Each affected plate emits one `forceplate_missing_blocks` warning with `plate_order`, `plate_name`, `missing_frame_count` and up to five `first_missing_frames` in the requested window. A missing contributor leaves the combined sample missing. Combined products require exactly two plates, or the plates named with `--combine N,N`. With more than two and no `--combine`, the unavailable reason lists every detected plate by order and name.

Model calculations use the full recorded point grid before output slicing. Select one Skeleton asset with a supported set name and exact primary positive-slot and joint-ID declaration. Supported sets are Conventional Full Body (39) and Conventional Lower Body (16). Observed track counts can be lower than declared slot counts. Use `--skeleton` with an exact asset name or its hex UID (case-insensitive). A matching UID takes precedence over a name. Duplicate names require a UID. With no option, a single supported asset is selected automatically. With several, model series are unavailable until the user picks one. The Lower Body profile supports pelvis and leg outputs. Whole-body COM and its derivatives are unavailable with reason `upper body markers not in this marker set`.

Compare recorded dates in Korea time (`CaptureStart`, then `CaptureStartTime`). Skip a known mismatch and try the next ranked candidate. With `--static`, check only the typed path. If either date is unknown, keep the usual filename and Skeleton checks. Check dates again before calibration.

If no date matches, set `inputs.static_trial.value` to null and give both dates of the first mismatch in `reason`. Automatic search keeps all ranked paths in `static_candidates` and sets `source` to `missing`. An explicit choice keeps only the typed path and sets `source` to `typed`. Dependent angles stay unavailable. Plate results remain independent.

Discover the same-subject, same-day static only in the walking file's own folder unless a path is typed (`--static`). `.tak` and `.takm` both count, and of two with one name the `.takm` is read. Among static assets with the walking profile, choose a unique same-name asset. With no same-name asset, use a single profile match. With multiple same-name assets or multiple profile matches and no same-name asset, refuse the pairing and list static candidates. Require matching filename subject/day when both filenames carry a session key. With an unavailable filename key, require matching nonempty Skeleton asset names. `markers.walking_profile`, `markers.static_profile` and `markers.static_match` record the profile checks and subject/day decision. Model failures leave available plate rows in the report. `--internal` adds the four virtual medial point paths to the selected variables. Request the optional `segment_centroid` group explicitly.

Repeat `--marker ROLE=NAME[,ROLE=NAME...]` to set roles for a calculation. Both files bind each designation by exact display name among named tracks eligible for the chosen Skeleton. Tracks parented to other Skeletons are excluded. Missing or duplicate matches leave the role unavailable in that file. Undesignated set roles bind by the selected Skeleton UID and positive slot. Binding rows retain the requested `designated_display_name`, `static_slot_default` and `walking_slot_default` alongside the used trajectory. The display names in `role_table` describe the conventional labels.

Body measurements are the normal input for knee and ankle widths. With no typed width, use the static medial point selected from geometry or designated by the user. A missing point leaves an unavailable width with a reason. The report warns when a designated point yields a width outside 20–250 mm.

`markers.static_extras` and `markers.extras` list named non-set trajectories in the static and walking files. Suggestions use static segment line distances and the pelvis local frame for side. Walking associations use distance to tracked static locations, with a 50 mm median limit and a 3 mm separation from alternatives. The report gives the suggestion and runner-up, the chosen segment, and the number of walking frames using the point in a fit. Repeat `--extra-segment NAME=SEGMENT` to use an extra in the selected segment. A choice requires a unique walking extra and a usable matched static position. Suggestions alone leave points out of tracking. Segment IDs are `head`, `thorax`, `pelvis`, `left_thigh`, `right_thigh`, `left_shank`, `right_shank`, `left_foot` and `right_foot`. Each fit still requires at least three noncollinear points. A refit uses the original parent landmarks and affects that segment's COM pose. Joint angles, joint centers and exported poses use no extra.

Marker sources are `default`, `designated`, `static_geometry`, `virtual` and `typed_width`. `frames_present` counts finite frames of the used walking track or virtual point over the recording. Two sets of leg axes exist. COM and segment centroids use the approved gait template, where the thigh and tibia markers set the side axes and the static's inner points or typed widths set the joint radii. Joint angles, joint centers and exported poses use the official set only (below). Both share the static input, the pelvis and the CODA hip landmarks.

Joint angles use the official Motive set only. No inner marker counts, in the static or while walking, moved, renamed or missing. Widths, THI and TIB have no part either. Read X (bend). Y and Z follow the assumption about the side axis. Thigh relative to pelvis gives hip, shank relative to thigh gives knee, virtual foot relative to shank gives ankle.

1. Static: average each marker over its finite frames. Pelvis line = pelvis X axis, LASI→RASI. Knee center = KNE moved 70 mm inward along it, ankle center = ANK moved 50 mm. Shank Z runs from ankle to knee center, its X is the pelvis line made square to Z. The virtual foot has the shank's axes and holds ANK, HEE, TOE, so the static ankle reads zero.
1. Each frame: fit pelvis (three of its four markers are enough) and foot (all three). Side axis of thigh and shank = unit sum of the static pelvis line carried by the pelvis and the same line carried by the foot.
1. Foot line over 60° from the pelvis line → a wrong foot marker, no leg turns that far. The foot counts as hidden for the side axis on that frame. The ankle angle keeps the foot as it is, so it still shows the mistake.
1. Same 70 and 50 mm along the side axis give knee and ankle center. Thigh Z = knee center to hip, shank Z = ankle to knee center, X = side axis made square to Z.
1. Pelvis or foot hidden → side axis keeps its direction in the one that is seen, on a straight line from the last to the next frame with both, over any length. Before the first and after the last it stays. Never both → direction of the static. No step, no mark.
1. Needs per frame: hip = pelvis, KNE. Knee = pelvis, KNE, ANK. Ankle = KNE, ANK, HEE, TOE. Static needs the four pelvis markers and KNE, ANK, HEE, TOE of the leg.
1. `missing_markers` names what is missing on that frame among the markers of the failed fits: pelvis markers only when those left do not fix the pelvis (fewer than three), foot markers only for the ankle. A marker without any track in the take is not named. See its `walking_reason` in `markers.bindings`.

Known in lab takes: ANK on the inner ankle. The ankle angle is useless there. Hip stays right, knee X is some degrees off, because the ankle center comes from ANK. A foot marker that is wrong by less than the 60° still pulls hip and knee along. A static with the pelvis turned from the knees shifts hip and knee X by a constant for that person and day. Measured on all takes

Reference coordinates from TAK XYZ are `(X, -Z, Y)`. Form reference transpose times moving, with pose axes as columns. Decompose intrinsic X-Y-Z (`Rx·Ry·Rz`). At gimbal lock set Z to zero. Static zeroing and angle unwrapping are disabled. No lab template or CLI_anything result matches these angles by design. The check compares COM and COP with CLI_anything and the angles with a second version in numpy.

`definition` gives the moving and reference segment IDs, joint center ID, decomposition order and `component_signs` in X/Y/Z order. Both sides give positive X for hip and knee flexion and ankle dorsiflexion. Multiply raw knee X by −1 on both sides and raw Y and Z by −1 on the left. Components are degrees.

`model.joint.center` (`joint_center` group) and `model.segment.pose` (`segment_pose` group) are public and included by default. Both use the tracked model poses on the point grid at double precision. `--internal` adds virtual medial point diagnostics.

Joint centers come from the angle poses. The pelvis carries each CODA hip landmark. Knee and ankle centers lie 70 and 50 mm inward of KNE and ANK. Pose rows cover the pelvis and both thighs, shanks and virtual feet. `left_foot` and `right_foot` rows are the virtual feet. Their origin is the static knee center and their distal point the static ankle center, both carried by the foot markers. In `model.segment.centroid` the same IDs mean the COM feet. Component order is origin XYZ, X-axis XYZ, Y-axis XYZ, Z-axis XYZ, proximal XYZ and distal XYZ. The proximal point is the pose origin. Positions use metres and axis directions are dimensionless.

A center sample follows its angle's validity. A pose sample is present while at least one available angle uses that segment as its moving or reference segment. Missing frame samples use `values: null`, as on angle rows. Input failures give the angle reason on dependent geometry rows.

## Take check

`check.json` at the requested root. Each picture folder uses role + take stem, with unsafe characters replaced and suffixes on collision. See [Capture](#capture) for per-folder files. `complete` measures run completeness. Comparison differences and ineligible slot comparisons are observations.

| Field | Meaning |
|---|---|
| `reference_role`, `coordinate_units`, `frames`, `views`, `select` | Baseline role, unit note, chosen `{frame,reason}` rows, view keys, selection names |
| `picture_options`, `pictures_requested`, `complete` | Capture `size` (width/height px), `fit`, nullable `trail` (frames), booleans `names`, `sheet`, `ui`. Run and completion flags |
| `files[]` | `path`, `role`, nullable `summary`, `frames[]` (`frame`, `template_present`, `template_total`, `missing_template`), nullable `pictures`, `tak_unchanged`, `errors` |
| Picture audit | `folder` relative to report, `expected_shots`, `complete_shots`, `notes`, nullable `tak_unchanged` |
| `files[].adjustments` | Same as capture, including numbers-only checks. Null without shared bounds or readable file. Missing-name capture notes keep exit 1 even with all PNGs present. |
| `comparisons[]` | Other `file_index` (zero-based), `role`, `slot_comparison`, optional `uid_error`, flattened UID fields when pairing succeeds |
| UID comparison | `frame_range_equal`, `frame_rate_equal`, `reference_template`, `other_template`, `reference_only` and `other_only` counts by kind, plus `rename_count`, `role_change_count`, `shared_name_count`, `renames`, `role_changes`, `shared_names` |
| UID rows | Rename rows have `uid_hex`, `reference_name`, `other_name`. Role changes add `reference` and `other` roles (`kind`, nullable `parent_uid_hex` and `slot`). Shared-name rows have `name`, `reference_uids`, `other_uids` |
| UID sample groups | `marker_set[]` with `uid_hex`, nullable reference/other `_name` and `_kind` fields, `structural_role_changed`, `samples`. `top_distance_uids`, `marker_set_totals`, `extra_markers` with `reference`, `other` kind counts and `samples` |
| Slot status | `status` = `compared`, `incomplete` or `skipped`. Skipped has `reason` = `different_template`, `undetermined_template`, `ambiguous_assets` or `slot_outside_template` |
| Slot comparable fields | `assets[]` (`template_name`, `template_size`, `reference_asset_uid_hex`, `other_asset_uid_hex`). `slots[]` with zero-based `asset_index`, signed `slot`, `reference_name`, `other_name`, `reference_uids`, `other_uids`, nullable `samples` for duplicate slots |
| Slot sample groups | `totals` in sample stats format, `top_distance_slots` (`asset_index`, `slot`), `name_differences` adds both names |
| Sample stats | `reference_only`, `other_only`, `both_present`, `compared_frames`, nullable `max` (`frame`, `mm`) and `mean_mm`, `above_1_mm`, `above_20_mm` |

Distances in mm by viewer convention. Coordinate unit unverified.

## Capture

Print `capture: N shots -> PATH` and a WSL spelling when available. Shot PNGs use `f<frame6>_<view>.png`, with `sheet.png` when requested and available. Y points up. Camera distance uses metres and positions use the viewer's mm convention. Coordinate unit unverified. Preserve successful files if some writes fail.

| Field | Meaning |
|---|---|
| `tool`, `tak`, `tak_wsl`, `tak_unchanged` | Tool caption, input path, nullable WSL path, size/mtime match |
| `frame_rate`, `start_frame`, `end_frame`, `units` | Hz, frame bounds, coordinate convention. Nonfinite rate → null |
| `views`, `fit`, `select`, `sheet`, `notes` | View keys, fit mode, selected names, nullable sheet filename, render notes |
| `adjustments` | `missing_names`, `list_names` command, inclusive `allowed` pair and `frames[]` with `requested` and `used`. Check uses common bounds. Clipping alone keeps exit 0. |
| `shots[]` | `file` (PNG basename), `frame`, `time_s` from take start, `view`, `view_label`, `camera`, `markers`, `missing_template`, `selected` |
| `camera`, `markers` | `pivot_mm`, `yaw_deg`, `pitch_deg`, `distance_m`, `fov_deg`. Counts `template_present`, `template_total`, `extra_present`, `unlabeled_present`, `unknown_present` |
| `selected[]` | `name`, structural `kind`, `present`, nullable `xyz_mm` as in summary |

## Screenshots and PNG comparison

`--shot-label` shows QuickLabel edits in memory. With `--range A-B`, use only A–B, show yellow `Only A–B` and disable the limits and All. Otherwise start with All off. Label the whole Unlabeled track. Named tracks stop above 45 mm/frame or over 10 missing frames. All on ignores both breaks.

Repeat `--overlay FILE` in view order. A second pass fills slot 3. Use `--hide 1|2|3` for the corresponding file. `--shot-overlay-picks` takes a headless PNG of 2–4 file tags with pick order and the first tag's menu.

Standalone screenshot writes the requested full PNG unless `--crop-only` is set. A requested crop writes `<stem>.crop.png`. Empty or hidden crop → exit 1. Every PNG is compressed. Older builds saved full pictures uncompressed: file bytes differ, points do not, so compare with `checks/compare_png.py`. Full and crop PNG sizes are checked after writing. Print `screenshot saved: PATH (WxH)` per image and `screenshot (WSL): PATH (WxH)` where available. Help-window and SSH screenshot hooks have their own printers and options.

| Region sidecar field | Meaning |
|---|---|
| `size` | Full image `[width,height]` in pixels, even with crop-only |
| `pixels_per_point` | Display scale used to map window points to pixels |
| `regions` | Visible region name to clipped full-image `[x,y,width,height]` pixels from upper left. `footer` = status bar. Hidden, empty or undrawn regions omitted |

With `--regions`, save the sidecar as `<stem>.regions.json` and print its location without a dimension suffix.

| PNG comparison JSON field | Meaning |
|---|---|
| `size_a`, `size_b`, `size_mismatch` | Input `[width,height]` in pixels and mismatch flag |
| `different_pixels`, `different_pixels_outside`, `different_pixels_ignored` | Count of changed or missing pixels overall, outside and inside the ignore union |
| `bbox_all`, `bbox_outside`, `bbox_ignored` | Nullable `[left,top,right,bottom]`. Right and bottom are exclusive |

A size mismatch exits 1 even if the ignore union covers every changed pixel. Optional diff image marks outside changes magenta and ignored changes amber.

## TAKM verification

Conversion stdout carries output path, source and output size, dropped camera bytes and elapsed time per successful file. The fields are the same whichever layout 2 form is written. With a sibling CSV, it reports imported Comments and any skipped rows. With verification it also carries the verdict. A failed verdict leaves the new TAKM for inspection. Conversion writes no JSON receipt. Use the verifier to get one later.

`--to-takm` writes layout 2 to a new destination. TAK conversion writes `hybrid-compact-fp-v1` when the take fits the hybrid layout and the complete file is smaller than the ordinary archive, otherwise ordinary layout 2. `--verify-takm` reads layout 1 and layout 2 including both profiles. For TAK-derived layout 2, the fixed verdict includes the archive seal and recovered layout 1 seal. Source checks compare logical streams by original ordinal, including duplicate paths. Report an incomplete final Comment member separately from fixed integrity.

| Field | Meaning |
|---|---|
| `takm`, `source`, `source_selection` | Input, nullable source path, one of `sibling`, `explicit`, `source_dir`, `none` |
| `verdict` | `identical`, `edited`, `no_source`, `failed`. A `failed` verdict makes the command exit 1. `no_source` covers structure and seal checks without a source |
| `source_before`, `source_after`, `source_unchanged` | Nullable source stamps (`size` bytes, `mtime_ns` since Unix epoch) and comparison flag |
| `checks` | `layout_version`, `header_table`, `fixed_seal`, `source_name`, `source_size`, `source_sha256`, `retained_streams`, `dropped_streams`. Each has `pass` (true, false or null if skipped) and `detail` |
| `changed_streams[]` | Original zero-based `index` and `name`. Duplicate names keep separate rows. Marker edits may change unique Nodes/Channels streams. A Progress edit may change only the Progress property in unique MetaData |
| `comments` | Independent tail `pass` and `detail`. Nullable `live_count`, `malformed_lines`, `skipped_lines`, `cut_tail` |

## Comments

| Output | Fields |
|---|---|
| Type settings | `schema_version` (1), `path` (config file or null), `source` (`saved`, `missing`, `broken`), `message` (string or null), `types` (ordered array of `{name, meaning}`). Missing/broken uses defaults |
| Single list | `file`, `comments`, `skipped_lines` (includes cut row), `malformed_lines`, `cut_tail` |
| List row | `number` (shown in windows: 1, 2, 3 in ID order, counted before `--by`, changes when an earlier Comment is deleted), numeric `id` (stored, never changes; pass this to `--pick-comment`, `--edit-comment`, `--type-strip` and `pick_comment`), `markers` (names), inclusive `start`/`end`, `type` (stored text, including retired and unknown values), nullable `type_meaning` (snapshot at assignment), `text`, `time` (last effective event), `by` (`agent`, `viewer`, `legacy`) |
| Batch list | Single-list fields plus `live_count` (before filtering), `tail_note` (header/UTF-8 diagnostic or null), `error` (string or null). Unreadable file → empty `comments`, null counts/flags, error string. Positional order or sorted directory paths |
| Add success | `file`, `added`, `skipped_existing`, `live_total`, `fixed_unchanged`, `dry_run`. Rows carry `markers`, `start`, `end`, `type`, `text`, plus nullable `number` (as in list rows) and `id` (both null for a planned add or duplicate earlier in current batch). Skips add 1-based `row`. Dry-run total = current live count |
| Batch add | Receipt array sorted by input path key. Validated targets have add-success shape when the batch runs. Validation failure returns one `{file,status,error}` per target, status `not_written`, error null for targets with no reported issue. Late append/I/O failure can leave earlier successful writes. Failing target has status `failed`, later targets have `not_written` |

## Live windows

`--send PID --list-settings` locally returns `on_off`, `values` and `panels` in row state. `--set NAME=VALUE` returns live state. Read `working_range` for green endpoints, `range` for yellow, `speed` for multiplier, `reverse` for direction. Camera reports preset, follow, pivot, yaw, pitch, distance and vertical field of view (angles in radians). See `display` for scene switches, overlay slots, graph layout, panel visibility and anatomy status. Read `tab_discard_token` again after any edit before closing a dirty tab.

Read `display.scene` for booleans `plates`, `plate_light`, `force_arrow`, `plate_numbers` and nullable numbers `arrow_size`, `minimum_force`. Entered sizes range from 0 through 1000. Null uses each plate's stored value or its fallback. The selected graph plate is independent.

Camera pivot includes active follow. Display includes `pick_ids`, `hidden_ids` and `checks`. `pick` and `pick_side` (0 left, 1 right, 2 midline, null for the whole row) name the list row when the choice is exactly one row, else both are null. `checks` has one entry per Anatomy row with something chosen: `row`, `name` and `left`, `right`, `middle`, each `none`, `part` or `all`. Empty without a body. Unsaved items include `surviving_holders` for view removal. Read `overlay_tokens` by 2, 3 or all, and `close_tokens` by others or all. Saved-only close skips pending writes. Static choice returns a pending job, then state or error via lookup. `anatomy_lower_only`, `anatomy_notes`, `anatomy_error` and `anatomy_activity_error` tell what the window does not write.

`--only` prints its own numeric PID once at window initialization. List reads the live registry for the current data root and prints `[]` when empty. Wait polls the matching entry every 100 ms. Absent PID prints no JSON. Timeout with legacy entries can return a list-shaped entry without load state.

| Field | List | Wait |
|---|---|---|
| `pid`, `session_id`, `interactive_desktop`, `version`, `only` | Numeric PID. Other fields nullable when unavailable. Desktop flag means an actively connected Windows user session | Same |
| `tabs` | Nullable. Each tab has `name` and `views[]` in slot order | Same shape. Launch snapshot retains original named files, including failed or closed views |
| View `slot`, `file`, `overlay` | Zero-based view slot, loaded file path, nullable slot 2 path | Slot, requested file path, nullable requested slot 2 path |
| View `overlay_3` | Loaded slot 3 path, omitted when empty | Requested slot 3 path, omitted when empty |
| View `overlay_loads` | Omitted without launch overlays. Per-file launch results for a live view | Same results, including failed or closed views. Items have file number `slot` (2 or 3), `file`, `state`, optional `error` and `markers_ms` |
| View `state`, `error`, `markers_ms` | Omitted | Omitted when unavailable. State = `loading`, `ready`, `failed`. Failed view carries reason. Marker time is ms from that view's open start |
| `first_tab_draw_ms` | Omitted | Present after the first marker frame. Milliseconds from app build start, excluding OS/GPU presentation |

Ready means primary marker data and startup controls applied, and requested overlay markers installed. Deferred analog is outside this wait. Timeout or file failure uses the same object shape. A failed primary or overlay makes wait exit 1. So does a span outside the take: the view is open on the whole take, `state` is `failed` and `error` names the span and the take's frames.

## Diagnostic outputs

| Command | Format and fields | Schema and exit |
|---|---|---|
| `--dump-device-signal` | JSON file with `fs` (Hz), `samples_per_frame`, `device`, `channel`, `chain`, `raw`, `processed`, `skipped_runs`. Signal values in channel units, nonfinite → null | Unversioned. 0 done, 1 failure |
| `--bench-load` | Stdout line prefixed `bench-load-json:`. Requested/retained file counts, `ui_rendered`, `ui_file_cap`, `app_file_cap`, `memory_semantics`, `all_markers_ready_ms`, `all_forceplates_ready_ms`, nullable `baseline_memory`, `final_memory`, `resident_delta_bytes`, `retained_marker_count`, per-file `files`. Native memory in bytes | Schema 1, untagged producer. 0 done, 1 load failure, 2 arguments |
| `--bench --bench-trace` | Stdout line prefixed `bench-trace-json:`. `cpu_clock`, `off_cpu_meaning`, `dropped_frames`, `frames[]` with phase, frame, wall/CPU/off-CPU ms, UI passes, shapes and primitives. CPU-derived fields nullable | Schema 1, untagged producer. 0 done, 1 failure, 2 arguments |
| `--ssh-list`, `--ssh-open` | Stdout JSON lines by `stage`. Probe stages carry `elapsed_ms`, nullable `connect_ms`, `list_ms`, `markers_on_screen_ms` and `open_elapsed_ms`, `bytes_received` (helper JSON/framing/binary, excludes SSH encryption), `python_command`, `markers_kept`, `preview`, `worker_running`, `note` and `diagnostic`. `markers_on_screen` can be a preview. `exact_markers_ready` records the installed exact take. List stage `listing` carries path, count, truncated, drive source and named path entries. Edit stage `remote_edit_result` carries `result` | Unversioned. 0 done, 1 failure, 2 arguments |
| `--ssh-timeline OUT.json`, `--ssh-milestone-shots NEW_DIR` | JSON lines with `event`, `ms_from_click`, stage payload `bytes`, and optional `frame`, `pixels`, `ui_ms`, `raster_ms` and `png`. `summary` includes `slowest_frame_ms`, `swap_frame_ms` and unavailable milestones. First-pose milestones are `first_pose_received`, `first_pose_installed` and `first_pose_frame`. `first_packet_received` remains the preview or legacy reply. Packet rows report the codec and optional `server_wall_ms`, `server_cpu_ms` and `first_byte_ms_from_click`. Server preparation starts at dispatch or after the previous packet flush. The first-byte time is when the reader first sees the response header. `exact_installed` and `forceplates_installed` include `sha256` and `samples` from the corresponding uncompressed channel block, with all stored records counted. The first forceplate raster follows install and may show idle plates. PNGs use the actual offscreen software raster. Frame timing includes egui update and tessellation. Output paths must be new. | SSH timeline schema 1. 0 done, 1 failure or timeout, 2 arguments |
| `--ssh-dump` | Reader dump plus `marker_samples` (`frames`, `xyz_bits`) and `analog_samples` (`frames`, `value_bits`). Unsigned bit patterns of stored float32 values. Markers-only runs add `markers_only: true` and leave analog incomplete | Reader dump schema 1 with SSH fields. Exit follows SSH harness |
| `tak_ssh` | List JSON, or read-stage lines with `stage`, `elapsed_ms`, `markers`, `frames`, `analog_devices`, `analog_pending` and optional `data`. `reference-stdin` emits a reader dump with the SSH sample fields | Unversioned stages. Nested dump schema 1. 0 done, 1 failure or bad arguments |
| `--ssh-test-progress` | `listed_progress` has `rows[]` with `name` and nullable `progress`. A verified write adds `saved_progress` with `before`, `after` and `seal_verified`. Bad arguments print a reason and usage to stderr and produce no JSON | Unversioned |
| `--ssh-workspace` | Screenshot of restart state. The `workspace_restart` JSON line carries `alias`, `path`, `platform`, `root_restored`, `not_connected`, `collapsed` and `no_startup_network` | Unversioned |
| `--bench` text | Marker-on-screen and forceplate-ready time, open phase ms, memory, loading/playing frame time average and max, and graph completion after N playing frames. Includes any requested workspace, overlay and EMG measurements | No JSON without trace |
| GRAPH gesture benchmarks | Gesture, layout, marker and frame counts, changed frames, mean and max ms. Final settle time and value/time extents. `--bench-trace` adds the same trace shape with phase `gesture` | Trace 1 when requested |
| `--bench-progress` text | File, file bytes, saved progress label, bytes read and elapsed ms | Unversioned |
| `--bench-edit` | Document dimensions, range, selected UIDs, in-memory hides, rounds and cold/warm summaries. Action timestamps are milliseconds from dispatch. Includes preparation, calculation, patch, worker view rebuild, commit with undo, publish, tessellation and CPU paint. Windows first presses time opening the guarded source. WSL fast checks also time the final path query. Set `TAK_BENCH_FILLED_BYTES` to include `filled_bytes` as hex after timing, with each committed hide's UID, two 32-bit bounds and packed samples. Prepared runs include bilateral cache bytes in `background_preparation.long_cache_bytes`. Missing stages are null. No take or settings writes | Schema 1 |

Bench-load `files[]` fields = `file`, `file_bytes`, `markers_ready_ms`, `forceplates_ready_ms`, nullable `markers_memory` and `forceplates_memory`, `deferred_analog_devices`, `analog_values_loaded`, `full_read_fallback`, nullable `analog_fallback_reason`, and `steps_ms` as `[name,ms]` pairs. Memory objects carry `resident_bytes` and lifetime `peak_resident_bytes`. Failed inputs can be absent from `files`.

Trace frames carry `frame`, `phase`, `since_open_ms`, `ui_passes`, `shapes`, `primitives`, `path_points`, `cached_mesh_vertices`, `output_vertices`, `wall_ms`, `ui_wall_ms`, `tessellation_wall_ms` and thread CPU/off-CPU counterparts for total, UI and tessellation. `details[]` rows carry `name`, nullable `view`, inclusive `wall_ms`, exclusive `self_ms`, `points`, `vertices` and `background`. CPU timing excludes GPU presentation.

With `--bench-prepare-pattern --bench-trace`, an additional `bench-pattern-phases-json:` line records the preparation worker's phases after playback measurement. Each row has `name`, `start_ms` and `end_ms` from the same file-open clock as `since_open_ms`. A measured frame spans from `since_open_ms` to that value plus `wall_ms`. The `cancel_window` phase is the initial wait before file reads or solver work.
