# Open a window for the user

Use one command. It opens every tab ready to judge. No `--send` calls are needed after it.

## When

- Open a window only when the user asks to see something.
- One window. One tab per thing to judge. Only the few things worth judging.
- Never use a window you did not open. The user's own windows and saved settings stay as they are.
- Put what you found in your message. Add no Comments to the file.

## Open

Write `tabs.json`. Paths start at its folder.

```json
[
  {
    "name": "Left knee missing",
    "files": ["walk_edited.takm"],
    "overlays": ["walk_raw.takm"],
    "span": "600-640",
    "select": "LKNE"
  },
  {
    "name": "Left foot missing",
    "files": ["walk2_edited.takm"],
    "overlays": ["walk2_raw.takm"],
    "span": "1200-1250",
    "select": "LTOE,LHEE"
  }
]
```

```text
tak_viewer --only --from tabs.json
tak_viewer --only --span 600-640 --select LKNE walk_edited.takm --overlay walk_raw.takm
```

The second line is the same for one tab. The command keeps running while the window is open, so start it in the background. Its first output line is the window number (PID).

- `span`: the frames to judge, first and last. Every tab needs it. Use `all` only when the whole take is really the subject. `all` changes nothing in the view.
- `select`: the markers to judge. The camera moves close to them and the markers joined to them.
- `frame`: only when one frame matters more than the middle of the span.
- Edited copy = file. Raw recording = overlay. The user then sees both in one view.

A span tab opens paused in the middle, at half speed. Names, trails, body and measurements are off. Sticks are on. These switches belong to the whole window, so one span tab also sets them for the `all` tabs beside it. The camera does not follow.

## Check before you tell the user

```text
tak_viewer --list-windows --wait 1234 --timeout 120
```

Exit 0 = every file is open. Exit 1 = read `error` in the output. A span outside the take ends here too: that tab shows the whole take. Close your window, correct the span and open it again.

Then look at every tab. `--tab` goes to it and prints its state. Use a new ID and a new picture name each time.

```text
tak_viewer --send 1234 --tab 1
tak_viewer --send 1234 --id tab-1 --picture tab1.png
tak_viewer --send 1234 --lookup tab-1
```

Compare `frame`, `range`, `working_range` and `selected` with your list. Open each picture. Can you see the thing you want judged? Go back to tab 1 at the end.

## Tell the user

- What to judge in each tab, as one question.
- Yellow = the frames to judge. Yellow also limits edits: fill, smooth and delete work only there.
- Green = the frames that play, 100 more on each side. Green is also the first choice of the C3D export window.
- Marker rings and sticks: overlay 2 is white, overlay 3 is red.

The user wants marker names? `tak_viewer --send 1234 --set names=on`
