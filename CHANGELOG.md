# 변경 사항

## v0.161.0 — 2027-01-02

- Agents open a window on the frames to judge with one command. `--only` now needs `--span A-B` or `--span all` for every tab, and `span` in `tabs.json`. Without it the command stops before a window opens.
- A span tab opens paused in the middle, at 0.5x, with the span in yellow. The green range and GRAPH show 100 more frames on each side. The camera is close to the selected markers and the markers joined to them, also in tabs you have not opened yet. Names, trails, body and measurements are off, sticks are on.
- A span outside the take is never cut to fit. The tab shows the whole take and `--list-windows --wait` ends with the reason.
- `--commands only` prints a short guide for opening a window for someone.
- `--set fit=selection` sent before the first picture of a tab is kept.
- Windows you open yourself and your saved settings stay as they were.

## v0.160.1 — 2026-12-31

- The body is sharp and smooth from the first moment you play or turn, on Windows with a graphics card. Before, a viewer on a busy computer could show rough edges, or a blurred body with a much simpler shape, for seconds or until you closed the window.
- The viewer no longer tests the speed of the graphics card before it draws the body well. It draws with fewer samples only when the card itself is slow for 60 pictures in a row, and goes back to the best picture at a pause a minute later.
- The body no longer disappears for a moment when the graphics card hands the drawing over to the processor.
- Computers without a usable graphics card, macOS and Linux draw as before.

## v0.160.0 — 2026-12-30

- Add force plates up. Open the list in GRAPH (▶) and tick two or more plates under `Combine`. A new row such as `Combined 1+2` opens their force together in one graph. Click `Fx`, `Fy` or `Fz` for one line. The numbers are the ones on the floor.
- See the center of pressure. Press `COP` beside one plate or beside `Combined`. `Time` shows X and Y as lines in mm. `Floor` shows the plates from above, the path of the frames in view and a dot at the current frame.
- A row with a floor map is twice as high. Every line graph keeps one height.
- Your ticks stay for the next file and the next start. A ticked plate that is not in a file waits for the next one.
- A plate counts when its upward force reaches `Minimum force` in View → Settings → Force plates, as for the red arrows. No plate reaches it → `No load`. Plates that stand turned to each other are turned into the axes of the lowest number first.
- `Filter` works here too. The blue badge names it.
- The list is a little wider in a wide GRAPH, so plate names fit beside the new buttons.
- Commands: `--graph-cells 2x1:plates,cop:floor --combine 1,2` for pictures, `--numbers FILE --combine 1,2` for the values of every frame, `--biomech FILE --combine 1,3` for two chosen plates of a take with three, and `combine`, `cop` and `cell` in `--send PID --set`.
- An older viewer opens your settings as before. It drops only saved layouts that hold one of the new graphs.

## v0.159.0 — 2026-12-30

- In the GRAPH list, the L or R button of Hip, Knee or Ankle turns amber on a frame where the joint has no angle because markers are missing. Point at it to read which ones, for example `L Ankle · Frame 472 · Missing LHEE, LTOE`. A button whose graph is open keeps its own color inside the amber edge.
- The colors come with the joint angles, so they show once you open a joint graph or turn on Joint Bars for that file. One open joint is enough for all six.
- `--biomech` names the same markers as `missing_markers` on each frame without an angle.

## v0.158.0 — 2026-12-30

- `Reconstruct` brings back the marker points a take had when its `.takm` was made. Open the menu of a file or press `Shift+R`. All names go away, Comments and Progress stay, `Ctrl+Z` undoes it. It works for local files that hold these points, also right after you saved a `.tak` as `.takm`.
- New `.takm` files are smaller, mostly by a third to a half, and hold these first points. They open as fast as before. Viewers up to v0.157.0 cannot open them: update every computer that reads your files (`Help → Check for Updates…`). Files you already have open and save as before.
- Editing, Comments, Progress, recordings and files on servers work with the new form. Every save keeps the first points, or tells you why it could not save.
- New commands: `--update-takm FILE…` brings old files to the new form, `--reconstruct FILE.takm --out NEW.takm` writes a restored copy.
- Fixed: saving a file on a Linux or Mac server took away the right to read it from everybody else. It keeps its rights now.
- Fixed: a save could be refused after bringing back a deleted marker when the short id of the marker also occurred by chance in device data.

## v0.157.0 — 2026-12-29

- A `.takm` file on this computer shows its first picture sooner. On the reference iMac it took 34 ms before and 7 ms now for a 3.6 MB take, 101 ms before and 17 ms now for a 23 MB take. All markers and force plates come a little sooner too.
- The viewer no longer holds back a ready picture for up to 0.1 s, reads the file in a few large pieces and reads its details once. Files stay as they are.

## v0.156.0 — 2026-12-29

- Edit a recording of your actions like in Premiere Pro. Shortcuts, Mouse and Agent are three rows of one clip. They are cut, trimmed and sped up together.
- Pick a tool with V, B, R or C. Press I and O, then `'` to take a part out. What comes after moves up, so no gap stays. One Ctrl+Z brings it back.
- Press Ctrl+R for Speed/Duration, or drag the end of a clip with R. 50% to 1600%.
- Right-click a cut to bring back the removed part or to join the two sides. This also works after you open the file again.
- Find Mark In, Mark Out, Extract and bigger times under the picture. Press Clean Up above the rows to speed up idle parts. What plays keeps its speed, also when it was already playing as you began to record.
- Read bigger text in the settings, the title bar and the rows. The timeline keeps its size after each edit.
- Zoom and the picture row are gone. Zooms saved before are not shown and stay in the file. Saved cuts and speeds play as before, and older viewers can open what you save here.
- The last edit before Ctrl+W or the close button is always saved.
- A file that cannot take edits opens for playing only and says why. Before, you could edit it and lost the edits when you closed.
- In `--edit-recording`, use `extract`, `restore` and `join`. A `cut` needs 60 ms on both sides. Zoom rows are refused by name. The output is schema 2 and has no zooms.

## v0.154.0 — 2026-12-29

- Open View → Settings → Force plates. Show the plates, green light, force arrows and numbers separately. Light starts off. Click a plate to see its graph.
- Enter an arrow size from 0 to 1000 and a minimum upward force for all plates and files. Clear either box to use each plate's saved value.
- Arrows use complete samples and start at the center of pressure. A plate without measurements keeps its number. Other plates still show their arrows.
- Use --plate-light on for green plates in pictures.

## v0.153.0 — 2026-12-29

- The Anatomy panel now shows which static file it uses. Click the name to pick another one, also when the viewer found one by itself.
- Drag a file from EXPLORER or from the desktop onto the Anatomy panel to use it as the static. The open file stays open.
- A static you pick is always used, also when its name or date says another person or day. An amber mark shows that. A static with another marker set still cannot be used.
- The viewer remembers your pick after you close it. Click `×` to go back to the static it finds by itself.
- `--send PID --set static=auto` does the same as `×`. `--biomech` still refuses a static from another day.

## v0.152.0 — 2026-12-28

- Drag a yellow range in the playback bar and press `F`. The green working range becomes that range, and playback stays inside it.
- Point at the playback bar and press `Shift+F` to play the whole file again. `F` there uses the yellow range, also one made with V and B.
- The frame, the yellow range, the graph and the camera stay as they are. `F` over the 3D view and in a graph works as before.
- A recording of your actions now shows this `F`.

## v0.151.0 — 2026-12-28

- Right-click one Unlabeled point in 3D or its row in Labeling. Choose Add Additional…, type the marker name and press Enter. The row also works during a gap.
- With no set, Enter creates Additional. With one set, use it or pick New set…. With several, choose a set first. Give a new set its own name. Esc closes an open list or cancels the box.
- Sets that read the same get a number in front, like 1 · Arms and 2 · Arms. Point at a long name to read all of it. The number is not saved.
- Move the whole track or use the yellow range and arrows. Undo and redo the points, name and any new set together. Save to TAKM.
- If the sets of a file cannot be read, the menu stays off and tells why.
- In `--edit`, use `add_additional` with `group` for a set number starting at 1 or `new_group` for a new set name.

## v0.150.0 — 2026-12-28

- Turn on Joint Bars and open its arrow in Anatomy. Choose Auto or 100, 200, 400, 800 or 1600 degrees/s. One choice covers every file and pane. The first setting is 800.
- Auto fits all eight bars to each take. Brief spikes still show a plus sign. The speed beside a bar keeps its value.
- Use `--joint-bar-scale` for pictures and activity numbers. Read the choice and effective step in the output.

## v0.149.1 — 2026-12-28

- The player and the edit command now stop you from saving while recording or if the recording has changed. Stop recording, then reopen it and edit again.
- If recording stopped by accident, wait 30 seconds and try again in the same player. The player warns you before you lose your edits.

## v0.149.0 — 2026-12-28

- See Neck and Trunk with both legs in Joint Bars. All eight bars fill at 800 degrees/s. A missing value hides the entire bar until it returns. Zero stays visible.
- Read Trunk and Neck in the activity numbers. Replay uses the same switch as before.

## v0.148.0 — 2026-12-28

- See which markers the gap summary leaves out and how to list every gap. Find device names, shortcuts you can change and free marker names.
- Keep saving pictures when a name is missing or a frame is out of range. See which names were missing and which frames were used for each file. If the graphs take too long, see when to try again with a new request ID.

## v0.147.0 — 2026-12-28

- 화면과 사용 방법은 그대로입니다. 출시 전에 빠진 시험과 작업 결과가 늦게 도착할 때 생기는 오류를 더 찾아냅니다.

## v0.146.0 — 2026-12-28

- Save a picture of the agent window before you save your edits. Use `--picture` for the whole window or `--picture-view` for the current 3D view.
- The viewer waits for graph lines and measurements. If you close the tab or switch files, it stops. Pick a new PNG name each time.
- On Windows, you can save pictures to a Linux folder in WSL. Keep your viewer settings on a Windows drive.

## v0.145.0 — 2026-12-28

- In v0.144.0, you could not save a copy of the starting graph layout with a command. Now you can give it a name and save it.
- Run `tak_viewer --commands` to see a short list of 55 commands. No window or internet needed.
- Pick a command to see examples and which files it can change. Try `tak_viewer --commands --edit` or use `tak_viewer --commands all` for the full list.

## v0.144.0 — 2026-12-28

- Read, change or reset personal settings with a command. Preview a change and see the old value. Close all viewer windows before you save.
- The command keeps file permissions and stops if a setting would be lost. It tells you when it hides a saved server command.
- In a separate agent window, show joint graphs, swap two graph cells or choose which force plate lines to show.

## v0.143.1 — 2026-12-28

- When you export to C3D, the viewer now checks for more signs that the file changed. It skips the take if it finds a change, even when the file size and time stayed the same.
- If the file is busy, the viewer tries again. On Unix, you can use a colon in the export name.

## v0.143.0 — 2026-12-28

- Use commands to check a recording, try edits and save them in the same TAKM file. You can try edits on a log file too. If a file moved, you can point to its new home for one replay.
- To save, give the recording number and the edit token from your last check. If the recording grew, its edits changed or you picked a different copy, check again. The token checks what you started with. If you change the steps, check the new length and clips before saving.
- In an agent window, a command can start a recording and stop one started by command. You can undo a removal while that window still has a copy. The remove command warns you that it deletes the recording for good.

## v0.142.0 — 2026-12-28

- Versions v0.111.0 through v0.140.0 could mix two takes in one C3D file if the open file was replaced. Markers could come from the first take and force data from the second. If this happened, export again from the right file. The viewer now skips a file when it detects a change.
- Use a marker's ID to pick it when two markers have the same name. An agent can export one or more takes with unsaved marker edits. Each result tells you where the data came from and whether it used those edits.
- Preview a single C3D export before saving. The viewer blocks output to the project's input folder, even through a link.

## v0.140.0 — 2026-12-28

- Channels table: a blue check box for left and one for right in every row, as in the Anatomy panel. The letters L and R stand only in the head line and still set all rows. Both boxes are orange while the side is missing.
- Channels table, keyboard: Tab from a muscle goes to the boxes of its row, the checked one first, and Space checks a box. Before, Tab lost the keyboard while the list was open. Enter does not check a box.
- Settings: while a box or button there has the keyboard, Space presses it and no longer starts playback, the arrows no longer change the frame, and single letters do nothing. Undo with Ctrl+Z still works. A click elsewhere gives the keys back.
- Channels table: a Space typed into a field just before Tab no longer reaches the next control.

## v0.139.0 — 2026-12-28

- Choose several muscles at once in the Anatomy panel. Every row has a box for left and one for right. Bones in the middle have one box. Click a name for both sides.
- Ctrl+click a muscle on the body to add it or take it away. A plain click chooses that muscle alone. A second click or Esc clears the choice.
- Chosen muscles and checked boxes are blue, no longer red. A dash in a box means that a part of the group is chosen.
- EMG Colors is a button beside Joint Bars, Channels… stands at the head of the list. Without a channel table a click on it opens the table.
- The Anatomy panel, the body in the 3D view and the Channels table show names, numbers and controls only. All sentences, hints and explaining hover texts are gone. A name that is cut still shows whole when you point at it. Without a fitting static the panel is grey and offers Pick Static….
- Channels table: orange L and R mean that the side is missing and the row is not saved yet. A blue number is a row of this person only. An orange number is a muscle on two devices, in the panel it has an orange dash. One Reset stands under the rows, for the table that is lit above them.
- Channels table, This person: changing or clearing a muscle, or pressing L or R, no longer lets a row of everyone's table come back that this person's own row had hidden. It stays empty with a blue number. Reset brings everyone's rows back.
- The Stretch button, its colors and the color legends are gone from the window. Commands still give muscle lengths, `--anatomy-stretch` still draws them.
- Watch shows the Anatomy list as it was while you recorded: chosen muscles, search, open groups and scroll place. In older recordings it opens the groups that hold a chosen muscle.
- The name beside the pointer is the one of the bone or muscle you chose. The sacrum alone no longer reads Pelvis.
- In commands `--anatomy-pick` and `--set pick=` take several muscles, separated by commas. `pick=none` clears them. `--state` lists them in `pick_ids` and says in `checks` how much of each row is chosen.
- A picture command with an unknown name in `--anatomy-pick` or `--anatomy-hide` ends with an error and writes no picture.
- The checks of the marker names, no longer in the panel, come with the commands: `notes` and `lower_only` in the `anatomy pose` line, `anatomy_notes`, `anatomy_lower_only` and `anatomy_activity_error` in `--state`.

## v0.138.1 — 2026-12-28

- You can delete a recording while several files are converted or while Progress is saved. The other work goes on, and the recording leaves the file as soon as it is free.
- If Undo of a deleted recording was refused and you worked on, Ctrl+Z tells you the reason again before it goes on to older steps.
- A recording that you brought back with Undo no longer drops out of the list for a moment.
- `Recordings` and `Watch` stay in the bottom bar when you come back to a file while its Comments are still loading.
- A TAK that you renamed together with its TAKM shows its recordings again, and you can record with it.
- When the original file is gone, Save As no longer brings back a recording that another window deleted. This works if your window had seen the deletion.
- Windows: a Comment written in the moment another window saves the same file is no longer refused.
- Live commands with `--send` work again after an edit that skipped some parts.

## v0.138.0 — 2026-12-28

- Point at a recording in the `Recordings` list and click × to delete it. It leaves the list at once and the file a moment later, together with its cuts and zooms. Markers, Comments and the other recordings stay, and so do their numbers.
- Clicked the wrong one? Press `Undo` in the row, or Ctrl+Z. This works until you close the viewer, also after a save or a new recording.
- × is dim while a recording is running or open in a replay window. Point at it to see why.
- The list marks recordings that are running or being watched. `Recordings` in the bottom bar now counts the running one too.
- If a file cannot be changed, the recording stays in the list and the bottom bar tells you the reason.
- Remove recordings from the command line with `--remove-recording FILE.takm N`. Try it with `--dry-run` first. The command has no undo.
- A click on `Recordings` or `Watch` right after opening a file no longer misses. Both keep their place while the pointer is on the bottom bar.

## v0.137.0 — 2026-12-28

- The bottom bar shows how many recordings the open file has. Click `Watch` to play the newest one. Point at it to see its number, start time and length. Files on a server show neither.
- Click `Recordings` to see all recordings of this file in a list above the bar, with date and length. Click one to play it. Old logs in Downloads are folded at the bottom. `View → Watch a recording…` opens the same list.
- The first recording is now number 1 and every recording keeps its number. In commands `--recording 1` used to mean the newest. Leave `--recording` out to get the newest.
- After you stop recording, `Watch` turns white for 12 seconds and a note says where the recording is. If Save As ended the recording, `Watch` still plays it from the old file and the list shows that file too.
- A replay shows the bar and the list as they were while you recorded. Recordings from older versions show neither.
- Settings, Hotkey and other floating windows now lie above the layout tabs. Their titles and close buttons stay free.
- In a narrow window the bottom bar drops the file name and small details first. Its texts no longer run into the version.
- `--send PID --state` lists the recordings of the active file with number, start, length and whether the end is missing.

## v0.136.0 — 2026-12-27

- Turn on Joint Bars in Anatomy to see how fast each hip, knee and ankle turns. A full bar means 800 degrees per second. A dashed line points to the farther leg.
- Turn on EMG Colors to see muscle activity on the body and percentages in the list. Each muscle uses a 0.1 second average. The scale runs from zero to its highest clean average in this file.
- Open Channels… to assign a muscle and side to each channel. Choose Everyone for the device’s shared table or This person to change individual rows across one person’s files. The other rows follow the shared table.
- If two devices in the same file report the same muscle on the same side, the table flags both assignments. Other muscles keep their readings. Clear one assignment if the devices have separate tables. If they share a table, give the devices different names before the next recording.
- Channels… remembers the last device you chose for each open file. After Undo or a return to Everyone, a new row follows the side shown in the table. Anatomy tells you when the file is still loading.
- Record my actions keeps the muscle assignments and short names used with EMG Colors. Watch restores the colors, percentages and joint bars even on another computer. Your current channel tables stay as you left them. Anatomy explains when a recording has no usable assignment.
- Follow the long back muscle from the lower back (L4) through the upper back (T10) to the neck (C4). Color between electrodes is an estimate. Hover over the row for the three readings.
- A narrow Anatomy panel now wraps its buttons so the left edge stays visible.
- Switching away while the body loads and coming straight back during playback no longer leaves the view stuck on a missing pose message.
- For screenshots and captures use `--joint-bars` and `--emg-colors --emg-map MAP`. Use `--activity-numbers` for joint speeds and muscle activity at every frame.

## v0.135.0 — 2026-12-27

- In this version: Body pictures on Linux no longer cut each other's graphics connection · One program for the desktop viewer and the public download
- Linux: body pictures drawn at the same time without a window no longer cut each other's graphics connection. Before, one that ended could make another fail with `EGL core context unavailable`.
- Mac: a failed off-screen drawing setup releases its graphics context at once.
- Windows viewer, also the one behind the desktop shortcut: `Help → Check for Updates…` takes the published version. No Git, no building. An older or equal published version means your viewer is up to date.
- Save Captures and `--capture` without `--out` also work for a file outside the repo. The pictures go to a new folder under `tak_viewer/captures` in the temp folder, never beside the recording.
- A folder marked with `.tak-viewer-root` protects its `input` folder like the research folder.
- The viewer here and the public one are built from the same program and test files. Example file names in messages are neutral.

## v0.134.0 — 2026-12-27

- Record what you do with View → Record my actions. The recording stays inside the open TAKM. With a TAK or C3D open, the viewer makes or opens the matching TAKM first and leaves the original as it is. Saving does not stop the recording.
- Watch it like a video. Click Watch in the bottom bar after you stop, or choose View → Watch a recording… and pick the date and time. You see the screen, the mouse, the keys you pressed and what each one did. Mouse, shortcuts and agent commands have their own signs.
- Cut parts out, change the speed, zoom in or hide a shortcut. The recording opens the next time as you left it, and you can bring a cut part back.
- Names of other open files, folders and servers stay out of the recording. The replay names what it cannot show.
- Older logs still play. Changes to them last until you close the window. One recording holds about two hours of ordinary work or half an hour of very busy work. At the limit it is saved and you can start the next one.

## v0.133.0 — 2026-12-27

- Keep working in Explorer during Delete, Rename, Cut and Paste, Undo and Redo. Open the next recording right away. Keep files in the moving batch closed under every name.
- Delete sends closed TAKM and C3D files to the trash on their own disk. Ctrl+Z brings them back. Leave files in place when no safe trash is available.
- Protect open files, replacements, linked sources, original TAK files and protected input. Check the original folder on restore. Keep ordinary folders such as `.Trash-notes` visible.

## v0.132.1 — 2026-12-27

- On Mac, saving Comment types from the command line can proceed as soon as the last window closes, even if the viewer is starting another program. Open windows still block the save.
- Retry or start an update in another Mac window as soon as the previous attempt ends. A running install still blocks a second one.

## v0.132.0 — 2026-12-27

- Smooth body outlines at rest and in saved pictures. Thin fingers no longer break into dots. On Windows, the viewer measures how much smoothing adds to the whole frame and uses it in motion only below 10%.
- Draw the body on the graphics card from the first picture, also when you press play at once.
- Without a graphics card, one large view shows the moving body in time more often. Four visible views keep the lighter moving picture.
- Keep dragging beyond the view while the button stays down. Stop on lost focus or pointer loss. Match X-ray picking to the visible layer.
- Check the pose, size and body before saving a picture. Retry a failed draw once and restore the previous view and frame if the retry fails.

## v0.131.0 — 2026-12-27

- Restore the file from the selected deletion even when another file had the same name. Refuse a reused home trash record or an occupied destination. Keep failed restores available for retry.
- Keep a different file safe if it takes the chosen Save As destination while a local save waits.
- Keep editing markers during a local save. Undo and redo edits while the file is written. Press Save again to write later edits next. A star marks changes still waiting for a save.
- Keep a queued copy after a failed command or Comment write. Keep an earlier C3D choice when the next picker is cancelled. Record the original input for each request and result.
- Delete still does not work in a folder on another disk than your Linux home. The file stays in place.

## v0.129.0 — 2026-12-27

- In this version: Record my actions shows who did what, and how · Faster Windows updates and steady tabs · Keep the right files and markers selected and make graph readings consistent
- Turn on `View → Record my actions` to record camera moves, playback, file and marker selections, and edits. The log says whether you used a mouse, a key or a shortcut. It also marks actions by the viewer and by commands. When the source is unclear, it says unknown.
- Recording does not change your edits or `Ctrl+Z`. It is off until you turn it on. Turn it off to see where the file was saved.
- `tak_viewer --read-actions FILE` lists the actions in order. Add `--counts` to see how often you used a shortcut or the mouse for each action, or `--at MS` to see the state of the screen at one moment.
- The file can include paths, visible server names, saved search terms and text from confirmed edits. It omits pointer positions, raw typing and login fields.
- On public Windows x64, choose Help → Check for Updates… and confirm Update to download the new viewer. Keep the name `tak_viewer.exe` in a writable folder.
- Upgrading from an older public source build still needs its checkout and build tools once. Or unzip `tak_viewer-windows-x64.zip` in a new folder and start the viewer there.
- The viewer checks the download size, SHA-256 and version before replacement. A failed download leaves the running program in place.
- Restart asks about unsaved work, including edits in another tab. Cancel keeps the edit. A rejected Comment commit cancels the restart request.
- When you turn a paused 3D view with the right mouse button, the tabs stay bright and floating windows keep their order.
- With 30 files open, you can move to the next file if the current one closes everywhere.
- In either file list, removing another row keeps your last pick as the start of a Shift-click.
- Save as .takm skips disconnected servers and tries only eligible files.
- File sizes in lists, searches and save messages use the same MB as Windows Explorer.
- Marker Info shows <1% or >99% missing when rounding would hide a partial recording.
- Labeling, Marker Info and graphs use Other Group for rigid bodies.
- Floating graphs use the same decimal places as the graph pane.
- The playback bar spaces frame numbers by the same rule as the graph.
- Mac help and hints show Cmd where it works. Close a view with Ctrl+W.
- Marker Info, the 3D marker menu and the value under the pointer on a marker graph round coordinates like the exported numbers.
- A red band marks missing records on any visible device line. Zero counts as a record.
- Reopening a file remembers which same-name marker you picked. An uncertain pick stays empty with a notice.
- Moving a label keeps displaced points unnamed when another marker supplies a safe record template.
- Two-way device filters work from three consecutive values.
- Unreadable settings get a dated copy and a notice. If copying fails, the window leaves the file alone.
- Double-click close to the same spot in one graph or time strip to reset zoom.
- Undo and Redo show skipped steps for Comment types and file conversions.
- Reopening keeps your camera and the picks and ranges you set during a preview.
- Explorer reports a stopped folder read and lets you retry.
- The viewer explains server conversion failures in Korean.

## v0.128.0 — 2026-12-27

- Nothing on the screen changes. This version is for agents that work with the viewer through commands.
- `--body-numbers` writes for every frame how far each muscle is stretched, left and right in percent, and where the body model stands. `--overlay-numbers` writes the distance between markers of the same name in two files.
- A frame without markers gives an empty value, never 0.
- `--comment-types` changes the list of Comment types, only while no viewer window is open. `--check-update` tells whether there is a new version. Installing stays in the Help menu.
- C3D export by command offers the name forms and frame ranges of the window.

## v0.127.0 — 2026-12-27

- An agent can now use the view of a window it opened itself: play, stop, play backwards, change the speed, jump to the next gap, turn, zoom and fit the picture, follow a marker.
- It can also show and hide things (names, trails, grid, force plates, body model, panels), set up graphs, lay files over each other, and make, move and close tabs.
- `--list-settings` shows all names. A name that cannot work now says why.
- Your own settings stay as they are. A window you opened yourself refuses these changes.

## v0.126.0 — 2026-12-27

- An agent can now work in a window it opened itself: open and close files, go to the next or previous one, edit markers, undo, redo and save.
- A window you opened yourself still refuses every change.
- Nothing unsaved is thrown away by accident. To close a file with unsaved edits, the command must name exactly what is lost. If you edit something in the meantime, it is refused.
- Undo by command takes back only edits made by command, never yours.
- Save As by command never writes over a file that is already there.
- For you too: with one file open in two views, saving in one view could leave out a Comment that the other view had not been able to write. The save now stops and tells which view has the Comment.

## v0.125.0 — 2026-12-27

- Nothing on the screen changes. This version is for agents that work with files on a server through commands.
- Edit the markers of a server file with the same list as `--edit`, add, change or delete its Comments, and turn a server TAK into a TAKM.
- Without `--ssh-save` a command only shows what it would do. Nothing is written.
- After a save the file on the server is read again and compared. If the connection breaks and the result is not known, the answer says so and tells how to look.
- A TAK on the server is never changed. A file that only has the name of a TAKM, but is a TAK inside, is refused.

## v0.124.1 — 2026-12-27

- On Windows, saving a file could let you rename, move or trash it in the viewer’s Explorer while it was still open. Explorer now blocks all three actions after Save.
- This protection also covers hidden tabs, overlays and linked folders. One open file stops the whole request.
- If a linked folder points to a different file when the viewer checks your Progress change, the viewer cancels the change.
- After Save As, `Ctrl+Z` can undo your latest Comment even when the file is in another tab.
- When Undo skips a step and reaches a rename or Progress change, it now changes the file and shows how many steps it skipped.
- A save in a hidden tab no longer stops playback or clears the file tags you picked in front.
- Reopen two views of the same file and each gets its own camera, frame, ranges and marker selection back.
- You can edit markers after reopening the same recording through another path.
- A failed Comment save on one file no longer blocks a marker save on another. A server tab shows `*` while edits still need saving.
- If a server file is damaged or the server refuses to open it, other files on that server stay connected.
- Server save refusals now use plain Korean. If a save succeeds but the viewer cannot read the file back, the message explains how to retry.
- Export to C3D shows a new folder right away, even on a slow disk. The TAKM conversion summary counts files that actually finished.
- A `.takm` in your WSL home goes to the Linux trash even when Windows uses its long path.
- Full screenshots use PNG compression, and picture commands skip pop-up fades.

## v0.124.0 — 2026-12-27

- The viewer opens C3D files that Motive wrote: open window, Explorer, drop, recent files and commands. Markers, force plates and other devices show as for a TAKM.
- Edit the markers of a C3D as in a TAKM: name, unname, delete, exchange, fill, smooth, undo. `Ctrl+S` writes into the open C3D. Save As makes a new one and goes on there.
- Before a C3D is replaced, the new file is read back and compared as a whole with the old one and your edits. If anything else differs, the save stops and the old file stays.
- Explorer cuts, copies, renames and deletes a C3D like a TAKM. A TAK is still never changed.
- A C3D has no place for Comments, Progress, marker order or a skeleton, so the viewer says why these do not work. Lines between markers show when all 39 standard names are there.
- A C3D exported with MotionBuilder axes stands the right way round. The viewer tells the two axis settings apart by where the force plates of our lab are.
- For agents: `--save-c3d` writes a new C3D with its original settings, and `--summary`, `--numbers`, `--export-c3d` and `--edit` read a C3D.
- Two tabs on one file: after Save As in one tab, exporting the old file no longer mixes in the new edits. This was also so for a TAKM.

## v0.123.0 — 2026-12-27

- An agent can now read and move a viewer window that is already open, with `--send`: frame, chosen markers, yellow range, tab and view.
- Only windows that a command opened with `--only` can be moved. A window you opened yourself tells its state and refuses every change.
- While a question is open, or you type, drag or edit, the window refuses changes and says why.
- A command that comes too late is not carried out, and the same command never runs twice.
- These changes are only a different view. They do not enter `Ctrl+Z` and do not touch a file.

## v0.122.0 — 2026-12-27

- Nothing on the screen changes. This version is for agents that work with the viewer through commands.
- `--edit` reads a list of marker edits, does them in order and saves the result as a new `.takm`: name and unname, merge, exchange two markers, delete points, fill gaps in four ways, smooth, and move, rename or delete a marker of the set.
- The file you start from is never changed. One bad line in the list stops everything, and no new file is left.
- The answer tells for every line which tracks and frames changed, and which gaps were skipped and why. `--dry-run` shows this without saving.
- Naming an unlabeled point names its whole track, as in the window.

## v0.121.0 — 2026-12-27

- Nothing on the screen changes. This version is for agents that work with the viewer through commands.
- `--numbers` gives the coordinates of all markers for every frame, without the limit of 8 markers and 500 frames that `--summary` has.
- It can add the distance of two markers, the angle of three, the missing markers of each frame, the gaps before and after a frame, and the center of mass that the 3D view draws.
- A value that is not there is empty, never 0. The center of mass says if markers were filled in for it. The direction of the pelvis is empty when a pelvis marker it needs is missing.
- `--list-takes` lists the takes of a folder. With `--find` it also looks in the folders inside.

## v0.119.0 — 2026-12-27

- Nothing on the screen changes. This version is for agents that work with the viewer through commands.
- Saved Comments of a `.takm` can be changed and deleted by command (`--edit-comments`, `--delete-comments`). Each row names the Comment by its ID and says what it holds now. If the Comment says something else, the command refuses.
- A viewer window that already shows the file keeps its old list until you open the file again.
- `--convert-folder` makes `.takm` copies of all `.tak` files in one folder. Files that already have one beside them are skipped. It tells how many Comments came along and how many did not.
- `--headless --export-c3d-batch` exports several takes to C3D at once. A taken name gets a number, no file is overwritten.
- All four can show first what they would do (`--dry-run`).
- `docs/cli-coverage.csv` lists the viewer's actions with their command, or the reason why there is none. A check fails when a new menu item, a new hotkey or a new command is missing there.

## v0.118.1 — 2026-12-26

- You can close the 3D view you are in while `Record my actions` is on and another view is open. Before, the viewer stopped.
- You turn, move or zoom a file on this computer while it still loads, close it and press `Ctrl+Shift+T`: the view comes back as you left it. Before, that view was gone.
- A server file you close while it still loads comes back with its whole motion in view. Before, it came with the view, frame and markers of the file shown before it.
- Two rarer cases keep the right view now, too: a TAK you save as TAKM before its tab was ever shown, and files you close together and open again.
- `Shift+F` in a file without any marker position changes nothing. Before, the viewer forgot the view you had turned by hand.
- You change a Comment, but another window changed the same one first: `Ctrl+Z` goes on with the step before it. Before, it could stop at a step that only moved the frame and the selection.
- Force plate and EMG graphs with a `Zero-lag` filter look different at the start and end of a recording and beside gaps. The filter now carries the curve on past its end in the same way as Smooth for markers. Before, it did so for a few samples only. In two recordings the usual EMG envelope moved by up to 18 % of its height, and by more than 1 % only within 0.15 s of an end. A high-pass or band-pass alone starts and ends at 0. Smooth, saved files and pieces too short for the filter stay as they were.
- Everything else looks and works the same. Inside, seven long program files are split by topic, and some work that was written several times is written once.

## v0.118.0 — 2026-12-26

- `F` in a graph limits playback to the yellow range too, as in Motive. `Shift+F` gives the whole take back. `Zoom Fit` does the same as `F`. The frame you are looking at stays, and you can still go to frames outside the range.
- `F` in the 3D view works as before.
- `Export to C3D…` writes unlabeled markers as `Unlabeled_5034`, as Motive does. Before, there was a blank instead of `_`.
- Compared with Motive again: centimeters, frames counted from 1 and numbered unlabeled markers give the same file byte for byte.

## v0.117.0 — 2026-12-26

- One click on an unlabeled point now names its whole track, also across gaps and jumps. You do not need `All` for it.
- A yellow range and the direction arrows still limit it.
- Points that already have a name still stop at breaks, for naming and for Unlabel. Check `All` for the whole track.

## v0.116.0 — 2026-12-26

- Every start shows the same panels: Explorer above Graph on the left, the 3D view in the middle, Labeling beside Edit Tools on the right and Comments below them. How you left the panels last time no longer matters.
- Your tabs, open files and 3D view splits come back as before. You can still move, resize and hide panels while you work. That lasts until you close the viewer.
- `Reset Layout` brings back the same panels.
- Marker Info, Markersets and Anatomy start closed. Open them with the buttons in the top bar. The small floating graph does not show at the start, because Graph has its own place now.
- The bar between the Labeled and Unlabeled lists starts lower, so more named markers fit.
- In a window about 1,600 wide, the Interpolation choice in Edit Tools shows `…` in place of its name. It fits at 1,920 and wider.

## v0.115.0 — 2026-12-26

- `Export to C3D…` is one window now, 760 × 600: folder, file name and settings together. No second window from Windows follows.
- The folder part has the tree you know from Explorer on the left (workspace, recent export folders, this PC) and folders and C3D files with date and size on the right. Back, forward, up, a path you can click, search with subfolders and `New Folder` are above it.
- A file that is already there is never replaced and never stops the export. The new one gets a number: `walk_01 (1).c3d`. The window shows the final name before you export.
- Several files: three names, and `+9 more` opens the rest.
- The settings: start and end frame, zero based, units, scale and the three axes. A changed row has a small arrow back to its first value. The axes start with +X −Z +Y. Frame rate is shown, not changed.
- Unlabeled markers are always in the file. A marker keeps its plain name. Only when two assets use the same name, the asset name stands in front of it. The command `--headless --export-c3d` keeps every choice for names, unlabeled markers and axes.
- Recordings that failed before can be exported now: 65,535 frames and more, more than 255 markers or channels, very long marker names, no marker in the range, and recordings of 2018 with other plate names.
- With three force plates the first part of the file has the same size as in Motive's files.
- A problem with a folder is written in the middle of the file list. After an export the status bar names every file that could not be written.
- An export you start while another one runs waits for its turn.

## v0.114.0 — 2026-12-26

- A click now gives a name only up to the next break: a move of more than 45 mm in one frame, or more than 10 missing frames. Unlabel stops at the same breaks. Before, a click named the whole take.
- The range row under `QuickLabel` is one line now: `Range (mm / frame)`, `Max Spike`, `Max Gap` and `All`. Change the two numbers right there. The old pop-up is gone.
- Check `All` to name the whole take, breaks or not.
- A yellow range always wins. The row then shows `Only 300–900` in yellow and names change only inside it. Clear the range to go back to your settings.
- The text of the two top rows in Labeling is 11 pt and shrinks with a narrow panel.

## v0.113.1 — 2026-12-26

- First time you open a file on this computer: the view fits the whole motion as soon as it is there. Before, it could stay fitted to the starting pose, and the figure walked out of the picture. If you turn, move or zoom the view while the file loads, it stays where you put it.
- The view the viewer remembers for a file on this computer belongs to that file. If you close the viewer while the next file is still loading, that file no longer opens with the view and frame of the file before it.
- A file you step past quickly, or one in a tab you never looked at, opens on its whole motion next time, unless the viewer already remembers an older view of it.
- Narrow views saved by older versions stay. Press `Shift+F` to see the whole motion again. Files on a server keep their first view, as before.
- Everything else looks and works the same. Inside, the tests are grouped by topic and repeated tests are merged. 15 tests that need a recording, an output folder or a run of their own now count as skipped, not as passed.

## v0.112.0 — 2026-12-26

- The other muscles have their textbook shape too: neck, shoulder, chest, abdomen, arm, hand, hip, thigh, calf and foot. 46 shapes changed. Hide the muscles on top with the eyes to see the deep ones.
- Three new rows: `Plantaris`, `Dorsal interossei of the foot` and `External oblique aponeurosis`.
- The rib cartilages 8 to 10 are there.
- The neck muscles are single strips with a dark filling behind them. The filling goes away when you hide a neck or trapezius muscle.
- `Stretch` measures the changed leg muscles from their new ends. Percentages of gluteus minimus and semimembranosus change by up to 6 and 4 points. Plantaris has a value too.
- Muscles run into each other and into bones less than before when the body moves.

## v0.111.0 — 2026-12-26

- New `Export to C3D…` in the File menu and in Explorer's right click, for `.tak` and `.takm` files on this computer. The window has the rows of Motive's export window in the same order: frames, zero based frame index, unlabeled markers, units, axis convention, scale and marker name syntax. Your last choices are remembered.
- An open file starts with its green working range. Edits you have not saved yet are exported as you see them, and the file itself stays unsaved.
- Pick several files in Explorer to export them into one folder. A C3D file that is already there is kept.
- Force plates and EMG go into the file with the markers. Gaps stay gaps.
- Checked against Motive 2.2.0: three exports of one recording (meters with MotionBuilder axes, millimeters with Visual3D axes, frames 700 to 800) are the same byte for byte. Centimeters, custom axes, scale, unlabeled markers, frame index from 1 and names with the marker set are not compared with Motive yet.
- Not in the window yet: timecode, finger tip markers and other frame rates.
- New command `--headless --export-c3d`.

## v0.110.0 — 2026-12-26

- Ctrl+Z and Ctrl+Y now take back changes only: marker edits, Comments, Progress, files moved, renamed or deleted in Explorer, Comment types, saved folders and names you gave to tabs, channels or graph layouts.
- Moving the frame, turning or zooming the 3D view, selecting, setting a range, opening or closing tabs and panels, arranging graphs and changing display options are no longer steps. They stay as they are when you press Ctrl+Z, and they no longer use up Ctrl+Y.
- Undo shows you what it changed: it goes to that file and, when the change is on another frame, to that frame. The camera stays.
- Edits of a file you closed are kept. Ctrl+Z tells you which file to open again (Ctrl+Shift+T) and goes on with the open files in the meantime.

## v0.109.0 — 2026-12-26

- The deep muscles of the lower back have their textbook shape: erector spinae, multifidus (row `Deep spinal muscles`) and quadratus lumborum, both sides. The erector spinae now fills the hollow beside the spine from the pelvis to the ribs.
- The sheets behind them (thoracolumbar fascia, latissimus dorsi, serratus posterior inferior, lower trapezius) lie on the new shape. Muscles poke through them less than before when the body bends, turns or walks.
- The dark slits beside the lower ribs and the small holes in `X-ray` are gone.

## v0.108.2 — 2026-12-26

- `Help → Check for Updates…` no longer reports a failure after a good update on Windows. The viewer now takes the install folder from the build script it just ran, so it checks and restarts the viewer that was really built.
- An update counts as done only when the installed viewer reports the version of the downloaded source. An older viewer left in the folder no longer passes.
- If you update from v0.104.1 or older with a public copy, that old viewer can still show the failure message one last time. Close it and open the viewer again: the new version is there.

## v0.108.1 — 2026-12-26

- Biomechanics reports skip static recordings made on a different day and try the next candidate. If you specify a mismatched recording or no suitable candidate remains, the report gives both dates and leaves the affected angles unavailable.
- Dump, help image, SSH workspace and benchmark image commands protect recordings when an output path links to them. Ordinary output folder rules stay the same.
- Automatic screenshots use the final tab colors immediately. The interactive viewer keeps its layout, controls and animation.
- Grouped the viewer and reader files by task. Shared vector, filter and gap-filling calculations. Smooth and graph filters retain their current end rules.
- Added checks for damaged files, missing tests and incomplete public exports.

## v0.108.0 — 2026-12-25

- Every row of the Anatomy list has an eye. Click it to hide or show that muscle, bone or whole group, left and right together. This is the way to see deep muscles: hide what lies over them.
- `Show all` and the number of hidden rows appear above the list while something is hidden. Ctrl+Z and Ctrl+Y work on the eyes. Everything is on again when the viewer starts.
- A click in 3D goes through hidden parts to what is behind. Muscles that come into view lose the dark shade of the ones that covered them.
- Obliques and Lower back are now under `Core`, the hand group is under `Upper body` and the foot group under `Lower body`.
- New command option `--anatomy-hide` for pictures.

## v0.107.0 — 2026-12-24

- New `Anatomy` button in the top bar, also `View → Anatomy`: muscles, bones, tendons and fasciae, and the head stand on your markers in 3D. It starts off.
- The body takes its size from the static of the same person and day. You type nothing. The viewer looks for the static in the folder of the take, `Pick Static…` lets you choose one. A static recorded on another day than the take is not used, and the viewer names both days. The joint angles follow the same rule.
- The bones follow the marker names as they are in the file. A wrong name makes the body look wrong: with front and back of the head exchanged, the head stands upside down. Correct the name and the body is right at once. The viewer never changes a marker or a file for this.
- A thin line joins a marker to the body when it stands more than 21 mm off the skin: gray for the usual distance at that place, amber for the rest. `Marker Gaps` turns the lines off.
- Short hints in the Anatomy panel: check the front and back names of the head, pelvis markers that look low, names in the static that cannot be in that order.
- The panel lists the muscles by group, with search, left and right. Click a muscle in 3D or in the list to mark it red. `Muscles`, `Bones`, `Tendons and fasciae` and `Head` can be hidden one by one. `X-ray` shows the bones through the muscles. `Stretch` colors leg muscles that are longer than in the static.
- With Anatomy on, click the name of a joint angle graph to see only its two bones in color.
- With the 16-marker lower body set you see the pelvis and legs only. When a knee, ankle, foot or wrist marker is missing for more than half a second, that limb is hidden until the marker is back.
- Leg length is an estimate from the markers. Against a tape the rule was within about 2 cm for half of 54 people, and 7 cm or more off for one in twenty. The trunk is drawn without clothes, so markers on chest, back and pelvis stand a little off it.
- The viewer also opens on a computer without a graphics driver, and Anatomy works there.
- Fixed: after a click in a GRAPH cell that was not drawn yet, a key such as `C` could edit the selected marker instead of the clicked one. Now nothing is changed and the status line says why.
- Model: human-muscle-rig by Robin Neubauer, adapted from BodyParts3D, CC BY 4.0. See `Help → About TAK Viewer…`.

## v0.106.0 — 2026-12-24

- GRAPH list, `Body` title: new small button `auto dir` for `Center of Mass`. It is off at first, and the viewer remembers your choice.
- With `auto dir` on, a file in which the person walks both ways shows AP rising on the way there and on the way back. ML plus is the same side of the body both ways. UD does not change.
- Gray bands mark the turns. AP and ML have no line and no value there.
- On the way back the AP and ML numbers are turned around the middle of the walked path. They are not positions in the lab. A blue `auto dir` beside the cell name tells you so.
- A file in which the person faces one way only stays as it is, also with the button on.
- More files now get the names AP and ML instead of X and Z, also with the button off. 60 % of the frames must fit an axis, before it was 80 %. So walks with long turns get names too.

## v0.105.0 — 2026-12-24

- `View → 3D View → Center of Mass (COM)` shows the body's center as an orange 7 cm ball. A line goes down to a dot at the height of the force plate. It starts off.
- The ball uses eight markers: C7, CLAV, both ASIS, both knees and both ankles. When some of them are hidden for up to 50 frames (at 100 Hz), it goes on smoothly. At the start and end of a file it stays hidden until the markers are there. You cannot click it, and it is never saved in a file.
- GRAPH has a `Body` group in its list. `Center of Mass` draws the same center in mm, also with the ball off.
- Its three lines are named AP (front-back), ML (side to side) and UD (up-down) when the pelvis markers show that the person faces along an axis of the file. If not, they are X, Y and Z. Plus and minus of the named lines match the lab's C3D files, so the line on file Z has the opposite sign of a marker's Z line.
- `Hip`, `Knee` and `Ankle` draw the joint angles in degrees, left and right apart. `Fill grid` shows all six. The lines are plain X, Y and Z.
- Joint angles need a static file of the same person and day. They use only the markers of the official Motive set: pelvis, KNE, ANK, HEE and TOE. Your own inner knee and ankle markers change nothing, and the static needs none. Read X, the bend. Y and Z rest on an assumption about how the leg is turned. The viewer looks for the static in the folder of the take. If there is none, `Pick Static…` in the graph lets you choose one.
- New command `--biomech FILE` writes center of mass, center of pressure, ground force and joint angles as numbers. It opens no window and changes no take.

## v0.104.1 — 2026-12-23

- A closed panel opens again where it was: same place, same width, same tab order. This works for all seven panels, however you close them, in any order, and after a restart. Before, only Graph came back to its place. Explorer could come back wider or inside the Graph column, and Labeling and Edit Tools side by side became one tab group.
- While a panel is closed, only the 3D view takes its room. Panels at the other side keep their width.
- If you moved other panels meanwhile, the panel opens next to its old neighbors, or at its old side of the window.
- The side icons bring back panels you closed on that side to their old places.

## v0.104.0 — 2026-12-23

- GRAPH has one time strip under the whole grid, not one per column. Its numbers run once across the full width.
- Click, drag, the V/B flags, wheel zoom and the other strip actions work across that full width. Each graph above still shows the full time range, so the strip numbers no longer line up with each column.
- With two or more columns, the Tracks range band sits above the shared strip. One-column grids look as before.

## v0.103.0 — 2026-12-23

- Seven panel buttons in the top bar, after Help: Explorer, Labeling, Markersets, Edit Tools, Marker Info, Comments, Graph. One click opens or closes a panel. They are no longer in the View menu.
- Filled = in front. Outlined = open behind another tab. Plain = closed.
- Click a panel behind another tab to bring it to the front. Before, choosing it in the View menu closed it.
- All seven fit in the smallest window, also while recording. With a zoomed window the last ones move into `···`.

## v0.102.0 — 2026-12-23

- Tabs are easier to tell apart. The open tab has white text and a light line under it, in the top tab row, in the file tabs of a 3D view and in pane titles such as EXPLORER, GRAPH, Labeling and Edit Tools.
- Tabs no longer sit in grey boxes. Thin lines separate the top tabs and the file tabs. Pane titles have no lines between them.
- The blue line on top of tabs is gone. The blue edge around the active 3D view stays.

## v0.101.1 — 2026-12-23

- Comments are numbered 1, 2, 3 in the list, on the timeline and in messages. Before, the first Comment after opening a file again was number 1025.
- The number stays the same under every sort and closes up after a delete. Comments already made do not change.
- `--list-comments` and `--add-comments` also give `number`, the one on screen, next to `id`. `--pick-comment` and `--edit-comment` still take the `id`.

## v0.101.0 — 2026-12-22

- GRAPH opens beside EXPLORER and holds up to 16 cells: selected markers, one marker, Combined, Tracks, force plates, EMG. Pick them from the list (▶) or the shape menu. Drag a name onto a cell, swap cells, enlarge one, save a layout.
- Devices is now part of GRAPH. Saved layouts, channel names and filters stay. Where the Devices tab was, GRAPH opens.
- All cells share one time and one yellow range. Drag in any cell to set the range, also in force plate and EMG cells, where a drag moved through time before. Drag the time strip to move through time.
- Every curve shows its value at the current frame, and curves fill the panel height. While playing and zooming the white line stays in view, and all cells keep their curve when the page turns.
- Selected, Combined and Tracks follow your selection: Delete, Fill, Smooth, Unlabel and M work on all selected markers after a click there. After a click in a cell of one marker, a force plate or EMG, they work only when that cell shows exactly the selected markers. Otherwise nothing changes and a note says which marker is selected. The time strip counts as the cell you clicked last.
- Undo takes back every change of the cells. The next file and the next start open with your last arrangement, matched by marker name.

## v0.100.0 — 2026-12-22

- S and A step through names as shown: down the left column, then down the right, same as Go To Next Label.
- Hiding and showing the right, left or bottom side brings back the same arrangement: side by side stays side by side, with the same sizes and front tabs. Also after closing and starting again.
- After a new Comment, Enter opens a text field over the 3D, also with COMMENTS closed. Enter saves, Esc leaves the Comment without text, a click elsewhere saves first. M, T and playback work as before.
- 3D right-click Label Marker shows all names of a set in the two Labeling columns. Lists stay inside the window. Too many names for the window height → the scroll bar shows from the start.
- Fill, Smooth, Unlabel and Delete messages name the marker when one changed. Left-out gaps show names and frames, three at most, then a count. Point at the line for the list. Pattern Based says which marker and frames have the largest estimated error.
- Corrected hints: `[ ]` and V / B on the yellow bar, Z / Shift+Z, Open Beside, Record my actions.

## v0.99.0 — 2026-12-22

- Shift+click in the marker lists picks the rows as shown: down the left column, then down the right. RKNE to RANK no longer takes left-leg names along. Names hidden by a search or a fold between the two rows still count.
- Esc closes only the top menu, list or window, or leaves the text field. That press no longer clears the yellow range or your picks. Esc is Cancel in the Unsaved changes box.
- Save As works after the opened file was renamed, moved, deleted or changed by another program. The changed file is never overwritten. The message says so.
- A Comment cell stores what you typed when you click elsewhere, open another file or close the window. Esc drops it. If it cannot be written, the text stays and a Notice says so.
- D switches QuickLabel on and off, same as Q.
- Reorder on: a 3D click only selects, and Label Marker is off with a reason.

## v0.98.1 — 2026-12-22

- Fix undo after a click in a panel. A click on QuickLabel, an arrow, the asset filter, Link to 3D Selection, Interpolation, Max. Gap Size or Max. Freq also recorded two false panel moves. The next Ctrl+Z removed every panel, then undo and redo stayed stuck, so earlier fills and labels could not be undone. Q and D were not affected. The bug was already in v0.97.0.
- Each of these clicks is now one undo step. Panels stay in place.

## v0.98.0 — 2026-12-22

- QuickLabel starts off, as in Motive. A click in 3D only selects until Q, D or the button turns it on. The choice then stays for every file, view and tab until the app closes. Never saved. Ctrl+Z and Ctrl+Y cover the switch in any view.
- `--shot-label` turns QuickLabel on by itself.
- Fix README. Delete removes at once since v0.91.0, no question first.

## v0.97.0 — 2026-12-20

- Conventional Full Body (39) shows LPSI before LASI. Drag names and extras between columns in Reorder. Label Marker and Markersets follow the saved columns across files.

## v0.96.0 — 2026-12-20

- Labeling shows Conventional Full Body (39) in two fixed columns. Extra markers follow each side. Use file order restores this layout.
- Clear known November defaults on settings load. Keep custom orders. Headless screenshots can read a settings copy with `--settings-file`.

## v0.95.0 — 2026-12-19

- Result — one control row. Q toggles, D enables, Shift+D unlabels. Range popup keeps both lists fixed. Remove legend. Bold panel tabs, layout names and Labeled.

## v0.94.0 — 2026-12-19

- Drag the numbered yellow flags on the GRAPH ruler to adjust the edit range. V sets the start, B sets the end, and Shift+B clears both. Right-drag sideways to zoom time or up and down to zoom values. Shortened the graph hint.

## v0.93.0 — 2026-12-19

- Labeling shows Unlabeled Markers in two columns that grow with the pane. Ctrl and Shift clicks keep the list in place. Click either % to sort low first, high first, then return to name order.

## v0.92.0 — 2026-12-19

- Start Labeling on All. Keep the chosen set when picking markers in 3D, the list or the graph. Turn on Link to 3D Selection to follow the 3D pick. QuickLabel keeps the visible name order.

## v0.91.0 — 2026-12-18

- Delete selected marker samples immediately in the yellow range or across the whole take when no range is set. Ctrl+Z restores all removed samples in one step.

## v0.90.0 — 2026-12-15

- Tracks → Merge Up keeps the upper name. Merge Down keeps the lower name. Pick either row first. Fill empty frames from the other row. At overlaps keep the surviving row’s XYZ (inferred) and move the other points to FKA. Yellow limits the edit. Undo once.
- QuickLabel → Go To Next Label follows the visible column down in either time direction. After RUArm_3 at frame 8, arm RPSI in two columns. One-column LASI and left-to-right column transitions inferred.
- QuickLabel name collision keeps the clicked row in the readout. Double-click a named or free row to center its current point in 3D.

## v0.89.0 — 2026-12-14

- View → Markersets (live2 §1, §8). Right-click or use the row ellipsis to move, rename or delete a definition. Enter accepts the new name. Undo or redo each change in one step. Save names and order to TAKM, including rows without samples. Keep colors and linked tracks together. Delete releases linked samples. Skeleton definitions stay read-only.
- Labeling (Motive probes 07, 33, 36 and live2 §9). Restore direction arrows, Increment and Link to 3D Selection. Both arrows start on. Turning off the last enables the other. No arrow shortcuts. A/S step labels. Default to next label.
- Range (probe 01). Selected/All uses the yellow range or entire take. Fragment/Spike follows enabled directions from the current sample. Initial limits 10 missing frames and 70 display mm/frame. Boundaries inferred.
- Fill Gaps (probe 29, live2 §9). Offer Constant, Linear, Cubic (default), Pattern Based and disabled Model Based. Ctrl+Shift+C explains the missing model solver.
- Redo (probe 22, live2 §9). Ctrl+Shift+Z and Ctrl+Y.
- Max. Gap Size (probe 09) defaults to 1000 per view. No stored value to migrate.
- Tracks (live2 §6, §9). Merge Up keeps the named track. Merge Down keeps the released track. Use toolbar buttons. One undo per merge. No shortcuts.

## v0.88.0 — 2026-12-14

- Motive live2 §1, §6. Show every name in file order. Click a name under All to focus its asset. Sort each column by % and reset with Label. Tracks keeps free rows in recorded order.
- §2–3. Unlabel keeps former names as FKA rows in selection order. QuickLabel puts displaced points under the clicked point’s former name. Z and Shift+Z select the full gap and jump to its midpoint.
- §5, §7, §9. Keep selected names visible through gaps. Match marker menu choices and name order. Confirm Delete for the yellow range or whole take. Q returns to Select Mode.

## v0.87.1 — 2026-12-14

- Keep the old name selected after Unlabel. Count only points present at the current frame in 3D.
- Show the next QuickLabel name by the pointer even with Marker Names off. D switches QuickLabel on or off. Q and Shift+D keep the mode.

## v0.87.0 — 2026-12-05

- Open raw, copy and agent files in one 3D view with `--only raw.takm --overlay copy.takm --overlay agent.takm`. Use the same options in each `--tab` or add `overlays` to a tab in `--from` JSON.
- Show launch overlay results per file in the window list. Wait for both overlay slots with `--list-windows --wait PID`.

## v0.86.1 — 2026-12-05

- Save action recordings under Downloads in the `motive_tak_viewer` folder. Each recording gets its own folder, even when the file is on another drive or on an SSH server, or the window is empty.
- Show the full log path after stopping. If the viewer cannot use Downloads, show the reason and leave recording off.

## v0.86.0 — 2026-12-05

- Use View → Record my actions to save a text record of what you do. A red timer shows while recording. The status bar gives the log path when recording stops.
- Include manual seeks during playback, held step keys, selection names, panel changes and capture folders. Keep committed search and Comment text.
- Report SSH failures by host, action and reason. Report skipped lines when storage falls behind. Mark an unfinished recording if closing times out.

## v0.85.2 — 2026-12-05

- Build and run TAK Viewer natively on Apple Silicon. The Mac bundle uses local signing.
- On Mac, Command-click an SSH file to open it beside the current view. Command+Z can restore an Explorer file from the Mac Trash if its old name is free.
- Native Mac screenshots honor the requested size even when the regular viewer window was saved maximized.
- In a Mac build from a Git archive, Check for Updates tells you to install the new release with the install script.

## v0.85.1 — 2026-12-04

- Show overlay file 3 in red (`#FF3B3B`) in the 3D view, OPEN EDITORS and marker graphs. File 2 stays white.
- In the graph X row, the file 3 dashes and the red X curve are close in color. Tell them apart by the dash pattern.

## v0.85.0 — 2026-12-04

- Ctrl/Shift-click 3D file tags, then choose 겹쳐 보기 from a picked tag. The first picked view shows up to three files. Other views stay open. One undo restores the whole overlay change.
- File 2 has white rings and lines. File 3 uses light violet. Keys 1/2/3 toggle visibility. Explorer Add Overlay fills the next free slot. Slot numbers stay when an overlay is removed.
- Comments record file 3 after the existing fields. Older viewers still read the rows.
- Moving a 3D view to a new tab keeps overlay edits and ongoing reads. Undo keeps unrelated reads running. Reopening a closed group refuses a duplicate source. If the 30-file limit blocks Undo, the action stays.
- Esc closes a popup or editor before clearing picked tags. Graph hover stays light on recordings with many gaps.

## v0.84.0 — 2026-12-04

- Pattern Based fills every selected marker in one press. One selected marker is enough. Pick references and calculate from the open file alone. Max. Gap Size still limits the fill. Default 75 frames. Raise it for longer gaps.
- Prepare in the background after opening. Keep the 0.82.1 controls and layout. Fill Target shows all selected names in the existing row. The status line reports what filled and why a press has to wait.
- Known limits. First press right after opening a long take can take about 0.18 s on a Windows disk or 0.56 s from the WSL folder. Six-marker whole-leg fills at 15–20 s can take about 0.25–0.28 s.
- Check one-ended fills at range boundaries, where the old button leaves the gaps empty. In the final check, nine out of ten errors were within 141–225 mm across the tested edge groups, with none over 1 m. Train single-toe hides at 12.5 s had higher pooled p90 error than the old button.
- Route thresholds and blend weights chosen on earlier recordings ship in the executable. Closed files' edit sessions stay in memory. Large takes opened from the WSL repo folder can take over 0.3 s to show markers, as measured on 0.82.1 too.

## v0.82.1 — 2026-12-01

- Fix Windows Shift + digit shortcuts. Number-row and number-pad digits use the same shortcut in Hotkey capture, Record Keys and Comment commands. Dedicated End keeps its own shortcut.

## v0.82.0 — 2026-12-01

- View → Settings… → Hotkey… opens a four-column shortcut list. Search by text or press a key combination to find it. Sort to put assigned User keys first.
- Double-click a Comment Type row or click its pencil to assign a key. Enter saves, Esc cancels, and Delete or Backspace clears the selected shortcut. The popup names the command that already uses a conflicting key.

## v0.80.4 — 2026-11-27

- Ctrl+S and Save in the close question work again on the WSL drive (`Z:`). Save closes the old file before it puts the new one in its place.
- A failed save opens a Notice: `저장하지 못했어요. 편집 내용은 아직 남아 있어요.` with the reason in plain Korean.
- Drag a 3D view's tab up onto the top tab row: a new tab opens with just that view. The view no longer disappears. Same file, frame and camera; no reread. A tab's only view and other panels stay where they were.

## v0.80.3 — 2026-11-27

- Unlabel works in fully labeled files (no Unlabeled marker yet). New Unlabeled track copies any plain marker record; parent 0, slot 0.
- Notice and `파일을 열 수 없어요` windows draw on the top layer, above layout tabs, and open in the middle of the screen.

## v0.80.2 — 2026-11-27

- Public copy: WSL trash path test uses only neutral names. v0.80.0 and v0.80.1 stay local; this release publishes them.
- Release helper: `publish --supersede vX.Y.Z` skips an earlier finished version already contained in this one and records it as superseded.

## v0.80.1 — 2026-11-27

- Public copy check: neutral user name in the WSL trash path test. No app change.

## v0.80.0 — 2026-11-27

- EXPLORER right-click menus for WORKSPACE files and folders, OPEN EDITORS and SSH, as the approved Figma proposal. Only commands that work on that row show; no dim items.
- New folder, inline rename (F2), cut/copy/paste, move to trash (Delete). Rename, cut and trash `.takm` only; `.tak` copies only. Never over another file; nothing in repo `input/`. Every change is one Ctrl+Z / Ctrl+Y step.
- Trash: Windows Recycle Bin on drive paths, Linux home trash for Linux and WSL `/home` paths; elsewhere refused.
- Pick several WORKSPACE files (Ctrl/Shift click, Ctrl+A). Batch Save as .takm (skips existing), Set Progress (one undo), Copy Paths, Cut, Copy, Delete. OPEN EDITORS: Save, Close Others, Close Saved, Close All, Show in WORKSPACE.
- Save All TAK as .takm on a folder. Find in Folder searches every subfolder. Show in File Explorer, Copy Path, Copy Name. Server TAK saves as .takm on the server without opening.
- List keys while EXPLORER has focus: Enter, Ctrl+Enter, F2, Delete, Ctrl+C/X/V/A, Shift+Alt+C/R/F.

## v0.78.1 — 2026-11-26

- Wrap Comment text and marker names in the COMMENTS panel. Grow each visible row to fit.

## v0.78.0 — 2026-11-24

- Save new `.takm` files as standard USTAR archives. Read layout 1 and layout 2.
- Keep every retained source stream at its original ordinal. Verify rebuilt stream bytes, provenance and the camera ledger.
- Show the first pose while exact markers load. Relay pre-encoded stages on SSH. Load plates and other analog separately.
- Append Comment events in their own archive members. Recover earlier events after a torn final write.

## v0.77.0 — 2026-11-23

- SSH opens draw the requested frame first. Preview adds one pose every eight frames, the requested frame, playback, exact Labels, gaps, and Comments.
- Verify original marker bytes before swapping in exact motion. Keep camera, frame, range, and selection. Enable graph values, editing, and saving when exact motion arrives.
- Use PCo for preview and exact marker coordinates. Start forceplates after exact marker paint, with Zstandard and automatic zlib fallback. Keep other analog on demand.
- Keep an interrupted preview visible and read-only. Headless diagnostics record transfer stages, offscreen pixels, and hashes and sample counts for installed exact data.
- 50 connected-list opens across 25 takes drew first marker pixels in 181–524 ms. Median 247 ms. Connection setup and monitor display fall outside this timing.

## v0.76.3 — 2026-11-23

- Release helper: `finish` always updates the desktop shortcut exe to the finished version. Open windows keep the old exe. Skip when the shortcut is already newer or on a test remote.

## v0.76.1 — 2026-11-23

- Fix EXPLORER → SSH opens from empty tabs. Create the 3D view and draw markers.
- Wait for the first completed marker frame before reading forceplate samples. Hidden tabs wait until shown. Keep other analog on demand.
- Check real marker pixels after an SSH list click with a fake server.

## v0.76.0 — 2026-11-23

- Add Help → Check for Updates… on Windows and macOS. Click checks the source's upstream in the background, asks `Update` / `Not now`, runs the existing build script (Windows `빌드.cmd`, macOS `scripts/01_build_macos.sh`), then asks `Restart` / `Later` after the usual save prompt. Nothing runs at startup. Refusals and failures in easy Korean with the log path.

## v0.75.1 — 2026-11-23

- Read SSH host names from the native home folder on Windows and macOS.
- Prefer the short alias when a matching Tailscale address uses the same direct host, account and port.

## v0.75.0 — 2026-11-23

- Build, verify and install a native macOS app from the shared source.
- macOS: Option drag and pinch, Command labels in File, Korean system font, local time, and Finder capture folder opening.

## v0.74.2 — 2026-11-23

- Explorer lists local `.tak` and `.takm` symlinks to regular files. Use target size and modification time.

## v0.74.0 — 2026-11-22

- Labeling `Reorder: On/Off`: drag labeled rows inside a group. `Moved` tags only rows actually moved. Order icon menu: `Use file order`, `Add names from open files`; `Done` or Esc ends.
- Order shared by scope: same marker set name → all files; Extra Markers → by name in any file; LabelGroup → by group name. v0.72.0 list kept as fallback.
- Labeling layout from user-confirmed Figma: Search in Selected row; group title + dim count; no grip column when Reorder Off. Removed from UI (functions kept): selection/Pattern target line, A Prev/S Next (A/S keys), Increment, Back/Fwd, Link to 3D Selection (saved values apply); disabled reasons → tooltips. No undo/redo icon (Ctrl+Z/Ctrl+Y).
- Edit Tools: three equal buttons per row, shortcuts and reasons in tooltips, label/value settings boxes.
- Settings `Labeled marker order` = per-scope summary + `Go to Labeling` + `Use file order`.

## v0.72.0 — 2026-11-21

- Labeling `Labeled` list follows the file's declared label order (Motive list order), not slot order.
- Missing extra-marker declaration (Skeleton slot ≤ 0, e.g. `RUArm_3`) shows under `Extra Markers`, not the marker set.
- `View → Settings… → Labeled marker order`: one name list for all files. Listed names come first in each group; others keep file order. ↑/↓/Top/✕, Add, `Add names from open files`, `Use file order`. Each click undoable.

## v0.71.0 — 2026-11-19

- Add WSL commands to check Windows and viewer options, test and build an isolated worker, and verify demo startup with a screenshot.

## v0.70.2 — 2026-11-18

- `--summary` and `--check` print results, help and capture captions in simple English. Refusal and save failure reasons stay in easy Korean. JSON keys and codes unchanged.

## v0.70.1 — 2026-11-18

- Release helper: reuse the worker's warm build folder, reserve offline from cached public tags, record and resume a killed check, `prepare --refresh` after review edits keeps the number, versions tagged on main no longer block later ones.
- Publisher: public filename tests keep matching the renamed sample names.

## v0.70.0 — 2026-11-18

- Set Comment type names, meanings and order in View → Settings (up to eight). Save works in review (`--only`) windows too; other open windows pick the list up within a second. One undo step per save.
- `--list-comment-types [--json]` prints the list, its file path and load status. Each type assignment keeps the meaning of that moment in the TAKM tail; `--list-comments` rows gain `type_meaning`.

## v0.69.8 — 2026-11-18

- Draw the skeleton lines stored in old takes (Motive build 40156, SKL 120:2039). 3D view, captures and screenshots use the same lines.

## v0.69.7 — 2026-11-18

- Comment types are now four: `File bad`, `Range OK`, `Range bad`, `File OK`. Older types stay as stored in files and the Comment command still takes them.

## v0.69.6 — 2026-11-18

- Fix two file-list tests that failed only in the public check. No change in the viewer window.

## v0.69.5 — 2026-11-18

- Use short English across the viewer window, including File, View, Help, Marker Info and the playback bar.
- Use easy Korean to explain blocked actions and failed saves.

## v0.69.4 — 2026-11-18

- Add a WSL release helper (`checks/release.py`): reserve a version, prepare, check, confirm pictures, archive, tag, publish, clean up. Done stages are skipped on rerun. Desktop shortcut update is a separate step.
- Compile the tests in the public configuration before tagging. Reuse a Windows public check when source, tree, checker and toolchain match.
- Public snapshot keeps the README Controls and Agent commands sections, `docs/cli-outputs.md` and `checks/compare_png.py`. Links to unpublished guides become plain words.

## v0.69.3 — 2026-11-18

- Tests for the Tracks wheel, Progress writes and QuickLabel edits wait for the real result. The Tracks wheel test failed about one run in seven under load.

## v0.69.2 — 2026-11-18

- The SSH Progress test takes a server alias, platform and Python command. It checks the test folder before it connects.

## v0.69.1 — 2026-11-18

- QuickLabel advances after a same-label click with points in scope. Undo restores the armed row. Both Label Marker menus keep the armed row.

## v0.69.0 — 2026-11-18

- Comment types are now seven: `Jitter`, `Jump`, `Visual check`, `File bad`, `Agree`, `No problem`, `Keep this only`. Pick a Comment, then click a type above the COMMENTS table. One click, saved at once.
- Type buttons after a new Comment wrap to two rows on a narrow view. Old types (`Needs visual check`, `Marker swap`) stay as stored and the Comment command still takes them.

## v0.68.0 — 2026-11-18

- Use brackets for the green working range and V and B for the yellow edit range. Shift+brackets reset the working range.

## v0.67.0 — 2026-11-18

- Show six saved take states as leading letters in OPEN EDITORS, WORKSPACE and SSH. Click a TAKM mark to save Progress. Undo and redo restore the saved value.

## v0.66.2 — 2026-11-18

- GRAPH right-drag scales prepared curves as the value axis moves. Build exact curves once at the final scale after release.

## v0.66.1 — 2026-11-18

- Fix QuickLabel, Label Marker and Unlabel on verified recovered marker records. Preserve original record bytes and exact undo. Apply the same verified records to Remove Marker, Fill Gaps and Smooth.

## v0.66.0 — 2026-11-18

- Remove Merge Keys Up and Down from Tracks. Keep row selection, range drag and Zoom Fit.

## v0.65.1 — 2026-11-18

- One reference for agent commands: syntax in the viewer README "Agent commands", outputs in `docs/cli-outputs.md`. Other guides link to them.
- `--help` lists every option the parsers take. A unit test fails when help, README and the outputs table drift apart.

## v0.65.0 — 2026-11-18

- Open named review tabs with `--only --tab` or `--only --from tabs.json`. One to four files per tab, 30 distinct files in all.
- `--list-windows --wait <pid> [--timeout s]` waits until every startup file is read. Exit 0 ready, 1 failed or timed out, 2 no such window.

## v0.64.0 — 2026-11-18

- `--check` takes the capture picture options: `--size`, `--fit`, `--trail`, `--no-names`, `--no-sheet`, `--ui`.
- `--summary --xyz A,B [--frames a:b|n,m]` prints stored marker positions. Up to 8 names and 500 frames. Coordinate unit unverified.
- Several files per call for `--list-comments` (also `--dir`, `--by`), `--verify-takm` (`--source-dir`) and `--add-comments` (file-to-rows JSON, all files checked before the first write).
- JSON objects carry `producer` and `schema`. `--envelope` wraps array outputs. Shapes → `docs/cli-outputs.md`.

## v0.63.0 — 2026-11-18

- Screenshot. Accept WSL and Windows output paths and `--size WxH`. Read the PNG back and print both paths. Add `--crop`, `--crop-panel`, `--scale`, `--crop-only` and `--regions`. Capture exits 1 on a missing or bad picture.
- Add `checks/compare_png.py`: changed pixel count, bounds, footer or rectangle masks, diff PNG.

## v0.62.3 — 2026-11-18

- Take a click or drag in a graph from the first frame its box shows. Curves still loading → the click still moves the frame. Before, that click was lost.
- Tests wait for the finished graph paint, published marker edit or ended TAKM job. No fixed frame counts or short sleep budgets. SSH fake stream signals progress and close.

## v0.62.2 — 2026-11-18

- Call the help window `Controls`. Use short English for headings, shortcuts, and tips. Open it from `도움말 → 조작키`.

## v0.62.0 — 2026-11-18

- Raise the viewer-wide limit from 12 to 30 distinct sources across tabs. Count overlays and pending reads. Repeated views share one source count.
- Keep four 3D views per tab. Refuse source 31 before reading. Count displayed and pending sources on reopen.
- Show the cap in help and drag feedback. Retain up to 30 models in `--bench-load`. Capture grouped files and tab wheel positions with one headless option.

## v0.61.0 — 2026-11-18

- Scroll the top layout tabs with the mouse wheel, sideways touchpad or Shift+wheel. Wheel down reveals later tabs. Keep the selected tab and active rename draft.

## v0.60.3 — 2026-11-18

- Keep the `조작키` title and close button visible at small sizes and higher display scales. Wrap both columns and scroll grouped controls.
- Refresh selection, playback, marker editing, GRAPH and Comment instructions. Use the labels shown in the viewer. Capture either end of help at a chosen size and scale.

## v0.60.2 — 2026-11-18

- Drag across Tracks rows to pick the yellow edit range. Keep selected rows and frame. Click still selects a row.

## v0.60.1 — 2026-11-18

- Use short English for new UI text from v0.50.0–v0.59.0. Covers label edits, Marker Info, camera and measurement controls, Tracks, graph tools, and playback range.

## v0.60.0 — 2026-11-18

- **One-command check:** `--check <trusted file> [<file2> … up to 4] --out <dir> [--roles copy,agent,raw] [--frames <spec>|auto[:N]] [--views …] [--select A,B] [--top N] [--no-pictures]`. Per file: `--summary` facts + the normal headless capture set (same frames, views, selection for every file) under `<out>/<role>_<stem>/`; all facts in `<out>/check.json`; short Korean text on stdout. No window, no settings.
- **Comparison against the first file:** marker-set markers paired by structure (same skeleton template, same slot; never by name) → frames present in one file only, distance max with frame, mean, counts above 1 mm / 20 mm, top N. Second block pairs the same stored trajectories by UID and flags name/parent/slot changes. Different template → slot block skipped with reason.
- **Frames:** default `auto:12` picks gap edges, largest slot distances, presence-change stretches, then even controls; reasons recorded.
- **Completeness:** every expected PNG, `sheet.png`, empty capture notes, source size/mtime checked; anything missing → listed, exit 1. Differences are not failures (exit 0). `--out` must be new or empty; refuses input/ and .tak/.takm paths.
- `checks/check_compare.py` re-derives the comparison numbers independently.

## v0.59.0 — 2026-11-18

- GRAPH. Right-drag to zoom a lane’s values. `Auto Extents` resets the scale. `Zoom Fit` or `F` fits the yellow range. `Shift+F` fits the whole take.
- Add `Combined` for X/Y/Z on one scale and `Lock Selection` to pin the marker set while inspecting other markers.

## v0.58.0 — 2026-11-18

- Add per-view green playback bounds. Drag or type endpoints. Reset with `전체 구간` or Shift+either bracket. Keep yellow edit range and plain brackets.
- Add Reverse beside Play. Both directions loop inside working bounds at selected speed. Ctrl+Z / Ctrl+Y restores bounds and direction.

## v0.57.0 — 2026-11-18

- GRAPH Tracks adds Merge Keys Up and Down. Move points between two selected rows in the edit range or whole take. Any shared frame blocks the move and shows count plus first frame. One undo restores both rows.

## v0.56.0 — 2026-11-18

- GRAPH adds saved Channels / Tracks layouts. Tracks shows marker presence and gaps, links row picks to 3D and Labeling, and shares time controls and undo.

## v0.55.0 — 2026-11-18

- Show saved take progress in local WORKSPACE, OPEN EDITORS and the bottom status. Read visible local rows in the background and give file opening priority.

## v0.54.0 — 2026-11-18

- 3D Follow Selected (G), per view. Seven direction choices in 보기, including six orthographic views.
- Selected trails up to eight. L off hides 3D marker names except pointer hover. Existing command capture output preserved.

## v0.53.0 — 2026-11-18

- Add 3D Shift+click and visible-marker Ctrl+A. Keep click order and restore selection with undo/redo.
- Show distance for two picks and angle at the second of three. Add saved `보기 → 마커 거리·각도` switch.

## v0.52.0 — 2026-11-18

- Labeling adds a saved 3D selection link, three increment choices, and row-menu Label Marker. Named and Unlabeled lists show point coverage across the take.

## v0.51.0 — 2026-11-18

- 3D right-click menu shows selection count and current marker coordinates. Assign or clear labels from the same menu. Keep the armed QuickLabel target. One undo per edit.

## v0.50.0 — 2026-11-18

- QuickLabel reassigns named and Unlabeled points. Preserve old samples in a new Unlabeled track on overlapping frames. One undo per click. Status shows both frame counts.

## v0.41.0 — 2026-11-18

- **TAKM verification:** `--verify-takm <file.takm> [--source <file.tak>] [out.json]` proves a TAKM against its source TAK: source size/SHA-256, every retained stream byte-equal at its original stream index (never by name), the one dropped camera record by index/size/SHA-256, fixed seal and table. Verdict `identical` / `edited` (lists `changed_streams`; only marker streams an edited save may replace) / `no_source` / `failed`. Comment tail health reported separately. `source_unchanged` from before/after size + mtime.
- **Convert and verify:** `--to-takm … --verify` appends the verdict per file; exit 1 if any fails; failed output kept for inspection.
- **Memory:** positional reads with bounded buffers; 128 MB take verified in 1.4 s at about 11 MiB peak.
- Old per-task verifier scripts and the Python fallback converter are no longer needed: conversion passes from WSL and Windows sources to WSL and Windows folders.

## v0.40.0 — 2026-11-18

- **Take summary:** `--summary <file> [<file2> …] [--markers A,B] [--frames a:b] [--top N] [--json [out.json]]` prints a short Korean text (or JSON) per TAK/TAKM: Progress, frame range/rate/duration, marker counts by structural kind, marker-set coverage (min/median present, frames with all present, missing cells), markers with gaps (count, total, longest with range), devices, and for TAKM seal + live Comment count + source name. No window.
- **Denominator:** marker-set count = template trajectories recorded in that file (raw may hold fewer than the set size).
- **Check:** `checks/check_summary.py` re-derives the same numbers from `--dump` JSON.
- **Speed:** 122 MiB take ≈ 0.2 s from WSL path, ≈ 0.1 s Windows-local (marker-first read, analog payload skipped).
- `tak_core::summary::read_summary` = reusable per-file facts. Usage text of all commands now joined in one place (`main.rs::usage`).

## v0.39.0 — 2026-11-18

- **Show named files only:** `--only [--frame N] [--select A,B] [--comments] [--pick-comment K] <file> …` opens a window with exactly the 1–4 named files in one fresh tab. Saved panels/options still apply; saved views are not restored. That window never writes settings, so the user's saved views and layout stay as they were. Prints its PID.
- **Window list:** `--list-windows` prints live viewer windows as JSON (PID, Windows session, interactive desktop or not, version, `only`, files per tab/view). No window, no cleanup of stale locks.
- **Session 0:** no desktop → exit 2 with a plain Korean reason before any window is made.
- **Isolated runs:** `TAK_VIEWER_DATA_DIR` moves settings + window registry for one process (tests, agent checks).
- Replaces agent-side regex edits of `app.ron` and PowerShell title checks.

## v0.38.0 — 2026-11-18

- **Comment commands:** `--add-comments <file.takm> --from rows.json` adds a validated batch to existing TAKM, `--list-comments` prints live Comments as JSON. No window, no settings. Shares window path lock, ID ledger and appender; fixed part SHA-256 checked before/after.
- **Safe repeat:** Row equal to a live Comment skipped by default (`--allow-duplicates` overrides). `--dry-run` validates and plans, writes nothing. Any bad row → nothing written, every bad row reported.
- **Writer mark:** Command-written events carry operation ID prefix `agent-`; list shows `by`. Readers can keep agent notes out of person intervals.
- **Help:** Bare `--help` / `-h` prints usage and exits instead of opening a window.
- **Limit:** Open window shows command-added Comments only after closing every view of that file and reopening.

## v0.37.0 — 2026-11-18

- Devices: drag-only placement, pointer ghost/grips, replace preview, chip swap/move, visible clear.
- Analog Fill grid: first 16 channels, smallest square through4×4. Per-view grid undo/redo; App preset save/delete undo.
- Settings Channel names: recorded device NodeName + channel index, all matching files; Enter/blur commit, Reset, undo. Legacy saved layouts still load.
- Steady typed filter fields/status slots; one-line toolbar, overflow, floating Save/Cancel popover.
- Keep unchanged cell graph state; auto fold at620 px until manual toggle; plate hover current/max-|Fz|.
- Limit graph mesh publication per frame; avoid redundant mesh culling and idle grid allocations. Screenshot waits for pending meshes.
- Windows core237/viewer738 tests pass;2 existing ignored. Release build pass. Worker 3D and renamed-grid comparison pixels equal main; release integration differs only by version footer58 pixels. Finite33/122 MB signal f32 bits and null positions equal main. Original input status clean.
- User approved release with recorded quiet Filter-OFF frame16.426 ms (122 MB m8, outside Devices); main same gate max19.843 ms. Official quiet Filter ON ≤20 ms everywhere; branch ON max15.337 ms. Strict16 ms target still missed: branch1/48 runs, main2/48. All loaded and earlier failures retained; no unconditional16 ms claim.

## v0.36.0 — 2026-11-17

- Devices에 최대 4×4 그래프 칸과 접을 수 있는 장치·채널 목록을 넣었어요. 항목을 끌거나 고른 뒤 칸을 눌러 배치해요.
- 장치마다 순서가 자유로운 필터를 같은 장치의 모든 칸과 3D 그래프에 적용해요. 필터는 표시만 바꾸며 원본 값은 그대로예요.
- 배치에 이름을 붙여 저장·불러오기·삭제해요. 없는 장치·채널은 Not in this file로 보여요.
- 힘판 행의 3D로 뜬 힘판 그래프를 켜고 꺼요. 예전 Fz 숫자 표는 그래프 칸으로 바꿨어요.
- 표본을 정확하게 공유하고 마커 곡선·mesh·프레임 복사를 뒤 스레드에서 준비해 4화면의 순간 지연을 줄였어요. 최종 48회 모두 16 ms 안, 4화면 필터 ON 최대 로컬 15.67 ms·WSL 12.09 ms였어요.

## v0.35.0 — 2026-11-17

- **SSH 폴더 보관:** WORKSPACE에 서버 폴더를 넣고 이름을 고치거나 뺄 수 있어요. 로컬 폴더와 합쳐 10개까지예요. 다시 켜면 접힌 `not connected` 상태이고, 펼치거나 ↻를 누를 때 연결해요. 원격 목록은 ↻로 새로 읽어요.
- **서버 파일 편집:** Comment와 Labeling을 쓰고, 같은 편집 경로인 Unlabel·Delete·Fill·Smooth도 쓸 수 있어요. 원격 TAK의 Comment와 마커 편집은 Ctrl+S로 옆 `.takm`에 저장하며 원본 TAK는 그대로예요. 원격 TAKM의 Comment는 꼬리에 저장해요.
- **저장 확인:** 서버가 원본을 읽고 편집된 마커와 Comment만 받아 저장해요. 파일이 바뀌었으면 거부하고, 변환 대상이 이미 있으면 덮어쓰지 않고 열어요. 임시 파일의 내용과 SHA-256을 확인한 뒤 교체해요. 편집·되돌리기·미저장 파일 닫기 확인은 함께 작동해요.

## v0.34.0 — 2026-11-17

- **바탕화면에서 끌어 놓기:** `.tak`·`.takm`을 3D 화면 위로 끌면 EXPLORER에서 끌 때와 같은 파란 영역이 보여요. 가장자리(왼쪽·오른쪽·위·아래)에 놓으면 그쪽에 새 화면, 가운데는 그 화면의 파일 바꾸기, 맨 위 탭 줄은 새 탭이에요. 영역 안에 `Open to the right` 같은 짧은 글이 나와요.
- **여러 파일:** 2~4개를 가장자리에 놓으면 그쪽을 같은 크기로 나눠 열어요. 이미 파일이 있는 화면 가운데에 여러 개를 놓으면 아무것도 바꾸지 않고 안내만 해요.
- **제한:** 한 탭 화면 4개 · 전체 다른 파일 12개를 넘는 영역은 흐리게 `max 4 views` / `max 12 files`로 보이고 거절해요. 놓기 한 번 = 되돌리기 한 번(Ctrl+Z).
- **확인할 것:** 실제 Windows 탐색기에서 끌어 놓기와 여러 모니터 배율은 사용자가 직접 확인해 주세요.

## v0.33.0 — 2026-11-17

- **장치별 필터:** 장치의 모든 채널에 같은 처리 목록을 써요. 처음은 원신호이고, `+ Add`로 평균 빼기·저역/고역/대역 통과·대역 저지·정류·이동 RMS를 넣고 ↑ ↓ ×로 순서와 구성을 바꿔요. 화면 글은 영어이며 숫자를 고치면 바로 계산해요.
- **전체 샘플로 계산:** 근전도 등 아날로그는 파일에 기록된 실제 샘플률로 처리한 다음 그래프용으로 줄여요. 원신호의 프레임 안 최소·최대도 보여요. 힘판은 프레임 평균을 써요. 차수 1–8과 앞뒤 두 번 또는 단방향 처리를 고를 수 있어요.
- **그래프만 바꾸기:** 파일 값·저장·마커 편집은 그대로예요. 계산은 뒤에서 하고 이전 곡선을 보관해요. 같은 파일·장치의 화면들은 설정을 공유하며 앱을 다시 켜면 빈 목록으로 시작해요. 자세한 규칙은 [필터 명세](docs/device-filter.md)에 있어요.

## v0.32.12 — 2026-11-17

- **탭 가운데 버튼 닫기:** 현재 탭과 다른 탭을 가운데 버튼으로 닫아요. 탭 안의 화면을 함께 닫고, 마지막 미저장 파일일 때만 저장을 물어요. 한 번의 되돌리기나 Ctrl+Shift+T로 다시 열어요.
- **탭 연속 이동:** Ctrl+Tab·Ctrl+Shift+Tab·Ctrl+PageUp/Down을 누를 때마다 탭이 이동해요. Ctrl+Tab이 메뉴로 키 초점을 옮겨 다음 이동을 막던 문제를 고쳤어요.
- **목록과 글 입력:** 목록에 초점이 있어도 탭을 옮길 수 있어요. Delete·Ctrl+A는 마지막에 누른 목록에서 처리하고, 이름·검색·숫자·댓글 입력 중에는 글 입력이 먼저예요.

## v0.32.11 — 2026-11-17

- **댓글 여러 개:** Ctrl·Shift·Ctrl+A로 여러 줄을 고르고 Delete로 함께 지워요. Ctrl+Z 한 번으로 댓글과 선택을 되돌려요. 마커와 그래프 강조는 대표 댓글 하나를 따라가요.
- **열린 화면 함께 닫기:** OPEN EDITORS에서 모든 탭의 줄을 골라 Delete로 닫아요. 얹은 파일만 내릴 수도 있어요. 마지막 미저장 파일의 저장 확인을 모두 마친 뒤 닫고, 취소하면 아무것도 닫거나 버리지 않아요. 한 번의 Ctrl+Z나 Ctrl+Shift+T로 묶음을 복원해요.
- **묶음 다시 열기:** 기본 파일과 얹은 파일이 모두 복원될 준비가 됐는지 먼저 확인해요. 읽기나 실패·대기 작업 때문에 준비되지 않았다면 아무 화면도 복원하지 않고 묶음과 기록을 보관해요. 준비된 뒤 다시 시도하면 한 번에 복원해요.
- **숨긴 마커도 선택:** 마커 목록의 Shift 범위와 Ctrl+A는 검색·접힘으로 숨긴 이름도 포함해요. 두 목록의 기준 줄은 따로 기억하고, Shift로 고른 끝 마커가 Pattern 대상이에요.
- **Delete 작동 위치:** 마지막에 누른 영역만 키를 받아요. 다른 패널이나 위쪽 탭 줄의 Delete가 마커 점을 지우지 않아요.

## v0.32.10 — 2026-11-17

- **첫 마커 편집:** 근전도 그래프를 열지 않았다면 첫 편집 준비·마커 생성 확인·원본 변경 검사에서도 근전도와 나머지 아날로그 표본을 건너뛰어요.
- **저장 보존:** 신호는 저장할 때 원본에서 작은 덩어리로 그대로 복사하고 내용이 같은지 확인해요. 저장 복사에 필요한 읽기는 “접근 전 0바이트”와 따로 세어요.
- **같은 파일 함께 보기:** 같은 파일의 화면과 탭은 읽기 상태를 공유해요. 숨긴 탭이나 다시 연 화면만으로 근전도 읽기를 새로 시작하지 않아요.
- **마커 준비 계산:** 마커와 장치 설명을 되풀이해 해석하던 일을 줄였어요. 여러 파일을 열어도 읽기·계산을 돕는 작업 수가 끝없이 늘지 않게 했어요.
- **첫 그래프 표시:** 새 그래프의 선 전체를 먼저 보여 주고, 이후에는 화면 한 장을 그릴 때 한 줄씩 다시 쓸 그림으로 보관해요. 화면 밖 크기 계산에서는 그림을 만들지 않고, 변하지 않는 눈금과 글자 그림도 다시 써요. 선 모양과 색은 유지해요.

## v0.32.9 — 2026-11-17

- **재생 부담 줄이기:** 모양이 같은 그래프 실선도 한 번 만든 도형을 다시 써요. 선 모양과 점 수는 유지해요.
- **탭과 3D 화면:** 탭마다 최대 네 개의 3D 화면을 따로 배치해요. `+` 또는 Ctrl+T로 탭을 만들고, F2나 탭 오른쪽 클릭으로 이름을 바꿔요.
- **같은 파일 함께 보기:** 같은 파일을 여러 화면과 탭에 열어도 편집 내용, Comment, 저장 상태를 함께 써요. 서로 다른 파일은 모두 합쳐 12개까지 열어요.
- **닫기와 다시 열기:** 탭의 ×는 탭 전체를, Ctrl+W는 고른 3D 화면을 닫아요. Ctrl+Shift+T는 최근 닫은 화면이나 탭을 다시 열고, Ctrl+Z와 Ctrl+Y로 탭 작업을 되돌리고 다시 할 수 있어요.

## v0.32.8 — 2026-11-16

- **근전도 읽기:** 파일을 열면 마커와 힘판을 먼저 읽어요. 근전도와 다른 아날로그 값은 장치 패널에서 해당 장치나 그래프를 열 때 읽고, 그동안 `Loading EMG…`가 보여요.
- **구분하기 어려운 파일:** 장치의 고유번호와 종류로 힘판을 확인해요. 파일 구조가 불확실하면 이전처럼 아날로그를 함께 읽어요.
- **편집과 저장:** 근전도를 그래프로 열지 않아도 저장할 때 원본 신호를 보존해요. 첫 마커 편집 준비에서는 원본 변경 검사를 위해 신호의 원본 바이트를 읽지만 그래프용 값으로 풀지는 않아요.

## v0.32.7 — 2026-11-16

- **마지막 화면 닫기:** Ctrl+W, 3D 이름표·탭의 ✕, OPEN EDITORS의 ×로 마지막 3D 화면도 닫아요. 저장하지 않은 편집은 먼저 저장 · 버리기 · 취소를 물어요.
- **빈 화면:** 3D 화면을 모두 닫으면 가운데는 격자·축·재생 막대가 없는 어두운 빈 공간이 돼요. 이 상태로 껐다 켜도 비어 있고, 파일을 열면 처음 배치로 다시 보여요.
- **되돌리기:** Ctrl+Z로 닫기 전 파일과 배치·프레임·시점·마커 선택·구간·얹은 파일을 되살리고 Ctrl+Y로 다시 닫아요. 버리기를 고른 편집 내용은 돌아오지 않아요.

## v0.32.6 — 2026-11-16

- **그래프 구간 선택:** GRAPH 패널에서 클릭하면 프레임을 옮기고 끌면 구간을 선택해요. 그래프와 재생 막대에 같은 구간이 보이고 Ctrl+Z 한 번으로 되돌려요. 3D 위 그래프는 기존처럼 끌어서 프레임을 옮겨요.
- **3D 화면 닫기:** Ctrl+W로 고른 3D 화면을 닫아요. 저장 확인과 Ctrl+Z 되돌리기는 이름표의 닫기 버튼과 같아요.

## v0.32.5 — 2026-11-16

- **목록 통합:** `Labeling` 한 패널에서 이름 붙이기와 마커 목록을 함께 써요. 검색, `Labeled N/M` 개수, 묶음 접기, 안내와 두 열 표시도 함께 있어요. 폭이 좁으면 한 열로 보여요.
- **예전 배치:** 따로 있던 `LABELS` 패널은 사라지고 `Labeling`으로 합쳐져요. 마커 고르기와 묶음 접기는 Ctrl+Z / Ctrl+Y로 되돌리고 다시 할 수 있어요.

## v0.32.4 — 2026-11-16

- **마커 지우기:** 마커를 고르고 Delete를 누르면 선택 구간의 점이 지워져요. 구간을 고르지 않았다면 현재 프레임의 점만 지워져요. 여러 마커를 함께 지우고 Ctrl+Z로 되돌릴 수 있어요.
- **오른쪽 클릭:** 3D 점과 마커 목록의 `Remove Marker`도 같은 일을 해요. 댓글을 고르거나 댓글 탭에서 작업할 때는 Delete가 마커를 지우지 않아요.

## v0.32.3 — 2026-11-16

- **Pattern Based:** 기준 마커 2개를 먼저 고르고 채울 마커를 마지막에 고르면 빈 구간을 채울 수 있어요. 두 기준점 사이의 비틀림은 빈 구간 앞뒤를 이용해 추정해요.
- **Smooth:** 주파수의 처음 값은 6 Hz이며 입력한 값을 계산에도 그대로 써요.

## v0.32.2 — 2026-11-16

- 빈 경로 칸에서 Enter를 누르면 Windows는 `C:\` · `E:\` 같은 드라이브 목록, Linux·macOS는 `/`를 보여요. Windows 빈 칸에는 `맨 위 · 드라이브 목록`이 흐리게 보여요.
- 드라이브 줄을 누르면 그 안으로 가요. 드라이브 맨 위에서 `↑`를 누르면 목록으로 돌아오고, 서버 맨 위에서 `↑`를 눌러도 그 자리에 있어요.
- 처음 연결은 지금처럼 홈 폴더부터예요. 빈 경로는 폴더 목록에만 쓰고, 파일 열기는 계속 경로가 있어야 해요. agent의 `--ssh-list … --ssh-path ""`도 같아요.

## v0.32.1 — 2026-11-16

- **Pattern Based:** 기준 마커를 먼저 고르고 채울 마커를 마지막에 고르면 `Fill Target`에 그 이름이 보여요. `Fill Selected`, `Fill All`, Shift+C가 같은 대상을 써요.
- **되돌리기:** 채우기는 Ctrl+Z 한 번으로 되돌리고, 고른 마커와 선택 순서는 그대로 유지해요.

## v0.32.0 — 2026-11-16

- **이름 붙이기 · 떼기:** `QuickLabel Mode`에서 이름을 고른 뒤 3D의 이름 없는 점을 누르면 이름을 붙여요. 성공하면 다음 이름을 고르며 자동 이동을 끌 수도 있어요. `Unlabel`은 고른 마커의 이름을 떼요. 선택 구간이 있으면 그 구간에, 없으면 전체 구간에 앞 · 뒤 방향 설정을 적용해요.
- **편집 도구:** `Fill Gaps`에서 `Cubic` 또는 `Pattern Based`로 빈 구간을 채우고, `Smooth`로 움직임을 부드럽게 해요. 버튼을 누르면 바로 실행하며 Ctrl+Z로 되돌려요. 처음 값은 빈 구간 최대 75프레임, 주파수 6 Hz이고 바꿀 수 있어요. 입력한 Hz를 계산에도 그대로 써요.
- **표시 · 선택:** 현재 프레임에 점이 없는 마커 이름은 빨간색으로 보여요. Z / Shift+Z는 고른 모든 마커의 다음 / 이전 빈 구간을 찾고, F는 고른 마커 모두에 화면을 맞춰요. 그래프 끌기는 프레임 이동이에요.
- **단축키:** D는 모드 전환, Q는 선택 도구, S / A는 다음 / 이전 이름, Shift+D는 이름 떼기예요. C / Shift+C는 Cubic / Pattern 채우기, X / Shift+X / Ctrl+Alt+X는 선택 마커 구간 / 전체 마커 구간 / 전체 마커 전 구간을 부드럽게 해요.
- **단축키 계속:** V / B는 구간 시작 / 끝, Shift+B는 구간 지우기, Shift+V는 전체 구간이에요. `[` / `]`도 시작 / 끝으로 쓸 수 있어요. F / Shift+F는 선택 / 전체 맞춤, L은 마커 이름, Space는 재생 / 정지예요. Ctrl+Z 또는 Ctrl+Alt+Z로 되돌리고 Ctrl+Y로 다시 해요. Ctrl+Shift+Z는 동작하지 않아요.
- **저장:** Ctrl+S는 편집을 `.takm`에 저장해요. 처음 TAK를 열었다면 별도의 `.takm`을 만들고 원본 TAK는 그대로 둬요. 저장하지 않은 파일에는 `*`가 붙고 닫기 · 교체 · 종료 전에 `Save` / `Discard` / `Cancel`을 물어요. Windows에서 정상 파일도 변경된 것으로 잘못 판단해 저장하지 못하던 문제를 고쳤어요.
- **Comment 안전성:** 여러 창에서 새 번호를 따로 예약하고, 저장 실패 뒤 다시 시도할 수 있어요. 중간에 끊긴 저장을 재시도해도 같은 주석을 중복하지 않고, 다른 창에서 먼저 바꾼 주석은 다시 불러와요. 저장이 오래 걸려도 닫기 화면에서 버리거나 취소할 수 있어요. 버리기 전에 이미 시작한 디스크 기록은 끝날 수 있어요.
- **알아 둘 것:** 원격 파일은 읽기만 해요. 서로 다른 경로의 하드 링크나 다른 Windows 계정, Windows와 WSL, 잠금을 따르지 않는 프로그램 사이의 동시 쓰기는 보장하지 않아요. 예전 파일에 이미 같은 Comment 번호가 여러 개 있으면 그 번호의 수정 · 삭제를 막아요. Motive 호환성, Motive와 계산 결과가 같은지, 좌표의 실제 단위는 확인하지 않았어요.

## v0.31.0 — 2026-11-15

- SSH config의 별칭마다 연결·취소·끊기, 연결 뒤 경로 이동·위 폴더·다시 읽기와 폴더 목록이 있어요. 서버 종류는 연결 전 오른쪽 메뉴에서 골라요.
- 마커부터 받아 3D·재생·LABELS를 쓰고, 포스플레이트·EMG는 뒤에서 받아요. Esc로 취소할 수 있고, 연결이 끊겨도 받은 마커는 계속 보여요.
- 원격 파일은 메모리에서 읽기만 해요. 기존 TAKM Comment는 보고, 달기·고치기·지우기·변환 저장은 못 해요. 원격 파일은 다음 실행 때 자동으로 다시 열지 않아요.
- 클릭은 지금 화면, Ctrl+클릭은 옆 화면이고 열기·닫기는 Ctrl+Z / Ctrl+Y를 따라요. 원격 겹쳐 보기·파일 끌기·메뉴 캡처 저장은 이유를 알려 거부해요.
- 서버 Python은 프로그램과 인수를 함께 적는 명령이에요. Windows 서버는 `py -3` → `C:\Python313\python.exe` → `python` 순서로 저절로 찾고, 도우미가 답한 명령만 서버마다 기억해요. 서버 줄 오른쪽 클릭 `Python 명령…`에서 고치고, 비우면 다시 저절로 찾아요.

## v0.30.1

- 독립 저장소에서도 기본 캡처 경로를 찾도록 했어요. 저장소를 찾지 못하면 시스템 임시 폴더에 저장해요.
- 공개 소스용 사용법과 파일 형식 문서를 정리했어요.

## v0.30.0

- LABELS 목록을 공간에 따라 한 열 또는 두 열로 보여줘요.
- TAK · TAKM 읽기, 마커와 그래프 보기, TAKM 주석과 캡처 기능을 포함해요.
