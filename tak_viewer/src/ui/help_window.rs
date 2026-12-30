use eframe::egui::{self, vec2, Align, Label, Layout, Rect, RichText};

use super::theme;

const DEFAULT_BODY: [f32; 2] = [610.0, 540.0];
const KEY_WIDTH: f32 = 154.0;
const COLUMN_GAP: f32 = 12.0;
const OVERLAY_INPUT: &str = "Right-click a file in EXPLORER";

pub(crate) fn show(ctx: &egui::Context, open: &mut bool, workspace: Rect) -> Option<egui::Response> {
    let bounds = workspace.shrink(8.0);
    let style = ctx.style();
    let frame = egui::Frame::window(&style);
    let title_height = egui::TextStyle::Heading.resolve(&style).size + frame.inner_margin.sum().y;
    // Leave room for the frame and pixel rounding outside the scrollable body.
    let chrome = frame.total_margin().sum() + vec2(2.0, title_height + 2.0);
    let max_body = (bounds.size() - chrome).max(egui::Vec2::ZERO);
    let body = egui::Vec2::from(DEFAULT_BODY).min(max_body);

    egui::Window::new("Controls")
        .open(open)
        .collapsible(false)
        .default_pos(bounds.center() - 0.5 * (body + chrome))
        .default_size(body)
        .min_size(vec2(320.0, 144.0).min(max_body))
        .max_size(max_body)
        .constrain_to(bounds)
        .show(ctx, |ui| {
            ui.spacing_mut().scroll = egui::style::ScrollStyle {
                foreground_color: true,
                ..egui::style::ScrollStyle::solid()
            };
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, draw_sections);
        })
        .map(|window| window.response)
}

fn draw_sections(ui: &mut egui::Ui) {
    let width = ui.available_width();
    let key_width = KEY_WIDTH.min(width * 0.34);
    let description_width = (width - key_width - COLUMN_GAP).max(0.0);
    ui.spacing_mut().item_spacing.x = COLUMN_GAP;
    for (index, (title, rows)) in SECTIONS.iter().enumerate() {
        if index > 0 {
            ui.add_space(10.0);
            ui.separator();
        }
        ui.label(RichText::new(*title).strong().color(theme::ACCENT));
        ui.add_space(3.0);
        for &(input, action) in *rows {
            let description = if input == OVERLAY_INPUT {
                RichText::new(format!(
                    "{action} Up to {} different files across all tabs.",
                    crate::model::views::MAX_OPEN_FILES
                ))
            } else {
                RichText::new(action)
            };
            ui.horizontal_top(|ui| {
                for (width, text) in [
                    (key_width, RichText::new(input).strong()),
                    (description_width, description),
                ] {
                    ui.allocate_ui_with_layout(vec2(width, 0.0), Layout::top_down(Align::Min), |ui| {
                        ui.set_width(width);
                        ui.add(Label::new(text).wrap());
                    });
                }
            });
        }
    }
}

type Rows = &'static [(&'static str, &'static str)];

const SECTIONS: &[(&str, Rows)] = &[
    ("Action Log", &[
        ("Watch / Recordings", "Play the newest recording / see the list above the bar."),
        ("× in the Recordings list", concat!("Delete a recording from the file. Undo in the row or ", command_key!(), "+Z brings it back.")),
        ("View → Record my actions", "Save actions inside the active TAKM. TAK and C3D convert first."),
    ]),
    ("3D View", &[
        (concat!("Left click / ", command_key!(), "+click / Shift+click"), "Pick one marker / add or remove it / add it to your picks."),
        ("Alt+click", "Look at one marker without adding a label."),
        (concat!(command_key!(), "+A"), "Pick all markers you can see in the last 3D view you clicked."),
        (concat!("Left drag / ", command_key!(), "+drag"), "Pick markers in a box / add them to your picks."),
        ("Right drag", "Turn the view around its center."),
        ("Middle drag / Wheel", "Move the view / zoom in or out."),
        ("Double-click or F / Shift+F", "Fit the view to your picks / fit all markers."),
        ("G / Follow Selected (G)", "Turn marker tracking on or off."),
        ("L / Marker Names (L)", "Show or hide names. Point at a marker to see its name at any time."),
        ("View Direction", "Pick Perspective, Front, Back, Left, Right, Top, or Bottom."),
        ("Distance / Angle", "Show or hide distance between two points or angle between three. Pick the corner point second."),
        ("Right-click a 3D marker", "See its position in Marker Info. Label a free point or unlabel named points."),
        ("Click a force plate / 3D in the graph list", "Open the plate graph over 3D. Click again to close it."),
        ("Settings → Force plates", "Show the plates, green light, arrows or numbers. Arrow size and Minimum force apply to every plate. Clear a box to use the value saved for each plate."),
    ]),
    ("Play and Move", &[
        ("Space / Reverse", "Play or stop / change play direction."),
        ("→ / ← / ↑ / ↓", "Forward 1 / back 1 / forward 10 / back 10 frames."),
        ("Home / End", "Go to the first / last frame."),
        ("Click or drag on the time ruler", "Go to that frame."),
        ("Drag or click the bar below the ruler", "Drag to pick a yellow edit range. Click an empty spot to clear it."),
        ("V / B", "Set the start / end of the yellow edit range to this frame."),
        ("[ / ]", "Set the start / end of the green working range to this frame."),
        ("Shift+B / Shift+V", "Clear the edit range / select the whole file."),
        ("Green handles / Working Range", "Drag the handles or change Start and End to set where to play."),
        ("Shift+[ / Shift+] / Reset", "Set the play range back to the whole file."),
        ("F / Shift+F over the playback bar", "Set the green working range to the yellow range / the whole file. Plain F with no yellow range does nothing."),
        ("Z / Shift+Z", "Go to the middle of the next / previous gap of your picks. Sets the yellow range to that gap."),
    ]),
    ("Tabs and Files", &[
        (concat!(command_key!(), "+O / ", command_key!(), "+Shift+O / ", command_key!(), "+L"), "Open a file / add a folder / open by path."),
        (concat!(command_key!(), "+T / ", command_key!(), "+Shift+T"), "Open an empty tab / reopen the last closed view or tab."),
        (concat!(command_key!(), "+Tab / ", command_key!(), "+PageDown"), "Go to the next tab."),
        (concat!(command_key!(), "+Shift+Tab / ", command_key!(), "+PageUp"), "Go to the previous tab."),
        ("Wheel over the top tab bar", "Scroll down for later tabs or up for earlier tabs. Shift+wheel and sideways scrolling work too."),
        ("F2", "Rename this tab. Enter saves. Esc cancels."),
        ("Ctrl+W", "Close this 3D view. If it is the last view, close the tab."),
        ("PageDown / PageUp", "Open the next / previous file in this folder."),
        (concat!("WORKSPACE click / ", command_key!(), "+Enter"), concat!("Open here / open beside this view. ", command_key!(), "+click and Shift+click pick files.")),
        (OVERLAY_INPUT, "Add an overlay to this view. Up to three files with the same frame count and rate. File 2 is white, file 3 is red. × removes that overlay."),
        ("1 / 2 / 3 or file tags", "Hide or show markers from that file."),
        (concat!(command_key!(), " or Shift + file tag"), "Pick 3D views to lay over the first pick. Right-click a picked tag to start. Esc clears picks."),
        ("Click a 3D view / Click × on its tab", "Make it the active view for keys and panels / close that view."),
        ("Pencil or right-click on a saved folder", "Change the name shown in EXPLORER."),
        ("Click a file's letter in EXPLORER", "Pick a saved state for a TAKM. The letter is on the left in OPEN EDITORS, WORKSPACE and SSH."),
    ]),
    ("Anatomy", &[
        (concat!("Click a muscle / ", command_key!(), "+click"), "Pick this muscle, click it again to clear / add or remove it. Esc clears."),
        ("Boxes in the list", "Add or remove the left or right side. A dash means only a part of the group. Click a name for both sides."),
        ("Joint Bars", "Use the arrow to set one scale for all views (starts at 800 degrees/s). Auto sets it per file. All eight bars share it. Missing bars disappear. Dashed lines mark the farther leg."),
        ("EMG Colors", "Each muscle uses a 0.1 s average. 100% is its highest clean average in this file."),
        ("Channels...", "Set muscle and side for everyone using the device or just this person."),
        ("Back muscle", "Color between the L4, T10 and C4 electrodes is an estimate."),
    ]),
    ("Graphs", &[
        ("Triangle at the top left of GRAPH", "Open the list. Click a marker, force plate or EMG name to add a graph. Click it again to close it."),
        ("Letters in the graph list", "Add a graph with one line. In the Selected row, show or hide that line."),
        ("Rows × columns button in GRAPH", "Pick rows and columns, Channels, Combined, Tracks, Force plates, EMG, or a saved layout."),
        ("Drag a name onto a graph / Drag a graph name", "Show it there / swap two graphs or move one to an empty place."),
        ("× / Enlarge icon beside a graph name", "Close it / fill GRAPH with it. Esc or the same icon goes back."),
        ("Filter or the blue badge", "Filter force plate or EMG curves. The file stays as it is."),
        ("Graph click / Left drag", "Go to a frame / pick a yellow edit range. Works in every graph, EMG too."),
        ("Graph wheel / Middle drag", "Zoom / move along time. In Tracks, do this on the time ruler."),
        ("Wheel over Tracks rows", "Scroll the marker list."),
        ("Left drag to the right of a Tracks name", "Drag sideways to pick a yellow edit range. Keep your picks and frame."),
        ("Graph right drag / Auto Extents", "Drag sideways to zoom time, up or down to zoom values / reset values."),
        ("F / Shift+F in a graph", "Click the graph first. Fit the edit range / the whole file, and play only there."),
        ("Zoom Fit / Lock Selection", "Fit the edit range / hold or free the marker picks in Selected and Combined."),
        ("Drag a graph tag or corner in 3D", "Drag the tag to move it or a corner to resize it. Double-click the tag to fold or open it."),
        ("3D graph click or drag / Wheel", "Go to a frame / zoom time."),
        ("Point at a graph in 3D", "Fold or open it. Send marker graphs to the Graph panel. Pick lines or close a plate graph."),
    ]),
    ("Edit Markers", &[
        (concat!("List ", command_key!(), "+click / Shift+click / ", command_key!(), "+A"), "Add or drop a row / pick rows in between as shown, down the left column, then the right / pick all."),
        (concat!(command_key!(), "+Shift+click in Tracks"), "Add the rows in between to your picks."),
        ("Q / D", "Switch QuickLabel on or off."),
        ("QuickLabel / Label Marker", "Pick a label and apply it to a point in 3D. If the label already has a point on that frame, the old point moves to Unlabeled."),
        ("S / A", "Go to the next / previous label."),
        ("Shift+D", "Remove labels from the markers you picked."),
        ("Delete", "Delete marker data in the yellow range or the whole take right away. Other panels can delete Comments or close files."),
        ("C / Shift+C", "Fill gaps using Cubic / Pattern Based."),
        (concat!(command_key!(), "+Shift+C"), "Model Based is unavailable."),
        ("Merge Up / Merge Down in Tracks", "Keep the upper / lower name. With one free row, Up keeps the name."),
        (concat!("X / Shift+X / ", command_key!(), "+Alt+X"), "Smooth your picks in the range / all markers in the range / all markers in the file."),
        ("Shift+R", "Reconstruct: replace all points and remove all names. Ctrl+Z brings them back."),
        (concat!(command_key!(), "+S"), "Save your edits."),
    ]),
    ("Comment", &[
        ("Tap M / Comment button", "Add a Comment to the picked range or this frame."),
        ("Hold M", "Move through frames while you hold it. Let go to add a Comment to that range."),
        ("Enter after adding", "Write the text of the new Comment. Enter saves. Esc leaves it empty."),
        ("Type button / T", "Click a type after adding or picking a Comment. Press T for the next type."),
        ("Click / right-click an orange block", "Go to the first frame of the Comment / delete it."),
        ("Click a COMMENTS row / Double-click #", "Pick the Comment and markers / go to its first frame."),
        ("Double-click a COMMENTS cell / Enter", "Edit frames, markers, or text / save. A click elsewhere saves too. Esc drops the edit. Open Type to see all choices and None."),
        ("Where Comments are saved", "Comments are saved in the .takm file."),
    ]),
    ("Other Controls", &[
        ("Esc", "Close the top menu or window, or leave a text box. With none open, clear your edit range, then your picks."),
        (concat!(command_key!(), "+Z or ", command_key!(), "+Alt+Z / ", command_key!(), "+Y or ", command_key!(), "+Shift+Z"), "Undo / redo."),
        ("Click a panel name in the top bar", "Open the panel, bring it to the front, or close it when it is in front."),
        (concat!(command_key!(), "+B / ", command_key!(), "+J / ", command_key!(), "+Alt+B"), "Show or hide the left / bottom / right panels."),
        ("Drag a panel title", "Move a panel, group it with tabs, or pull it into its own window."),
        (concat!(command_key!(), "+Shift+S"), "Save pictures from this angle and from the top, side, and front."),
    ]),
];

#[cfg(test)]
mod tests;
