# TAK 뷰어 사용법

`.tak`과 `.takm` 파일을 열어 마커와 그래프를 살펴볼 수 있어요. 주석은 `.takm`에만 저장해요.

## 파일 열기와 화면

파일을 열기 창에서 선택하거나 창에 끌어 놓아요. EXPLORER에 폴더를 추가해 파일을 고를 수도 있어요. 화면은 최대 네 개까지 열 수 있고, 각 화면의 재생 막대로 프레임을 옮겨요. 패널은 탭을 끌어 옮길 수 있어요.

마커를 선택하면 이름, 빈 구간과 좌표 그래프를 확인할 수 있어요. 파일에 힘판이나 아날로그 장치 정보가 있으면 장치 패널에서 살펴봐요. EXPLORER의 파일 오른쪽 클릭 메뉴에서 같은 화면에 다른 파일을 겹쳐 볼 수 있어요. 겹치려면 두 파일의 조건이 맞아야 하며, 맞지 않으면 화면에 이유가 나와요.

## 주석

`.takm`을 열면 Comment 버튼이나 `M` 키로 주석을 만들 수 있어요. COMMENTS 탭에서 목록을 보고 고칠 수 있어요. `.tak`에는 주석을 달 수 없어요. 파일 메뉴나 COMMENTS 탭에서 `.takm으로 저장`을 선택해 사본을 만들어요. 현재 변환은 이미 있는 `.takm`을 덮어쓰지 않아요.

주석 저장은 뒤에서 진행해요. `saved` 표시를 확인한 뒤 파일을 닫거나 다시 여세요.

변환할 때 TAK 옆에 예전 `<이름>.comments.csv`가 있으면 완전한 주석 줄을 가져와요. CSV 원본은 그대로 남아요. [TAKM 파일 형식](../docs/takm.md)에 저장 방식이 있어요.

## 캡처와 명령

메뉴의 **파일 → 화면 캡처 저장** 또는 `Ctrl+Shift+S`로 그림을 저장해요. 명령줄에서도 실행할 수 있어요. 아래 파일 이름은 예시예요.

```powershell
tak_viewer.exe --capture sample.tak --headless --frames 100,200 --views top,side
tak_viewer.exe --headless --screenshot scene.png --frame 100 sample.tak
tak_viewer.exe --dump sample.tak data.json
tak_viewer.exe --to-takm sample.tak
```

기본 캡처 위치는 인식된 저장소의 `experiments/tak_captures/` 아래예요. 저장소를 찾지 못하면 시스템 임시 폴더의 `tak_viewer/captures/` 아래에 저장해요. `--capture`에 `--out <폴더>`를 붙여 경로를 직접 정할 수도 있어요. 판별과 보호 규칙은 [구조 문서](../docs/architecture.md)를 보세요.

`--dump`, `--screenshot`, `--capture`는 `.takm`도 읽어요. 명령으로 실행할 때는 주석을 추가하지 않아요. 출력 경로가 보호 대상이면 저장을 거부해요.

## 미확인

좌표 단위와 좌표계, Motive와의 호환성 및 화면의 동일성은 검증되지 않았어요. 파일을 읽을 수 있다는 사실과 Motive에서 같은 결과가 나온다는 주장은 달라요.

<!-- public-features-v0.32 -->
## 마커 편집과 원격 파일

`Labeling`에서 마커 이름을 붙이거나 뗄 수 있어요. `Edit Tools`에서 빈 구간을 채우거나 움직임을 부드럽게 고칠 수 있어요. 선택 구간과 마지막에 고른 마커를 확인하고 실행하세요. Delete는 선택 구간의 마커 점을 지우며 구간이 없으면 현재 프레임만 지워요. Ctrl+Z / Ctrl+Y로 되돌리거나 다시 할 수 있어요.

Ctrl+S로 편집을 `.takm`에 저장해요. 저장하지 않은 내용이 있을 때 닫거나 다른 파일로 바꾸면 저장 여부를 물어요. GRAPH에서 끌어 편집 구간을 고를 수 있고 Ctrl+W로 화면을 닫아요.

Windows의 EXPLORER에서 SSH 연결을 설정해 서버 파일을 읽을 수 있어요. 원격 파일은 메모리에서 읽으며 원격 파일 편집과 주석 저장은 지원하지 않아요.

## Controls

`Help → Controls` opens `Controls`, with grouped shortcuts in short English. Move or resize the window. Scroll its body for more.

Exact modifiers required; focused text/popup/edit/held-M/capture priority → input rules.

| Input | Action |
|---|---|
| Left click / Ctrl+click / Shift+click | Select / toggle / add marker. Plain blank click clears. |
| Click / Ctrl+click a muscle | Choose it alone, again clears / add or remove it. Esc clears |
| 3D Alt+click | Inspect one marker without QuickLabel or plate picking. |
| 3D Ctrl+A | Select visible markers in the last-clicked 3D view at its current frame. |
| `View → Distance / Angle` | Toggle the readout for two or three selected markers. Select the angle vertex second. |
| `View → 3D View → Center of Mass (COM)` | Show the 7 cm ball and its floor point from eight markers. Default off. |
| Anatomy → `Joint Bars` | Click the label to show or hide all eight bars. Click its arrow to set one scale for all files and panes. Choose a number to compare takes or Auto for one scale per take. The viewer remembers your choice. |
| Anatomy static row | Click the file name to pick a static file. `×` forgets a remembered or window pick and searches again. |
| Left drag / Ctrl+drag | Box-select / add box; nearest release marker primary |
| Right drag / middle drag / wheel | Orbit / pan / zoom |
| Click a panel name in the top bar | Open the panel, bring it to the front, or close it when in front |
| Ctrl+B / Ctrl+J / Ctrl+Alt+B | Toggle left / bottom / right panels |
| Right-click 3D point | Selected Markers count, Marker Info, Label Marker for free points, Unlabel Marker(s) for named points. Keep existing selection on any selected point |
| 3D double-click / F / Shift+F | Double-click fits the selected marker. With GRAPH outside key focus, F fits selected and Shift+F fits all in the 3D view under the pointer, except plain F with a yellow range after a click or drag in the yellow band. Over the playback bar, see the next row |
| F / Shift+F over the playback bar (timeline, yellow band, green strip, buttons) | Set the green working range to the yellow range / whole file. Plain F without a yellow range does nothing. After a click or drag in the yellow band with a yellow range, plain F sets it to that range, even with the pointer elsewhere |
| Plate click / plate `3D` in the GRAPH list | Toggle chosen plate graph |
| Space | Play/stop |
| Reverse | Toggle reverse direction at same speed; Space plays/stops chosen direction |
| →/←, ↑/↓, Home/End | ±1, ±10, first/last frame |
| Q / D | Switch QuickLabel on or off. Off at app start. The choice stays for every file, view and tab until the app closes |
| QuickLabel plain 3D click | With QuickLabel off, select only. With it on, assign armed label to clicked point. Colliding points become FKA tracks named after the clicked point. Same label with points in scope shows `already set` and follows Increment |
| S / A | Next/previous visible label, down the left column, then the right |
| Unlabel / Shift+D | Release points as FKA tracks in pick order. Keep the old row, target and mode. 3D counts only points present at this frame |
| Delete | Remove selected samples at once in the inclusive edit range or entire take. Ctrl+Z restores them. Focused lists may own Delete |
| C / Shift+C | Cubic / Pattern Based fill |
| Ctrl+Shift+C | Model Based unavailable. Requires an asset solver |
| X / Shift+X / Ctrl+Alt+X | Smooth selected-range / all-markers-range / all-markers-full-take |
| Shift+R | Reconstruct: replace all points and remove all names. Ctrl+Z brings them back |
| Z / Shift+Z | Select the whole next or previous gap. Stop at the earlier middle frame. |
| V / B | Set yellow edit range start / end at this frame |
| Shift+B / Shift+V | Clear edit range / use the whole file |
| `[` / `]` | Set green working range start / end at this frame |
| Shift+[ / Shift+] / `Reset` | Reset working range to full file |
| G / `View → Follow Selected (G)` | Toggle tracking in focused scene / active view |
| `View → View Direction` | Perspective / Front / Back / Left / Right / Top / Bottom |
| L / `View → Marker Names (L)` | Toggle 3D marker names. Hover names and the QuickLabel target stay visible |
| Ctrl+O / Ctrl+Shift+O / Ctrl+L | Open file / add folder / open by path |
| Ctrl+T / Ctrl+Shift+T / Ctrl+W | New tab / reopen closed view or tab / close focused view |
| Ctrl+Tab / Ctrl+PageDown | Next tab |
| Ctrl+Shift+Tab / Ctrl+PageUp | Previous tab |
| F2 | Rename active tab outside the WORKSPACE list. Enter commits, Esc cancels |
| PageDown / PageUp | Next / previous file from the same folder |
| Ctrl+Shift+S | Save screen captures |
| Ctrl+S | Save active edit document |
| Ctrl+Z or Ctrl+Alt+Z / Ctrl+Y or Ctrl+Shift+Z | Undo / redo |
| List Ctrl+click / Shift+click / Ctrl+A | Toggle / range as displayed, down the left column then the right / all; last-clicked list focus |
| WORKSPACE Enter / Ctrl+Enter / F2 / Delete | Open / open beside / rename TAKM / move TAKM to trash |
| WORKSPACE Ctrl+C / Ctrl+X / Ctrl+V | Copy / cut TAKM / paste with the app file clipboard |
| WORKSPACE Shift+Alt+C / Shift+Alt+R / Shift+Alt+F | Copy path / show in File Explorer / find in focused folder |
| Frame number drag | Up/right positive, down/left negative; Shift fast; click types number |
| Upper timeline / floating-graph click/drag | Seek frame |
| GRAPH curve click / drag>4 pt | Seek / inclusive edit range, current frame unchanged |
| GRAPH curve right-drag up/down | Zoom value scale of pressed lane in/out. `Auto Extents` resets it |
| F / Shift+F after click in GRAPH | Fit yellow range / whole take, play only there, and reset value zoom. No range = F does nothing |
| `Zoom Fit` / `Lock Selection` | Fit yellow range / pin or release markers of `Selected` and `Combined` cells |
| GRAPH ▶ / name, letter or checkbox in the list | Open the list / add a graph. Click a lit one or × to close it |
| GRAPH shape button | Rows × columns, ready and saved layouts |
| Tick force plates in the GRAPH list / `Time` `Floor` beside a COP name | Add plates up / lines over time or the path on the floor |
| Drag a GRAPH name onto a cell / drag a cell name | Replace / swap or move |
| Enlarge icon beside a cell name / Esc | One cell fills GRAPH / return |
| GRAPH red gap bar drag | Seek |
| Tracks row click / Ctrl+click / Shift+click / Ctrl+Shift+click | Select / toggle / select through anchor / add anchor range. Keeps edit range |
| Tracks row left-drag >4 pt horizontally | Pick edit range. Start right of names. Keeps selected rows and frame |
| Tracks → Merge Up / Merge Down | Ctrl-click one named and one free row. Keep named / free track. Yellow range or whole take. No shortcut |
| Tracks frame strip click/drag | Seek |
| Lower band drag / blank click | Pick / clear range |
| Green handles / `Working Range` `Start` and `End` numbers | Set playback bounds; Enter/blur commits valid frame, Esc cancels |
| Esc | Close the top menu or window, or leave a text field. Else cancel the running operation, then range/selection rules |
| Enter in Comment edit | Save draft |
| Enter right after a new Comment | Write its text over the 3D. Enter saves, Esc leaves it empty |
| M hold / tap, Comment button | Held interval / picked range or current frame |
| T | Cycle representative Comment type |
| Timeline Comment click / right-click | Jump/select / delete single |
| 1 / 2 / 3 or file tags | Toggle that file in the active view |
| Ctrl/Shift-click file tags | Pick 3D views in order. Right-click a pick to lay files over the first view. Esc clears picks |

Follow and projection per view. Right drag leaves orthographic mode. `View` trail switch draws up to eight selected markers. 3D behavior.

Fill Gaps offers Constant, Linear, Cubic (default) and Pattern Based. Select one or more tracks for Pattern Based. Fill Target lists the selected tracks. Drag a frame range and use Fill Selected or Shift+C. Fill All uses the full take for the selected tracks. Max. Gap Size limits the full gap length in frames and defaults to 1000. Longer gaps count among the remaining gaps. Edit rules · Undo table

QuickLabel, 3D `Label Marker` and Unlabel follow the direction arrows. Without a yellow range, label the whole Unlabeled track even with `All` off. For named tracks, leave `All` off to stop at a break when changing or removing a name. Start at the current point. Stop before motion above `Max Spike` (45 mm/frame) or a gap longer than `Max Gap` (10 missing frames). In `Range (mm / frame)`, drag a number or click and type. Check `All` to ignore both limits.

Pick a yellow range to work only inside `Only A–B`, including both ends. All three controls dim. Clear the range to use the same settings again.

Labeling honors saved 3D-selection link and increment settings. A/S steps through visible labels. Right-click a free 3D point → `Label Marker` to choose a name. Right-click a named row to unlabel it. `%` shows the take share with a point.

## Agent commands

`tak_viewer --commands` prints a short JSON index with purpose, effects, existing window requirement and a details command. Use `tak_viewer --commands summary --send` for one or more entries with or without leading dashes. Use `tak_viewer --commands all` for the full catalogue. Missing flags mean false. Missing conditions add no restrictions. Unknown names return 2 with suggestions. Replace sample paths and PID before use. `--bench-prepare-pattern` enables development-only pattern preparation with `--bench`.

Run `tak_viewer --commands edit edit-recording settings`. Pick one entry in `request_examples`. Check its prerequisites. Write `request` as JSON to the path after `--from` and run `command` with the viewer. Use a fresh output for each edit. List track names, IDs and all gaps with `--dump FILE OUT.json`. Default summary gaps omit unlabeled tracks.

Use `--joint-bars` or `--emg-colors --emg-map MAP` with an Anatomy screenshot or capture. A headless run never borrows personal bindings. MAP is a JSON array, for example `[{"device":3,"assignments":[{"channel":0,"structure_id":"tibialis_anterior_r"}]}]`. Count devices including plates and native channels from zero. Assign each channel and muscle or back electrode site once. Only nonplate channels qualify.

Use `tak_viewer --activity-numbers FILE [--static STATIC] [--skeleton NAME_OR_UID] [--emg-map MAP] [--joint-bar-scale auto] --out OUT.jsonl` for all recorded frames. Without MAP get speeds and the device list. With MAP get each assigned channel's 0.1 s mean relative to its own clean file peak. The first row includes reference values and peak frames. See [outputs](../docs/cli-outputs.md).

Use `--joint-bar-scale auto` for one step per take or pass 100, 200, 400, 800 or 1600 degrees/s to compare takes. Default 800. With `--screenshot` or `--capture` this turns on Joint Bars. Read `jointBarScale` for the choice and `jointBarStep` for the actual full bar. Speed values stay the same.

`tak_viewer --watch-actions LOG_OR_TAKM [--recording N]` opens a recording in its own window. It works like the Premiere timeline: tools V, B, R and C, In and Out with I and O, Extract with ', Speed/Duration with Ctrl+R. All keys. Cuts, speeds and hidden shortcuts are kept in the TAKM. Markers never change. Pick a replacement take if the original moved.

- `--action-log-demo TAKE OUT_DIR` runs a headless recording through viewer controls. Moves one frame, picks a marker, assigns one label in memory, undoes/redoes, saves captures, orbits and stops. Saves the checked menu PNG in `OUT_DIR`. Use a take with editable marker data and two distinct labels. [Action log outputs](../docs/cli-outputs.md#action-log)

Run `tak_viewer.exe --help` (alias `-h`) for built-in help. `--version` (alias `-V`) prints the app version. With positional paths alone, open the GUI.

Use `--headless` for automated screenshots and captures. Same app, CPU renderer. [CLI outputs](../docs/cli-outputs.md)

Anatomy diagnostics use the shared render code with the bundled atlas and synthetic markers. Run `tak_viewer.exe --headless --anatomy-probe OUT [REFERENCE_DIR]` for CPU pictures (plus on macOS off-screen OpenGL readback and timings). Native window timing and picture: `tak_viewer.exe --anatomy-window OUT 1|4 off|solid|xray`. Use a separate new or empty output folder for each run.

On macOS, use `tak_viewer --headless --anatomy-probe OUT motion WALK.takm STATIC.takm FIRST:LAST [FIRST:LAST …]` to review the fitted anatomy in motion. Output is a 1920×640 image every two frames, with fixed back, side and front cameras for each interval, stretch colors, floor grid and marker sticks. `motion.json` gives the intervals and visible joint counts. The probe reads converted takes only.
At a single frame, add `--exchange=NAME:A=B,C=D` to make a separate picture and JSON row for an in-memory exchange. Repeat for other exchanges. An optional `--control=A=B,C=D` defines the starting labels at that frame. The receipt includes the observed points, the fit input after gap bridging and the fitted bone matrices.

Use `tak_viewer.exe --headless --screenshot OUT.png --frame N --anatomy --anatomy-static STATIC.takm WALK.takm` to capture the marker-driven anatomy overlay. The optional static path is used as given, also for another subject or day. Without it, search beside the walking file for the same subject and day. `--anatomy-skeleton NAME_OR_UID` resolves multiple eligible Skeletons. The picture waits for the completed pose or displays the short failure reason. Default off.

`--anatomy-hide external_oblique,erector_spinae_l` hides both external obliques and the left erector spinae for capture. Separate atlas IDs with commas. Omit `_l` or `_r` for both sides.

`--anatomy-panel` opens the Anatomy tab. `--anatomy-layers muscles,bones,connective,head` sets visible layers (use `none` for all off). `--anatomy-xray` makes the body transparent. `--anatomy-stretch` colors leg muscles longer than in the static blue. The window has no button for it. `--anatomy-pick IDS` chooses muscles, several with commas. Omit `_l` or `_r` for both sides. An unknown name here or in `--anatomy-hide IDS` ends the command before any file opens. `--anatomy-search TEXT` fills the search and `--anatomy-expand GROUP` opens a group. `--anatomy-joint REFERENCE,MOVING` tints bones by atlas joint name. `--anatomy-about` opens the credits and `--anatomy-view-menu` opens the View menu.

### Show named files in a window

```text
tak_viewer.exe --only --span A-B|all [--frame N] [--select A,B] [--comments | --no-comments] [--pick-comment K] <file> [<file2> …] [--overlay FILE …]
tak_viewer.exe --only [shared options] [files …] [--overlay FILE …] --tab [--name NAME] [tab options] <file> … [--overlay FILE …] [--tab …]
tak_viewer.exe --only --from tabs.json
tak_viewer.exe --list-windows [--envelope]
tak_viewer.exe --list-windows --wait PID [--timeout SECONDS]
```

Give every tab the frames to look at. `--span A-B` opens paused at the middle frame (or `--frame N`), at 0.5x, with yellow = A-B. Green and GRAPH time add 100 frames on each side, inside the take. The camera goes close to the selected markers and the markers joined to them. Names, trails, body and measurements off, sticks on, for the whole window. `--span all` shows the whole take with the saved view options. A tab without a span → exit 2 before a window opens. A span outside the take → that tab shows the whole take and `--list-windows --wait` exits 1 with the reason. Read [the guide](../docs/agent-windows.md) with `tak_viewer.exe --commands only`.

One to four primary TAK/TAKM files per tab. Max 30 distinct canonical files across primaries and overlays. Place shared options before the first `--tab` and overrides inside each tab. Shared options also apply to files before the first separator. Omit names for unused `tabN` names. Names must be unique. `--no-comments` cancels inherited foregrounding. An explicit frame or selection overrides the Comment jump's frame or selection.

Repeat `--overlay FILE` in view order within each tab. Second pass fills slot 3, same as `--screenshot`. Each view needs a primary, up to two overlays, and distinct sources. One-view comparison: `--only --span 590-610 raw.takm --overlay copy.takm --overlay agent.takm`.

For a WSL desktop example, set `VIEWER` to the exe, `RAW` and `EDITED` to two takes, and `TAK_VIEWER_DATA_DIR` to an existing empty absolute directory. Use the directory's Windows spelling, e.g. `$(wslpath -w "$TEMP_DIR")`. Both commands use the same exported value.

~~~bash
export TAK_VIEWER_DATA_DIR
export WSLENV="TAK_VIEWER_DATA_DIR${WSLENV:+:$WSLENV}"
coproc REVIEW_WINDOW {
  exec "$VIEWER" --only --span 590-610 --select LASI --tab --name Raw "$RAW" --tab --name Review "$EDITED"
}
if IFS= read -r VIEWER_PID <&"${REVIEW_WINDOW[0]}"; then
  "$VIEWER" --list-windows --wait "$VIEWER_PID"
fi
~~~

Use the PID printed by the window. Close only that window when done. First tab active. Agent windows leave saved settings untouched. Session 0 has no desktop.

Manifest example. Relative paths start at the JSON file's folder.

```json
[
  {"name":"비교","files":["raw.tak"],"overlays":["copy.takm","agent.takm"],"span":"590-610","select":"LASI,LKNE"},
  {"name":"편집","files":["edited.takm"],"span":"all","comments":true,"pick_comment":3}
]
```

Wait defaults to 120 s. Use `--envelope` with the list form. Result shapes and exit codes → [live windows](../docs/cli-outputs.md#live-windows).

### Control an open window

Use `--picture` for the whole --only window or `--picture-view` for its active 3D pane. Use `--screenshot` on a saved file for other panel crops. Keep the current frame, camera and unsaved edits. Give a new PNG name outside input/. Repeat lookup until pending clears. Check frame, view and unsaved_edits. Leave the window able to paint. No focus change. On Windows put TAK_VIEWER_DATA_DIR on a Windows drive.

Select one duplicate with `--send 1234 --select uid:HEX`. Replace HEX with a 32-digit marker UID from the ambiguity error or `selected_uids`. Use the same selector in `--set cell=1,uid:HEX` and edit rows such as `{"op":"delete","tracks":["uid:HEX"],"range":[2,2]}`. Bare numbers stay names. Use `name:uid:123` for the literal name `uid:123`.

Export an open document with unsaved marker edits. Put guards and request ID before the export flag. Use the same paths and options as headless export. Headless reads saved files only. Closed inputs use disk in both modes. Poll until `pending` clears and check each item's `unsaved_edits`. Use a fresh single output. Batch numbers collisions. Add `--dry-run` to encode without writing.

```text
tak_viewer.exe --send 1234 --id whole --picture window.png
tak_viewer.exe --send 1234 --lookup whole
tak_viewer.exe --send 1234 --id pane --picture-view scene.png
tak_viewer.exe --send 1234 --lookup pane
tak_viewer.exe --send 1234 --id one --export-c3d out.c3d --units mm walk.takm
tak_viewer.exe --send 1234 --lookup one
tak_viewer.exe --send 1234 --id many --export-c3d-batch out walk.takm run.takm
tak_viewer.exe --send 1234 --lookup many
```

If a local TAKM changed or vanished after editing, keep the window open and use `--send 1234 --save-as NEW.takm` while recovery records remain available.

```text
tak_viewer.exe --send 1234 --state
tak_viewer.exe --send 1234 --list-settings
tak_viewer.exe --send 1234 --set speed=2
tak_viewer.exe --send 1234 --set working-range=590,610
tak_viewer.exe --send 1234 --set preset=front
tak_viewer.exe --send 1234 --set panel=comments,on
tak_viewer.exe --send 1234 --set tab=close --discard TOKEN
tak_viewer.exe --send 1234 --frame 600 --select LASI,LKNE --range 590 610
tak_viewer.exe --send 1234 --if-window TOKEN --if-tab 7 --tab 2 --view 1 --clear-range
tak_viewer.exe --send 1234 --from actions.json
```

Replace 1234 with the PID from `--list-windows`. Omit options or use `--state` to read the window. Only windows opened with `--only` accept changes. Tab and view numbers start at 1. Pass the current tab ID with `--if-tab` to reject a request if the active tab changed. Use exact marker names, or `--select ""` to clear. Both ends of the yellow range count.

List names and accepted values with `--list-settings`. The sender lists its own controls locally. Send one setting per row on the active view. Example batch `[{"set":"names=on"},{"set":"orbit=30,-10"},{"set":"playing=on"}]`. Use pixel deltas for orbit and pan, scroll points for zoom. Read state again after redraw for fit and animation. Use `tab_discard_token` for a dirty tab and the matching `overlay_tokens` entry for overlay removal. Pass no token for clean targets. Reopen the last closed view or tab with `tab=reopen`. Use `view=new` before opening another file. Switches stay in the isolated window.

Use `--set close=others`, `close=all` or `close=saved` for Open Editors. Review unsaved work first. Pass the current `close_tokens` entry for others or all when dirty. Saved skips unsaved work. Set `history=on` or `history=off` for fixed-length trails. Use `--lookup ID` after `--set static=FILE.takm` and wait for model readiness. Send `--set static=auto` to forget the remembered pick in that window and search again; a real file named auto needs `./auto`. Show the graph before scaling a drawn lane. Pick a plate before choosing lines. Enlarge requires two populated cells.

Use the returned `state.window` as `--if-window TOKEN` to reject a reused PID. For several requests, give `--from` a UTF-8 JSON list. Send up to 128 requests within 1 MiB. Each object gets one result in order. An empty object reads state.

```json
[{}, {"tab":2,"view":1,"frame":600,"select":"LASI,LKNE","range":[590,610]}, {"clear_range":true}]
```

Use `--tab id:7` for a stable tab ID (`tab_id` in JSON), or guard the destination with `--if-target 7 --if-file 3` (`if_target`, `if_file`). Read `state.busy` for the reason changes are blocked. During playback, frame follows the timeline click and range rules.

After Save As, run `tak_viewer.exe --send 1234 --state` again. Every view sharing the new destination gets a fresh `file_id`. Check the file name before using that ID with `--if-file`. Before discarding, inspect each view's `unsaved` list. For each file, `held_elsewhere` tells whether another view keeps it if this view closes. Exit closes every view.

Sender allows four seconds from preparation. Each window keeps its latest 256 request IDs in memory. Older states may be omitted to stay within the 16 MiB state budget. A fresh window has no prior results. Pass `--if-window` on retries. Never rerun an expired or missing ID assuming it failed.

Give each operation a fresh `--id move-1` or use the generated ID. After a lost reply run `tak_viewer.exe --send 1234 --lookup move-1`. A recent ID returns the saved result without running again. Lookup never runs a missing request. JSON accepts `{"id":"move-1","kind":"view","frame":600}` and `{"id":"move-1","lookup":true}`. Kind follows payload. Duplicate keys fail. Oversized replies keep row outcomes and mark omitted state.

Use the active view in an `--only` window. Wait for `--state` to show the expected file ready and busy cleared. Use `--next` or `--previous` for adjacent takes in folder order. Replace, close view or exit only after checking `dirty` and `comments_unsaved`.

Read `discard_token` on the active view or in `tabs[].views[]`. Use it only after reviewing the unsaved work. Example with the file guard on the destructive row itself, `tak_viewer.exe --send 1234 --close --if-file 3 --discard TOKEN`. For `--exit` use the separate `exit_discard_token` covering every tab. Skip discard on clean views. A missing or stale token refuses the change. Check state again before deciding.

```text
tak_viewer.exe --send 1234 --open take.takm
tak_viewer.exe --send 1234 --id edit-1 --edit edits.json
tak_viewer.exe --send 1234 --lookup edit-1
tak_viewer.exe --send 1234 --undo
tak_viewer.exe --send 1234 --redo
tak_viewer.exe --send 1234 --id save-1 --save-as result.takm
tak_viewer.exe --send 1234 --lookup save-1
tak_viewer.exe --send 1234 --close
tak_viewer.exe --send 1234 --exit
```

For open, next, previous, edit and save, repeat lookup while `state.pending` is true. Check completion before the next change. One edit list uses the same rows as standalone `--edit` and makes one undo step shared with keys. Undo and redo require a command marker action on the current document. Use keys for manual edits. For an open Motive C3D, `--edit` changes the window document. `--save` follows Ctrl+S for C3D and TAKM. Give `--save-as` a fresh local path outside input without a final link (.c3d for C3D, .takm otherwise). Add `--dry-run` to preview edits or check a save path. JSON takes one action per object, e.g. `{"edit":[{"op":"delete","tracks":["A"],"range":[1,2]}]}`, `{"save_as":"result.takm"}` or `{"close":true,"if_file":3,"discard":"TOKEN"}`. Use underscores for multiword options. Exit goes last.

Retry a whole cached list or send fresh IDs. Mixing a cached selection with a fresh close, e.g. `[{"id":"pick","view":2},{"id":"new","close":true}]`, refuses both rows if only `pick` is cached. Each new ID must be unique. File and tab guards apply to state and lookup too. Resolve pending or failed Comments in the view that owns them before saving from another view.

After the first row error, each later row reports that it did not run. An accepted job may still fail later. Send dependent changes only after checking its result and waiting for the window to be ready. Save preview checks destination and conflicts without writing. Disk errors can still occur during a write.

### Force plates

Open `View → Settings… → Force plates`. `Show plates` also changes `View → 3D View → Force plate`. Arrows and numbers start on. Turn on `Plate light` for green contact shading. Each arrow starts at the center of pressure. Missing or unsupported data can leave a plate without an arrow.

Set `Arrow size` (0 to 1000) or `Minimum force` once for all plates and files. Clear a field to use each plate's value again. Display rules

For a running window, use `--send PID --list-settings` and `--send PID --set plate-light=on`. The other switches are `plates`, `force-arrow` and `plate-numbers`. Use `--set arrow-size=0.5` or `--set minimum-force=20` to override one value. Use `file` or an empty value after `=` to clear it.

### Screenshot options

```text
tak_viewer.exe --headless --screenshot out.png --frame 600 --select LASI,LKNE --plate 0 --range 300-900 file.takm
```

Default up to four positional files. Native or headless render. In Windows Session 0, screenshot and capture switch to headless automatically. `--frame`, `--select`, `--select-visible` and `--plate` apply to every shown view. Pass one positional folder alongside the files to expand it in WORKSPACE and wait for visible progress. Ordinary headless time limit 600 s. Same screenshot conditions → deterministic bytes; inspect PNG.

WSL and Windows output paths work. Create the parent folder first. For paths printed and files produced, see [screenshot outputs](../docs/cli-outputs.md#screenshots-and-png-comparison).

| Option | Meaning |
|---|---|
| --shot-tabs [N[:POINTS]] | Headless screenshot only. Open 1–30 local TAK/TAKM files in groups of four. Show the last populated tab after all markers load. Optional N pads to at least N tabs with empty tabs, 0–30. Optional signed POINTS moves the strip. Positive reveals later tabs. Pair with `--drop-preview` to show the cap |
| --frame N / --select A,B | Jump to viewer frame N, or select exact comma-separated marker names |
| --size WxH | Window size in points, default 1600x960. Width 400–8000, height 300–8000. Headless uses one pixel per point |
| --crop x,y,w,h | Crop in window points from upper left after layout. Clip to the image |
| --crop-panel NAME | Visible panel body. See names below. Quote names with spaces |
| --scale N | Enlarge crop by positive integer N, nearest neighbor. Limit 64 million output pixels |
| --crop-only | Save only the crop. Without it, also save the full-size screenshot |
| --regions | Save full-image pixel rectangles to `<stem>.regions.json` |
| `--progress-menu NAME` | Open the matching file row’s progress menu in a headless screenshot. Add `--ssh-demo progress` for fake SSH rows with the local views still visible. Read only |
| `--context-menu [workspace:|editors:|ssh:]ROW[,ROW…]` | Show the matching Explorer right-click menu in a headless screenshot. Use displayed names and list multiple file names for batch selection. Default section is WORKSPACE. Read only |
| --select-visible | Select current visible markers as 3D Ctrl+A does. Use `--select A,B` for distance or `--select A,B,C` for angle, with B as vertex. |
| --plate index/name | Zero-based plate, exact name preferred |
| --plates on\|off | Show plates, default on. Also applies to capture |
| --plate-light on\|off | Green shading, default off. Also applies to capture |
| --force-arrow on\|off, --plate-numbers on\|off | Both default on. Also apply to capture |
| --arrow-size N\|file, --minimum-force N\|file | Finite nonnegative values or file defaults (fallback 1 and 10). Size 0 hides arrows. Enter sizes up to 1000. Also apply to capture |
| --plate-settings | Open Settings for a headless screenshot |
| --scene-view perspective\|front\|back\|left\|right\|top\|bottom | Set direction in all screenshot views |
| --scene-follow | Enable Follow Selected in all screenshot views |
| --com | Show the Center of Mass ball and wait for the result or reason. Use with screenshot, capture or bench. Its graph: `--graph-cells 1x1:com` |
| --com-auto-dir | `auto dir` of the Center of Mass cell on. |
| --static FILE | Static for joint-angle cells of a screenshot or bench. Omit to search the folder of the take. Remembered picks do not apply. Cells: `--graph-cells 2x3:lhip,lknee,lankle,rhip,rknee,rankle` |
| --range a-b | Clamp/sort endpoints; malformed warns, never filename |
| --shot-label SOURCE=TARGET | Headless screenshot only. Repeat in order, one local file. Exact unique names. Turn QuickLabel on and apply it in memory at --frame. With --range A-B use only A-B. Otherwise All is off. Label the whole Unlabeled track. Named tracks stop above 45 mm/frame or over 10 missing frames. NAME=NAME confirms and advances. =TARGET arms the row for a before shot |
| --shot-marker-menu menu\|info\|label | Headless screenshot only. Use --select and --frame to pick visible points in the active view. Open the 3D marker menu alone or with Marker Info / Label Marker expanded. Label submenu needs one selected free point. Read/write no settings or take data |
| --shot-comment-types | With `--headless --screenshot out.png`, open Settings at Comment types. Crop with `--crop-panel Settings`. A take is optional |
| --shot-c3d-export | With `--headless --screenshot out.png` and a take, open `Export to C3D…` |
| --shot-c3d-sample STATE | The same window with made-up folders and the workers that read them. A take is needed and not shown in it. States: `one`, `several`, `more`, `not-writable`, `not-readable`, `empty`, `hard`, `search`, `new-folder`, `start-list` |
| --shot-marker-order [PREFIX:]NAME[,NAME…] | Headless screenshot with a temporary name order. Default opens Reorder on. Prefix names with menu: for its open menu, off: for Reorder off, or settings: for Settings. Supply a take. |
| --settings-file COPY.ron | Headless screenshot only. Read preferences from an eframe app.ron copy. Use the start panels and divider. Leave the copy unchanged. Omit for fresh settings |
| --shot-update STATE | Headless screenshot only. Use menu, ready, progress, restart, download, offline, missing, damaged, swap, readonly, renamed, recovery, busy, log or current. Preview never checks for updates or starts a build. A take is optional |
| --shot-help | Use with `--headless --screenshot out.png`, without a take. Open `Controls`. Default 1600×960 px at 100%. Optional `--shot-help-size 1920x1080@1.5` sets pixel size and scale. Add `--shot-help-bottom` to capture the last rows |
| --comments | Bring COMMENTS forward |
| --pick-comment ID | Jump/select; explicit --frame wins. ID from `--list-comments`, not the number on screen. Same for the next two rows |
| --edit-comment ID[:markers\|frames\|comment\|type] | Show draft only; also jumps unlike actual field double-click |
| --type-strip ID | Show post-create strip only |
| --edit-tools / --edit-pattern | Foreground tools / Pattern selection |
| --edit-split / --edit-bottom | Tools below Labeling / above GRAPH |
| --labeling-link | Show Labeling with 3D link on. `--select` drives the linked group. Settings untouched |
| --overlay file | Repeat in view order. The second pass fills slot 3 |
| --hide 1\|2\|3 | Hide the corresponding file in overlaid views |
| --shot-overlay-picks | With `--headless --screenshot` and 2–4 local files, show ordered view picks and their right-click menu |
| --hover NAME | Force marker hover, Y lane at cursor+12 pt; absent marker warns; screenshot only, not capture |
| --graph-zoom A-B | Set graph time bounds with a graph layout |
| --graph-layout channels\|tracks\|combined | Dock GRAPH with that one cell. Also works with `--bench` |
| --graph-cells ROWSxCOLS:CELL,… | Dock GRAPH with these cells: `sel[:xyz]`, `marker:NAME[:xyz]`, `com[:xyz]` (file axes), `lhip` … `rankle` (joint angles), `combined`, `tracks`, `plate:0`, `plate:0:2` (Fz), `plates`, `plates:2` (ticked plates added up), `cop[:time\|floor]`, `cop:0[:time\|floor]` (one plate), `ch:3:0`, `empty`, `missing`. Also works with `--bench` |
| --combine N[,N] | Tick these force plates, by their number on the floor, for `plates` and `cop` cells: `--combine 1,2 --graph-cells 2x1:plates,cop:floor`. Also works with `--bench` |
| --graph-list open / --graph-enlarge N | Open the GRAPH list / enlarge cell N (from 0) of `--graph-cells` |
| --graph-open shape\|save\|filter | Screenshot with the shape menu, its name field or the filter box open |
| --graph-fit-range / --graph-y-zoom N / --graph-lock NAME[,NAME…] | With `--graph-layout`, fit the yellow range, set value magnification for all plotted lanes, or pin named markers while `--select` sets scene selection. Lock and value zoom need Channels or Combined |
| --working-range A-B | Set green playback bounds in every view. Combine with --range for yellow edit selection |
| --reverse-playing | Set reverse and show playback active at its start position from --frame; pin clock for screenshot |
| --menu-capture | Exercise menu capture and screenshot completion dialog |
| --drop-preview x,y incoming… | Headless screenshot only. Put last. Preview a drop at egui window points without opening incoming files |

Use one crop selector. Native window pixels follow display scale. Crop points map to full-image pixels. Clip to the image and round minimum edges down and maximum edges up. Names ignore case: EXPLORER, Labeling, Edit Tools, Selected Marker (`선택 마커` is also accepted, window tab `Marker Info`), COMMENTS, GRAPH (`Devices` means GRAPH), Layout Tabs, Settings, Export to C3D (with `--shot-c3d-export` or `--shot-c3d-sample`), footer, timeline, timeline N, 3D view N. N is view slot 1–4. Plain timeline uses the active view. `--comments`, `--edit-tools`, `--labeling-link` and `--graph-layout channels` can bring panels forward.

If text clips in the panel, increase `--size` to give it more room before scaling.

Set `VIEWER` to the exe, `SHOT` to a PNG path in an existing temp folder, and `TAKE` to a TAK/TAKM file.

~~~bash
"$VIEWER" --headless --screenshot "$SHOT" --size 1400x860 --comments --crop-panel COMMENTS --scale 3 --regions "$TAKE"
~~~

### Capture several frames and views

~~~text
tak_viewer.exe --capture <file.tak|file.takm|file.c3d> --headless [options]
tak_viewer.exe --capture file.takm --headless --frames 600,900 --views persp,top,side,front --select LKNE
~~~

| Option | Meaning |
|---|---|
| `--frames` | Viewer frames. Single `600`, list `100,200`, range `100:200`, stepped range `100:1000:100`, or `even:5` (default). Ranges intersect the take. Single or listed frames clamp to the take. Up to 60 frames and 120 shots per run |
| `--views` or `--view` | Comma-separated angles. Default `persp,top,side,front`. Also `bottom` (alias `down`), `+x`, `-x`, `+z`, `-z`, `all`. Side looks across the walking direction. Front looks along it. Fixed views use a narrow 12° lens |
| `--fit frame\|take\|selected` | Frame the current frame (default), the whole take, or selected markers |
| `--select A,B` | Highlight exact names. Last selected is cyan and others yellow |
| `--trail N` | Set the trail length in frames. Integer clamped to 1–100,000. Default 250 frames for the last selected marker |
| `--size WxH` | Window points, default 1600×1000. Same bounds as screenshot. PNG size follows the cropped view |
| `--ui`, `--no-names`, `--no-sheet` | Keep side panels, hide marker names, or omit the sheet |
| `--com` | Show Center of Mass from the open take |
| `--out DIR` | Explicit capture folder. Default = new folder under `experiments/tak_captures/` when a repo is found above the take or the current folder. Outside a repo = new folder under `tak_viewer/captures/` in the system temp folder. Never beside the recording |

Reports the output folder, shots, optional sheet and capture manifest. Paths and fields → [capture outputs](../docs/cli-outputs.md#capture).

### Compare PNGs

~~~bash
python3 -B checks/compare_png.py before.png after.png --ignore footer --out diff.png --json
~~~

Pillow from WSL Python user site. Python adds `--ignore` (repeatable). Use `footer` for the union of matching full-image footer regions or `x,y,w,h` for known pixel rectangles. Use `--ignore=x,y,w,h` for a negative start. Use `--out` for a diff PNG. Comparison works on decoded RGBA. Receipt and exit codes → [screenshots and PNG comparison](../docs/cli-outputs.md#screenshots-and-png-comparison).

### Conversion and dumps

```text
tak_viewer.exe --to-takm a.tak b.tak --out-dir destination --verify
tak_viewer.exe --verify-takm destination/a.takm --source a.tak out.json
tak_viewer.exe --verify-takm destination/a.takm destination/b.takm --source-dir originals --json batch.json
tak_viewer.exe --dump file.takm out.json
tak_viewer.exe --dump-fast file.takm out.json
```

`--to-takm` accepts multiple TAK or Motive C3D inputs. Omit `--out-dir` for sibling output. Both dump modes accept one input and one output. `tak_dump` also exports reader JSON. Fast/full parity required. [TAKM storage](../docs/takm.md) · [CLI outputs](../docs/cli-outputs.md)

- `--verify-takm` defaults to a same-stem sibling `.tak` (or `.c3d` for embedded C3D) if present. With one input, `--source FILE` selects an explicit source and a bare final path selects the JSON output. With one or more inputs, use `--source-dir DIR` to resolve each recorded source basename and `--json FILE` for a named output. Choose one source override. Use `--envelope` for a versioned array wrapper.
- `--to-takm --verify` checks each conversion against its actual source. Result fields and verdicts → [CLI outputs](../docs/cli-outputs.md#takm-verification).

### Settings, updates and frame files

Both C3D exports accept `--names unique`, `asset:marker`, `asset_marker`, `marker` and the three quoted window labels. For example, `--names "<Asset Name>:<Marker Name>" --frames working:take --working-range 10-90` exports frame 10 through the last frame. Each endpoint accepts a number, `take` or `working`. Supply the working range explicitly.

```text
tak_viewer --settings list|get|set|remove GROUP [--from REQUEST.json] [--dry-run]
tak_viewer --comment-types --from types.json [--dry-run | --save]
tak_viewer --check-update [--json]
tak_viewer --install-update --dry-run [--json]
tak_viewer --body-numbers FILE [--static STATIC] [--skeleton NAME] --out body.jsonl [--dry-run]
tak_viewer --overlay-numbers FILE --overlay OTHER --out distances.jsonl [--dry-run]
```

Edit a JSON array like `[{"name":"Review","meaning":"Check this range"}]`. Add, rename, reorder or omit rows. Preview prints the destination. Only `--save` replaces comment_types.json. Close windows sharing those settings before saving.

Both commands check for updates without installing. Windows checks the latest published release. Mac checks the build checkout. Use Help in the window to install. The command cannot rule out a running copy during replacement.

Use a fresh output file. For body numbers without `--static`, both filenames must start with the same `date_person_` prefix, for example `261231_abc_walk.takm` and `261231_abc_static.takm`. A typed `--static` is used as given. Use 6 or 8 date digits and 2 to 4 letters for the person. Stretch groups and muscles may share a name. Match by id. Overlay numbers require distinct files and follow dashed graph markers, pairing first frames and skipping unlabeled tracks. See [output fields](../docs/cli-outputs.md).

### Read frame numbers and find takes

```text
tak_viewer --numbers FILE [--markers A,B] [--frames a:b] [--distance A,B] [--angle A,B,C] [--gap-from N] [--display-com [--skeleton NAME|UID]] [--combine N[,N] [--minimum-force N]]
tak_viewer --list-takes DIR [--find TEXT]
```

Optional `--headless` before either command. Stdout only. Coordinates for every track and frame by default, no summary caps. Inclusive range. Exact names, all matching tracks. Measurements need unique names. Angle at B in degrees. Missing counts cover all template markers, falling back to other labeled markers when no template exists. Gap search uses selected tracks, all by default. With a cursor and no range, print the cursor frame. Display COM uses eight markers and pelvis facing. Biomechanics COM uses nine segments. Missing values print as null.

For `--markers`, a whole track name takes precedence over splitting at commas. Use `uid:HEX` from uid_hex to select individual tracks, including in measurements.
Use `--skeleton` with display COM to choose one person. Check graph_facing for the graph category even when facing lacks pelvis data.

Use `--combine 1,2` for the added force and center of pressure of force plates, by their number on the floor. One number gives one plate. These are the values of the GRAPH cells without a filter.

List one folder. Add `--find` for recursive filename substring search ignoring case. Skip unreadable subfolders like Explorer. Pass paths literally, without extra quotes inside the argument.

### Edit markers

```text
tak_viewer.exe --edit FILE --from EDITS.json --out NEW.takm [--dry-run]
tak_viewer.exe --edit walk.takm --from edits.json --out reviewed.takm --dry-run
```

Read one TAK or TAKM, or use `--edit FILE.c3d --from EDITS.json --out NEW.c3d` for Motive C3D. Put edits in a JSON array in execution order. Example for deleting two samples of A:

```json
[{"op":"delete","tracks":["A"],"range":[1,2]}]
```

To create an Additional marker from an Unlabeled track, use the same command with this array.
Count entries in [`--dump` output](../docs/cli-outputs.md#reader-dump) under `label_groups` from 1.
Replace `"group":2` with `"new_group":"Review"` to create a new set even beside existing sets.
Omit both to use the only set or create `Additional` when none exists. Several sets require a choice.
Without `range`, move the whole track. Within `range`, use `frame`, `backward` and `forward` to limit the move. The reference frame may be empty.

```json
[{"op":"add_additional","source":"Unlabeled 5009","name":"LMEL","group":2}]
```

Check the JSON receipt on stdout. Omit `--dry-run` to save once. Use a new name outside repo input. A bad row stops the whole list before save. [Operations, track names and IDs, receipt and exits](../docs/cli-outputs.md#marker-edits)

### Update TAKM form and reconstruct markers

```text
tak_viewer.exe --update-takm FILE... [--dry-run]
tak_viewer.exe --reconstruct FILE.takm --out NEW.takm [--dry-run]
```

`--update-takm` rewrites ordinary layout 1 or layout 2 TAKM files to the compact form in place. It prints one result line per file: `updated`, `would-update`, `already-current`, `would-grow` or `refused`. Exit 0 when every file is processed, 1 if any file is refused, 2 for bad arguments. `--dry-run` checks sizes without writing. [Lines and exits](../docs/cli-outputs.md#takm-form-update)

`--reconstruct` writes a new compact TAKM where every marker is replaced by the compact first points of FILE.takm. All names are removed. Comments and Progress stay unchanged and the first points are kept. It refuses a file without first points, an existing `--out` path, server paths, `input/` and non-TAKM output. Exit 0 saved or previewed, 1 failure or refusal, 2 arguments. `--dry-run` writes nothing. [Receipt and checks](../docs/cli-outputs.md#reconstruct-markers)

### Save Motive C3D

Use the viewer window to edit C3D markers. `--edit` with C3D input writes a new C3D. `--numbers` and both C3D export commands accept Motive C3D. Comment commands require TAKM.

In Explorer, copy, cut, paste, rename, delete and undo work as for TAKM. Close the file before moving it or sending it to the trash. Export to C3D… uses the current marker edits, even before saving.

In the window, Ctrl+S updates the open C3D. Save As switches to the chosen file. The command keeps the original settings and requires a fresh output. Dry run checks the paths without writing. Guards

```text
tak_viewer.exe --headless --save-c3d OUT.c3d FILE.c3d [--dry-run]
```

### Read an action log

Wait for recording to end before saving. You can preview while recording. After stop, read again and repeat preview. After a crash, wait 30 seconds from the last event. Saving requires readable recorder status.

Read the newest edit state with `tak_viewer --edit-recording FILE.takm`. Select `--recording N` for both preview and save. Preview `--from EDITS.json --dry-run`, then replace `--dry-run` with `--if-edit TOKEN` to save once. Copy `token` from the preview. It checks the recording and saved edits before the change. It does not check the requested rows. Check `output_ms` and `state.clips` in the save reply. After refusal, read again, preview again and check the new clips before saving. Logs support read and preview only. For moved sources add `--relink OLD NEW` per exact logged path to either this command or `--watch-actions`. Links last one run.

Use a JSON array such as `[{"cut":1000},{"speed":[1,2]},"undo","redo"]`. Recorded milliseconds, zero-based indices after each row. Invalid or unchanged row cancels all. Undo covers clips and hidden shortcuts, as in the player. Use these row forms.

- `{"cut":1000}` needs 60 ms on both sides. Shorter pieces that a file already holds still play.
- `{"extract":[8000,11000]}` takes out recorded time and closes up, over any number of pieces. A rest under 60 ms beside it goes too. One piece always stays.
- `{"remove":1}`, `{"trim":[0,0,900]}`, `"clean"`. Speed 0.5 to 16. Trim leaves at least 300 ms, or the length of a piece that is shorter already.
- `{"restore":1}` brings back the time removed before piece 1, `{"join":1}` drops a cut there with nothing missing and one speed. The number of pieces = the end of the recording. `{"pin":1}` does whichever applies, also between two speeds.
- Zoom rows (`add`, `resize`, `aim`, `level`, `disable`, `drop_zoom`, `zoom`) are gone. Zooms saved earlier stay in the file and are not shown.
- `{"hide":[0,false,true]}` takes action index, all matching shortcuts, hidden. `{"visibility":[true,false,true]}` sets shortcuts, single keys, mouse. State reports shortcuts, mouse, single keys. `{"label":20}` sets size. `{"cursor":{"show":true,"size":32,"idle":false,"effect":"Ring"}}` takes None, Ring or Filled.

Send `--start-recording`, `--stop-recording` or `--restore-recording N` with `tak_viewer --send PID` to an `--only` window. Stop only a recording started by command. Check `--state` for recording.on, converting, closing, restoring, deleted and the refreshed recordings list. Acceptance precedes disk completion. Restore only while this window holds the deleted row for the active file. Permanent command removal cannot be undone.

Turn on View → Record my actions in the window. Turn it off, then click `Watch` in the status bar to play the newest recording. `Recordings N` beside it lists all recordings of this file and old Downloads logs. × at the end of a row deletes it, `Undo` or Ctrl+Z brings it back. The recording is in the open TAKM. The log marks live commands separately from shortcuts and clicks. Reading the window state or repeating a request ID adds no action.

```text
tak_viewer.exe --read-actions FILE.takm [--recording N] [--all] [--json]
tak_viewer.exe --read-actions actions.jsonl [--all] [--json]
tak_viewer.exe --read-actions actions.jsonl --counts [--json]
tak_viewer.exe --read-actions actions.jsonl --at 1250 [--json]
tak_viewer.exe --remove-recording FILE.takm N[,N…] [--dry-run] [--json]
```

The oldest recording is 1 and every recording keeps its number. Omit `--recording` for the newest. Before the numbers were fixed, 1 meant the newest.

Remove recordings for good with `--remove-recording`. Their cuts and hidden shortcuts go too. Markers, Comments, Progress, other recordings and all numbers stay. Try `--dry-run` first, nothing brings a recording back. In the window use × in the `Recordings N` list, which has Undo. Close its replay window before. Copies of the file keep the recording.

 Read one [action log](../docs/cli-outputs.md#action-log) without opening a window or writing files. Rows show elapsed minutes, seconds and tenths, who ran the action, how and what happened. JSON keeps the original fields. Format 1 gives unknown sources even when keys were down. A cut last line gives a warning.

Read playback start and stop separately. The first row shows who started playback. The last shows what stopped it when known. Use `--all --json` to see the original events, including recording boundaries, gesture starts, paths, state and notices.

Use `--counts` to count requests by shortcut, mouse, other keyboard input, agent or unknown source. Changed shows how many marker edits changed data. Read automatic actions below the table. In JSON, see `changed` and `program` for each action.

Use `--at MS` for the screen at an elapsed millisecond in format 2. Include all changes through that time, in file order. A missing sequence number leaves the state unknown between the last intact time and the next full snapshot. Without a stop line, the reader warns and shows unknown after the last recorded time. Format 1 lacks the screen history.

### Summarize takes

```text
tak_viewer.exe --summary <file.tak|file.takm|file.c3d> [<file2> …] [--markers A,B,…] [--frames a:b] [--top N] [--json [out.json] [--envelope]]
tak_viewer.exe --summary file.tak --markers LKNE,LTHI --frames 100:300 --json
tak_viewer.exe --summary file.takm --xyz LFHD,C7 --frames 205:215 --json
```

List files first. WSL and Windows paths work. Default output and `--summary --help` use simple English. With `--json`, omit the path for stdout. `--envelope` requires JSON.

- `--frames a:b` adds window coverage and limits the gap search. Reject reversed or out-of-file ranges.
- `--markers A,B` lists all gap ranges for exact names in each take, including every duplicate name and gapless matches. Unknown names fail. Whole-file counts and coverage stay in the result.
- `--top N` caps the default template and extra gap lists separately. Default 10. Use 0 to suppress rows. Gap order = missing frames descending, name then UID ascending.
- `--xyz` queries one take and up to 8 exact names. Includes every same-name trajectory. Supply an inclusive range or frame list of up to 500 frames. A single frame number works too. Omit frames for a take of at most 500 frames.

Set `TAKE` to a take with exact marker name C7, `FRAME` to a frame in that take, and `VIEWER` to the exe.

~~~bash
"$VIEWER" --summary "$TAKE" --xyz C7 --frames "$FRAME" --json
~~~

[Take summary fields](../docs/cli-outputs.md#take-summary)

### Export to C3D

```text
tak_viewer.exe --headless --export-c3d OUT.c3d [--dry-run] [--frames START:END] [--unlabeled|--no-unlabeled] [--rename-unlabeled] [--names unique|marker|asset:marker|asset_marker] [--units m|cm|mm] [--axis visual3d|motionbuilder|AXES] [--scale N] [--zero-based|--one-based] FILE
tak_viewer.exe --headless --export-c3d gait.c3d file.takm
```

Use `--dry-run` to preview without writing. Both modes check the resolved folder. Live `--lookup` items identify `open_document` or `disk` in `origin`. Reopen changed files before exporting edits.

Follows the layout of Motive 2.2.0. No option = our standard: every marker, Visual3D axes, meters. Options, examples, format and what was compared

### Calculate biomechanics

```text
tak_viewer.exe --biomech FILE [--skeleton NAME|UID] [--static STATIC] [--knee-width-l MM] [--knee-width-r MM] [--ankle-width-l MM] [--ankle-width-r MM] [--mass KG] [--height M] [--marker ROLE=NAME[,ROLE=NAME...]] [--extra-segment NAME=SEGMENT] [--frames START:END] [--vars ID,ID|GROUP] [--rate point|analog] [--combine N,N] [--internal] [--json [OUT.json]]
tak_viewer.exe --biomech file.takm --vars cop --frames 100:300 --rate analog
tak_viewer.exe --biomech file.takm --vars combined.cop.lab,combined.grf --combine 1,3
tak_viewer.exe --biomech file.takm --skeleton "Walking Skeleton"
tak_biomech file.takm --vars combined.cop.lab --json result.json
```

Use `tak_viewer.exe --biomech --help` or `tak_biomech --help` for syntax. The standalone command uses native paths. Viewer paths also accept WSL spelling.

- Default = all visible variables except segment centroids, all recorded frames, point rate, JSON to stdout. `--frames` uses inclusive point-frame bounds, including at analog rate.
- `--vars` takes exact IDs or one group. Groups include `center_of_mass` (`com`), `center_of_pressure` (`cop`), `joint_angle` (`angles`), `ground_reaction_force` (`grf`), `free_moment` and optional `segment_centroid`. Request `joint_center` or `segment_pose` for public point-rate angle geometry. Add `--internal` for virtual medial point paths.
- Typed widths, mass and height must be positive finite numbers. A typed static takes priority over same-day, same-subject discovery in the walking file's own folder.
- Repeat `--marker` to assign roles by exact display name, for example `--marker "LKNE=Custom knee,LANK=Custom ankle"`. See `markers.role_table` in the report for valid roles.
- `--skeleton` picks one supported asset by exact name or hex UID. Omit it when only one asset matches. With several matches, the report lists `skeleton_candidates` and keeps the available plate output. Check `inputs.static_skeleton` for the static pairing rule.
- Check `markers.extras` for suggestions. Repeat `--extra-segment "Custom thigh=left_thigh"` to include additional points in the center-of-mass tracking when the static gives a usable offset. Joint angles do not use them.
- Joint angles need a static of the same person and day, and only the official markers in it: pelvis, KNE, ANK, HEE and TOE. Inner knee and ankle markers do not count. Read X (bend). Y and Z rest on an assumption about how the leg is turned.
- A frame without a joint angle has `values: null` and names the markers it lacks in `missing_markers`, for example `["LHEE","LTOE"]`. The GRAPH list shows the same names on its amber joint buttons.
- Stand with pelvis, knees and feet to the front in the static. A turned pelvis shifts hip and knee X of the whole day by some degrees.
- `--biomech` center of mass uses all segments and takes knee and ankle widths from inner markers in the static, or typed.
- `--combine 1,3` makes the `combined` variables of these plates. Without it they need a take with exactly two plates.
- A path after `--json` saves outside repo input/. Take paths are refused. The command opens no window and reads takes without changing them.

[Biomechanics fields](../docs/cli-outputs.md#biomechanics)

### Check takes with numbers and pictures

```text
tak_viewer.exe --check copy.tak agent.takm raw.tak --out review --roles copy,agent,raw --views persp,top --select LKNE,RKNE --size 1200x800 --no-names --trail 100
tak_viewer.exe --check copy.tak agent.takm --out numbers --no-pictures
```

Put the trusted take first, usually the labeled copy. Use raw when copy is unavailable. Slot comparison follows each marker-set role in a shared template. UID comparison follows the recorded trajectory and shows relabeling.

One to four files. Roles default to `file1`…`file4`. Give one role per file when using `--roles`. Use `--frames auto[:N]` (default 12) or capture syntax, e.g. `600,900`, `100:1000:100`, `even:5`. Capture limits apply per file. Use `--top N` for distance rankings and UID observations (default 10). Views default to `persp,top,side,front`. Picture options match capture: `--size WxH`, `--fit frame|take|selected`, `--trail N`, `--no-names`, `--no-sheet`, `--ui`.

Stdout and `--check --help` use simple English. Use `--select` to highlight names in every picture. `--no-pictures` runs the same numeric comparison and source check without rendering. Use a new or empty output folder for `--out`. [Check outputs](../docs/cli-outputs.md#take-check)

### Add and list Comments

```text
tak_viewer.exe --add-comments file.takm --from rows.json [--dry-run] [--allow-unknown-markers] [--allow-duplicates]
tak_viewer.exe --add-comments --from batch.json [--dry-run] [--allow-unknown-markers] [--allow-duplicates] [--envelope]
tak_viewer.exe --list-comment-types [--json [out.json]]
tak_viewer.exe --list-comments file.takm [out.json]
tak_viewer.exe --list-comments a.takm b.takm [--json out.json] [--by agent|viewer|legacy] [--envelope]
tak_viewer.exe --list-comments --dir folder [--recursive] [--json out.json] [--by agent|viewer|legacy] [--envelope]
```

Existing TAKM outside repo input for adds. WSL and Windows paths work. Runs without a window. Adds read the current type list. Refused rows reported to stderr with 1-based row numbers. JSON input UTF-8, optional BOM.

```json
[
  {"markers": ["LTHI", "LKNE"], "start": 1073, "end": 1073, "type": "Range bad", "text": "한 줄 설명"},
  {"markers": [], "start": 1080, "end": 1090, "text": ""}
]
```

Frames inclusive, in the viewer's numbering. Omit `type` for None on add. Text may be empty. Adds always make new Comments. Without a positional file, supply a JSON object mapping each TAKM path to its row array. Relative paths start at the working directory. Validate every file and row before appending to any file.

#### Change saved Comments and process several takes

```text
tak_viewer.exe --edit-comments walk.takm --from edits.json [--dry-run]
tak_viewer.exe --delete-comments walk.takm --from deletes.json [--dry-run]
tak_viewer.exe --edit-comments --from batch.json [--dry-run] [--envelope]
tak_viewer.exe --delete-comments --from batch.json [--dry-run] [--envelope]
tak_viewer.exe --convert-folder DIR|FILE.c3d [--dry-run]
tak_viewer.exe --headless --export-c3d-batch DIR [OPTIONS] [--dry-run] a.tak b.takm
```

Get `id` and all five editable fields from `--list-comments`. Copy those fields exactly into `expected`. Use `""` for no type. For edits give all five new values. For deletes omit `replacement`. Example edit array

```json
[{"id":1025,
  "expected":{"markers":[],"start":30,"end":30,"type":"","text":"check"},
  "replacement":{"markers":["LKNE"],"start":30,"end":35,"type":"Jump","text":"check knee"}}]
```

Use the same batch map as adds. A stale row, damaged journal or shortage of journal space for change plus recovery blocks every edit or delete. CLI Comment writes refuse hard links. Reopen an already loaded take to see changes. Folder conversion checks direct TAK children only and lists existing siblings as skipped. Check `imported` and `dropped` in preview and output. Dropped rows give exit 1 even on successful conversion. C3D batch uses single-export options and the initially resolved destination folder. Taken names get numbers. Both continue after a file fails. Rules

#### Comment types and listing

Read the ordered choices and meanings with `--list-comment-types --json`. The list lives in `%APPDATA%\tak_viewer\data\comment_types.json` on Windows, or beside `app.ron` in `TAK_VIEWER_DATA_DIR`. For an existing Comment use its saved `type_meaning` from `--list-comments`. Null means no saved meaning. A blank string means a saved empty meaning.

Adds accept current choices, all four first-run names and eight retired names: `Jitter`, `Jump`, `Visual check`, `Agree`, `No problem`, `Keep this only`, `Needs visual check`, `Marker swap`. Add stores the matching name. List returns the stored type, including retired and unknown values. `--by` filters by writer.

`--dry-run` validates and plans without reserving IDs or writing. `--allow-unknown-markers` skips exact labeled-name validation. `--allow-duplicates` appends matching rows again. Without it, live matches and in-batch repeats are skipped after comparing marker lists without regard to order. Type names match without regard to case. Text stays one line, with tabs replaced by spaces.

Each listed row has `number` (what windows show: "Comment 3") and `id` (stored). Find the row by `number`, then pass its `id` to `--pick-comment` or `--edit-comment`. List again after a deletion: later numbers move up, IDs stay.

Directory lists sort by path. `--recursive` descends without following directory links. `--by` filters by last writer, including in single-file lists. `--json FILE` writes the receipt to a file. `--envelope` gives versioned batch output and selects the batch shape for a single listed file. [Comment receipts](../docs/cli-outputs.md#comments)

### Benchmarks

- Add `--bench-record-actions` to the ordinary `--bench` command to measure with recording on. Appends to the open TAKM during playback. Use a writable copy. [Outputs](../docs/cli-outputs.md#action-log)

~~~text
tak_viewer.exe --bench [frames] file.takm [more files …] [--overlay file …] [--bench-select N] [--bench-hover] [--bench-emg] [--bench-trace] [--bench-workspace DIR] [--bench-c3d-export]
tak_viewer.exe --bench-load file1.tak file2.takm …
tak_viewer.exe --bench-progress file.tak file.takm …
tak_viewer.exe --bench-edit pattern|cubic FILE (--most-gaps N | --markers NAME,uid:HEX,… | --set-markers N|all) [--range A-B] [--max-gap FRAMES] [--repeat N] [--inject FRAMES] [--inject-at FRAME] [--successive] [--support-reference] [--prepared]
tak_viewer.exe --bench-value-zoom FRAMES file.tak [--graph-layout channels|combined] [--bench-select N] [--bench-detached] [--bench-trace] [--bench-screenshot out.png]
~~~

- `--bench` runs up to four views without a window. Default 300 playing frames. Repeat `--overlay` in view order, with a second pass for slot 3. `--bench-select N` selects the first N markers. `--bench-hover` alternates curves and outside every two frames. `--bench-emg` includes demand loading and device graphs. `--bench-trace` records per-frame wall and main-thread CPU time. `--bench-workspace DIR` lists one local folder before timing normal file open. `--bench-c3d-export` keeps the export window with its `hard` sample open while the files play. Combine graph layout and device hooks when measuring those panels.
- `--bench-load` retains 1–30 file models concurrently without views. Memory samples overlap across the whole process.
- `--bench-progress` reads only saved Progress. All benchmark commands leave settings untouched. [Output fields](../docs/cli-outputs.md#diagnostic-outputs)
- `--bench-edit` runs Fill All, or Fill Selected with an inclusive `--range`, on a private local document. For Pattern Based, `--set-markers N|all` selects structural set tracks. `--inject FRAMES` hides recorded interior runs in memory. With `--markers`, `--inject-at FRAME` starts every injected gap at the same frame and requires both recorded anchors on each track. Set `--max-gap FRAMES` explicitly for timing comparisons with longer gaps. `--prepared` waits for preparation before timing the first press. `--repeat N` counts the first run and defaults to 6. The viewer undoes each round. Pattern Based fills the selected tracks in one action. `--successive` dispatches one target per action. `--support-reference` records a suitable reference for a legacy one-target probe. The receipt reports publication and first CPU paint separately. [Output fields](../docs/cli-outputs.md#diagnostic-outputs)
- `--bench-value-zoom`, `--bench-time-zoom` and `--bench-pan` send right-drag, wheel or middle-drag at 60 Hz to a paused GRAPH. `--bench-paging` presses the right arrow over a ten-frame extent, so the graph turns a page about every ninth frame. `--bench-window FRAMES` sets another extent (2–100,000) and `--bench-play SPEED` plays at 0.1–8 times instead. `--bench-overlay FILE` lays a second or third file over it, `--bench-size WxH` sets the window (a detached graph grows with it). `MEMORY` = most memory of the prepared curve pictures and of the process. `PRESENT` lines say how much of the time each lane showed its curve. Use 4–10,000 frames and a local TAK or TAKM. Choose Channels (default) or Combined, and 1–8 markers. Use `--bench-detached` for the detached graph. `--bench-screenshot` saves the settled graph after release. Compare UI and tessellation time and check the trace for curve builds and stale extents. [Output fields](../docs/cli-outputs.md#diagnostic-outputs)

### Device filter and grid hooks

| Option | Check |
|---|---|
| `--device-chain "1=bp:20:450:4,rect,lp:6:4"` | Zero-based device index or title. Repeat for multiple devices |
| `--device-open 1` | Open the GRAPH list and the filter box of this device. Screenshot hook places GRAPH right, full-height, 36% width |
| `--device-bypass` | Keep configured chain and show raw |
| `--dump-device-signal FILE DEVICE CHANNEL CHAIN OUT.json` | Export a channel. Device = zero-based index or title. Channel = zero-based index |
| `--device-grid 3x3` | Widen GRAPH and fold other helper panels. Force plates, then other channels. Grid sizes 1×1–4×4. For a chosen arrangement in the real place use `--graph-cells` |
| `--device-cells "plate:0,plate:1,ch:3:0,empty,missing"` | Explicit cells. `plate:0:2` means plate 0 Fz only |
| `--device-list folded` | Fold list |
| `--device-fill 3` | Fill up to the first 16 channels of device 3 in the smallest square |
| `--channel-names "3:0=L TA,3:1=R TA"` | In-memory names |
| `--device-drag 3:2` | Simulate whole-device drag preview at cell 2 without release |
| `--device-pane-size 389x302` | Set small test pane size |

Stages = `demean`, `rect`, `rms:50`, `lp:6:4`, `hp:20:4`, `bp:20:450:4`, `bs:59:61:4`. Comma sequence, suffix `:c` for causal. Use device hooks with screenshot or bench. For demand loading in a benchmark, use `--bench-emg`.

### Edit one server file

```text
tak_viewer --edit --ssh-open lab --ssh-path /work/walk.takm --from edits.json
tak_viewer --add-comments --ssh-open lab --ssh-path /work/walk.tak --from rows.json --ssh-save
tak_viewer --list-comments --ssh-open lab --ssh-path /work/walk.takm
tak_viewer --to-takm --ssh-open lab --ssh-path /work/walk.tak --ssh-save
```

Use local JSON row arrays. Replace `--add-comments` with `--edit-comments` or `--delete-comments` for ID changes. Use `--by` to filter a list. Set `--ssh-platform windows` for Windows. Optional `--ssh-python COMMAND` selects Python.

Preview by default. Check the returned server paths. Existing conversion targets stop the command. Add `--ssh-save` to create a sibling TAKM or update the named TAKM. Conversions and marker saves need temporary space. Comments append in place. TAK additions skip duplicates in imported Comments. If `saved` is null, reopen the destination and check each change before retrying. See [receipts](../docs/cli-outputs.md#server-edits).

### SSH options

~~~text
tak_viewer.exe --headless --ssh-list ALIAS --ssh-path FOLDER [--ssh-platform linux|windows] [--ssh-python COMMAND]
tak_viewer.exe --headless --ssh-open ALIAS --ssh-path FILE --screenshot out.png [--ssh-platform linux|windows] [--ssh-python COMMAND] [--frame N] [--select A,B] [--plate N]
tak_viewer.exe --headless --ssh-open ALIAS --ssh-path FILE --ssh-timeline OUT.json [--ssh-milestone-shots NEW_DIR] [--frame N] [--ssh-platform linux|windows] [--ssh-python COMMAND]
tak_viewer.exe --headless --ssh-workspace ALIAS --ssh-path FOLDER --screenshot out.png [--ssh-platform linux|windows] [--ssh-workspace-expand] [--ssh-python COMMAND]
tak_viewer.exe --headless --ssh-test-progress ALIAS FOLDER [1|3] --ssh-platform linux|windows --ssh-python "COMMAND"
~~~

- Default platform is `linux`, including macOS hosts. Omit `--ssh-python` for discovery. Pass empty `--ssh-path` to list top-level drives or `/`. Open requires a file and either a screenshot or timeline. It lists the parent and opens the listed row in an empty tab.
- `--ssh-timeline` runs read-only without a desktop window. Reports first-byte and packet timing, server preparation, uncompressed install proofs, marker/force pixels and UI frame timings as JSON lines. `--ssh-milestone-shots` saves the offscreen frames. Set `--frame` to a frame with points and active forces when the first frame is empty. UI timings exclude software raster time and desktop presentation. Send no write flags with a timeline.
- For open, `--ssh-cancel-after-ms N` sends Escape after N ms from open. `--ssh-stall-cancel-after-ms N` tests no-byte cancellation. `--ssh-dump OUT.json` exports the loaded data. `--ssh-markers-only` keeps received markers and ends deferred analog reads. Use it without timed cancellation.
- Open edit hooks `--ssh-comment TEXT` and `--ssh-label unlabel` require `--ssh-save` and exercise the normal server write path. Workspace restart is in-memory. Add `--ssh-workspace-expand` for explicit real connect/list.
- For local screenshot fixtures, `--ssh-demo off|connecting|connected|markers_ready|lost|top_windows|top_linux|progress` uses fake state without SSH. Ready/top scene needs a local sample. The `progress` demo shows saved marks beside fake SSH rows.
- The Progress test needs an SSH alias, `--ssh-platform` and `--ssh-python`. Use a top-level test folder such as `X:\tak_viewer_agent_test_demo` on Windows or `/tak_viewer_agent_test_demo` on Linux or macOS. Use only synthetic `sample.tak` and `sample.takm` files. Omit the number to read both marks. Pass `3` to change Recorded to Cleaned, or `1` to restore Recorded. For a write, use a Python command with write access limited to that folder. Check the seal and bytes before removing the test folder.

[SSH outputs](../docs/cli-outputs.md#diagnostic-outputs)

