# GRAPH cells

Standalone arrangement contract of GRAPH cells: markers, force plates, EMG. Numeric processing → [device-filter.md](device-filter.md). Approved Figma `ihdCliNxdtoMucIjjcjR3w`. The older cells draft `시안 3 보강` and grid frame `378:882` no longer exist. Current samples: page `269:700`, section `394:462`; combined force plates and center of pressure → [section `1882:2116`](https://www.figma.com/design/ihdCliNxdtoMucIjjcjR3w?node-id=1882-2116).

## Cells

- Cell kinds: `Selected` (follows selection), one named marker, `Combined`, `Tracks`, `Center of Mass`, one joint angle, one force plate, [combined force plates, center of pressure](#combined-force-plates-and-center-of-pressure), one device channel. Marker, `Center of Mass` and plate cells hold any lines of X/Y/Z or Fx…Mz, at least one. Body cells show values computed from the markers on a worker.
- List (▶, 190 to 232 pt with the pane width, closed at first): Markers (`Selected`, each selected or shown marker, `Combined`, `Tracks`), Body (`Center of Mass`, `Hip`, `Knee`, `Ankle` with `L` `R`), Force plates, EMG. EMG = every device without plate structure, never by name. One such device → its channels directly; several → one row each.
- Click a name → one cell with all lines. Click a letter → one cell with that line. Click a channel → one cell. Click a lit one → its cell closes, same as ×. A whole cell lights the name, a one-line cell lights its letter, never both.
- `L` `R` of a joint: amber while its markers are missing on this frame.
- `Selected` row differs: letters show or hide lines of the one `Selected` cell. Last line off closes it. Point at a lit row → its cell gets an outline.
- Shape not chosen: one column, up to four rows. Fifth cell opens a second column, filled top to bottom (4×2, 4×3, 4×4). Closing moves later cells up.
- Shape chosen (squares, saved layout, `Fill grid`): fill empty cells from top left; × leaves an empty cell. Full → one more row to four, then one more column. 16 = most; status says so.
- Smaller shape keeps filled cells in reading order and drops the rest.
- Drag a name onto a cell (title `EMG` = every channel of the one device): replaces it, `Replace: <name>` preview. Drag a cell name: swap or move. Dropping a device fills its target, then later empty cells.
- `Fill grid`: all cells become the first 16 channels in order, smallest square (8→3×3, 16→4×4).
- Plate ▶ shows Mx/My/Mz rows. `Lanes` on a hovered plate cell name picks any of Fx…Mz for that cell only. Floating plate graph keeps its own lines. `3D` in the plate row toggles it.
- Hover text: channel number on channel names, max |Fz| on plate names.
- Remember the point and parent for a fixed marker in the same recording. Use a file key without storing its address. Check C3D contents before restoring a column. Across files use a unique group and name or a unique name. Never guess between equal candidates. Keep missing cells and explain ambiguous matches in Korean.
- No undo steps; a saved layout brings an arrangement back. Unchanged cells keep curves and value zoom when they move. File replacement decides the arrangement again.
- Small cell: enlarge icon and filter badge have room before the name is cut. Badge without room → funnel mark, `Lanes` without room → arrow, values without room → `···` with the values on hover, `Merge` menu in a narrow `Tracks` cell.
- Toolbar stays one line; items without room move into `···` from the right.
- Esc closes one thing per press: shape menu, list inside the filter box, filter box, enlarged cell. Yellow range stays.

## Combined force plates and center of pressure

- List, `Force plates`: floor number before each name, `COP` after `Fz`. Two or more plates of known place and direction in the file → column `Combine` with a tick per plate. Other plate there, or two of one name → dim box, reason on hover. One tick → row `Choose one more plate`. Two or more → row `Combined 1+3` with `Fx` `Fy` `Fz` `COP`. Click, light, close and drag rules as other rows. `COP` is lit in either view.
- Ticks: `Settings.combined_plates`, device titles as in plate cells. Same for all files, views and restarts. Ticked plate missing in this file → stays ticked, does not count. Combined cells follow the ticks. Under two → the cell says what to do. No undo step.
- Values: `view_data/plate.rs` `add_up` on `biomech/cop.rs`. Same frame means, upward force, `Minimum force` with equality and pressure center as the force arrow of the 3D view. Each plate decides alone whether it counts in a frame. Force = sum in the recorded axes of the ticked plate with the lowest number, every other plate turned into them first. COP = plate COPs weighted by upward force.
- No plate reaches the minimum → gap, `—`, `No load`. A ticked plate without a complete sample → gap, `—`. Another minimum needs no restart.
- `Filter`: these cells use the filtered frame means of the same device chains, before the minimum and the COP. Badge = the chain of these plates, or `Mixed` when any step or setting differs. No own filter.
- One worker per choice of plates makes force and COP of the whole take, shared by all cells of that choice. Changes during its work start one more run after it. Another minimum keeps the old values until then, other plates or filters show `Calculating…`.
- `COP` cell: `Time | Floor` beside its name, `Time` first. Under 200 pt: short name `1+2 COP`, `▼` menu with `Time`, `Floor`, `Enlarge`. Under about 80 pt the name gives way to the menu. `Time` = X above Y in mm.
- `Floor` = seen from above. X = X of the 3D view to the right, Y = opposite of its Z upward, mm, one scale. Only the plates the cell is about, with floor numbers. Path of the frames in view, ringed dot at the current frame, values top right. Fit = these plates and the COP of the whole take, so playback and zoom move nothing. A COP far off (hardly any force) grows the map by the size of the plates at most. No time axis: clicks and drags on the map do nothing.
- Row height: a row with a `Floor` cell weighs 2, any other 1. Unit = (height − time strip − 3 pt × (units − 1)) / units. Double row = 2 units + 3 pt. Neighbours and empty cells of the row are as high. Enlarged cell = whole pane.
- Approved pictures: draft section `1854:2116` on `111:184`; fixed sample [section `1882:2116`](https://www.figma.com/design/ihdCliNxdtoMucIjjcjR3w?node-id=1882-2116) on `269:700`. 3D shows nothing new.

## Shape menu, saved layouts, defaults

- Menu: 4×4 squares, `Channels`, `Combined`, `Tracks`, `Force plates`, `EMG`, saved layouts with ×, `+ Save layout` with name field and `Save` inside the menu. Same name updates. Entries without a device in this file are disabled.
- app.ron `graph_layouts` stores name, rows/cols, chosen, and per cell: marker group/name/UID with lines, device key + channel index, plate key + lines, `Center of Mass` file axes + front-back axis, joint + side, combined lines, or COP plate key + view. Each layout is its own text, so an older viewer drops only layouts with a cell it does not know. Never put a new cell kind in `device_layouts`. Old `device_layouts` show in the menu until the first change in the new list; earlier versions keep reading their own field. Old name-based channel cells resolve by original file channel name. Absent identities retained. No filter chains, file addresses or samples. Saving/updating/deleting preset = undoable App action.
- `graph_start` = last arrangement chosen by the user; follows marker renames before the next file opens. Next file opens with it when every cell resolves there, else with `Selected`. Not a choice: automatic opening. Old app-wide `Combined`/`Tracks` setting becomes this first arrangement.
- Each device chain affects every assigned cell and its floating plate graph; cell placement does not create separate processing state.

## Channel names

- Settings → `Channels` lists devices from open files and saved entries. Each row has a channel, short name, muscle and side. Choose `Everyone` or `This person` before changing assignments. Reset clears shared names and assignments while preserving personal changes.
- Short name key = recorded device NodeName + zero-based channel index. Reader joins NodeName to channel headers by structural UID, on existing reader workers; no serial exposed. Native identity survives device-order changes across files and SSH reads. Missing/unproven NodeName falls back to old generated title and requires stable device order. Never infer identity/physiology from names. Duplicate titles do not resolve. Legacy generated device titles still resolve by their original ordinal; loading upgrades resolvable cells to native name/index.
- Display = trimmed user name, otherwise original file channel name; `ch N` in hover text of rows and cell names. Saved cells match channel index; renames never rewrite files/preset identities.
- Enter saves a short name and advances. Leaving the field saves it too. Esc cancels the draft. Store names in app preferences. Each change is one App action.

## Lazy access and performance

List uses metadata/fs only. Visible cells and [EMG Colors](device-filter.md#muscle-color) share deferred analog samples. The list, hidden panes/tabs and cells behind an enlarged one start no reading/filter/graph work. Large curve preparation/disposal remains background work. Drawing cost never grows with file length. Name/suffix/clear share one chip clip. Truncate the title within the space left for the suffix and clear button.

Idle frames compare arrangement without copying it and reconcile graphs only after arrangement changes. Worker-built curve meshes publish at most one lane per application frame across all views and sizing passes, within the shared 4 ms publication window. Keep the previous picture only for the same curves (new time or value scale); another filter result starts blank. Screenshots wait for pending mesh publication. Never reduce sample or line precision. Trace output records GRAPH cell substeps and mesh installation for performance diagnosis.

Use painter clip rectangles for visibility. Disable egui's extra coarse tessellation culling: it rescans every cached mesh vertex each frame, while the renderer still clips to the same rectangles. Measure the full app and compare rendered pixels before accepting this choice (agent 정함).

User limit: Filter ON frame ≤20 ms, target16 ms. Preserve exact sample values and graph quality; measure loading, first graph, EMG arrival, promotions and playback without exclusions. Quantized i16 storage rejected for precision loss. Shared exact buffers and prepared frame meshes reduce four-view spikes; extra mesh copies can increase resident memory.

## Released evidence scope

2026-11-17 release validation: core236/viewer724 Windows tests, reader20 real files, fast/full30 comparisons, geometry/pixel equality. Eight conditions×three alternating OFF/ON rounds passed all48 executions. Four-view filtered maxima: local15.670 ms, WSL12.090 ms. Historical failed runs retained with raw traces in external device-grid experiment report. CPU headless evidence covers the measured33/122 MB files; GPU and all500 MB inputs remain unproven.

<!-- AUTO_APPEND: release-v0.37.0 -->

2026-11-18 v0.37.0: user approved release with recorded quiet Filter-OFF frame16.426 ms (122 MB m8, outside Devices). Official final gate: branch1/48 quiet runs above16 ms; main2/48, max19.843 ms. Official quiet Filter ON ≤20 ms everywhere; branch ON max15.337 ms. Strict16 ms target still missed. All loaded and earlier failed/intermediate runs retained; no unconditional16 ms claim. Reuse completed gate on identical product code; release integration does not rerun it. CPU headless scope33/122 MB; real mouse feel, GPU,500 MB and nonfinite payload bits remain unproven.
