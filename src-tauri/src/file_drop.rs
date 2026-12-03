//! Files dropped on the window (M16). Rust keeps the paths; fernjo's event tells the UI only
//! that something was dropped, how many items and where, and the UI names the drop by its id.
//! (Tauri's own drag events also reach the page, with the paths; no command takes a path.)

use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use serde::Serialize;
use tauri::{Emitter, Manager, PhysicalPosition};

use crate::state::AppState;

/// How long a drop can be used.
pub const DROP_LIFETIME: Duration = Duration::from_secs(30);

/// The event that tells the UI about a drop.
const EVENT: &str = "files-drop";

/// The one pending drop: used once, replaced by the next, gone after [`DROP_LIFETIME`] and on a
/// page load.
#[derive(Default)]
pub struct DropSlot(Mutex<Slot>);

#[derive(Default)]
struct Slot {
    /// The id of the newest drop; counts up and is never used twice.
    last: u64,
    pending: Option<Pending>,
    /// The drag under way began in this app's own window, as far as the platform was asked
    /// (`drag_origin`); its drop does not count.
    drag_from_this_app: bool,
}

struct Pending {
    paths: Vec<PathBuf>,
    at: Instant,
}

impl DropSlot {
    /// A poisoned lock leaves nothing half done here.
    fn slot(&self) -> MutexGuard<'_, Slot> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Keeps these paths as the pending drop and returns its id.
    pub fn put(&self, paths: Vec<PathBuf>, now: Instant) -> u64 {
        let mut slot = self.slot();
        slot.last += 1;
        slot.pending = Some(Pending { paths, at: now });
        slot.last
    }

    /// The paths of drop `id`, once; `None` when it was used, replaced, cleared or is too old.
    pub fn take(&self, id: u64, now: Instant) -> Option<Vec<PathBuf>> {
        let mut slot = self.slot();
        if slot.last != id {
            return None;
        }
        let pending = slot.pending.take()?;
        (now.saturating_duration_since(pending.at) < DROP_LIFETIME).then_some(pending.paths)
    }

    /// What the platform knows about the drag under way: whether the app's own window started it.
    pub fn note_drag_source(&self, from_this_app: bool) {
        self.slot().drag_from_this_app = from_this_app;
    }

    fn drag_is_from_this_app(&self) -> bool {
        self.slot().drag_from_this_app
    }

    /// Forgets the pending drop.
    pub fn clear(&self) {
        self.slot().pending = None;
    }
}

/// A drop position in CSS pixels. Tauri calls the position physical, but only Windows reports
/// physical pixels; macOS and Linux report logical ones.
pub fn css_position(x: f64, y: f64, scale: f64, windows: bool) -> (f64, f64) {
    if windows {
        (x / scale, y / scale)
    } else {
        (x, y)
    }
}

/// What the UI learns about a drop; never a path.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DropNotice {
    id: u64,
    count: usize,
    x: f64,
    y: f64,
}

/// Keeps the files of a drop and says what to tell the UI; `None` for a drop without files, or of
/// a drag this app started itself, which changes nothing. Only absolute paths count as files: Linux passes a dropped link that names no
/// file on as a relative "path".
fn receive(
    slot: &DropSlot,
    paths: &[PathBuf],
    position: (f64, f64),
    scale: f64,
    windows: bool,
    now: Instant,
) -> Option<DropNotice> {
    if slot.drag_is_from_this_app() {
        return None;
    }
    let files: Vec<PathBuf> = paths
        .iter()
        .filter(|path| path.is_absolute())
        .cloned()
        .collect();
    if files.is_empty() {
        return None;
    }
    let (x, y) = css_position(position.0, position.1, scale, windows);
    Some(DropNotice {
        count: files.len(),
        id: slot.put(files, now),
        x,
        y,
    })
}

/// Takes what was dropped on the main window and tells its page.
pub(crate) fn dropped(window: &tauri::Window, paths: &[PathBuf], position: PhysicalPosition<f64>) {
    // without the scale the position could point at the wrong place
    let Ok(scale) = window.scale_factor() else {
        return;
    };
    let state = window.state::<AppState>();
    let position = (position.x, position.y);
    let windows = cfg!(windows);
    let now = Instant::now();
    if let Some(notice) = receive(&state.file_drop, paths, position, scale, windows, now) {
        // a page that is not there cannot use the drop, which then expires
        let _ = window.emit_to("main", EVENT, notice);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(name: &str) -> Vec<PathBuf> {
        vec![PathBuf::from(name)]
    }

    #[test]
    fn a_drop_is_taken_once() {
        let slot = DropSlot::default();
        let now = Instant::now();
        let id = slot.put(paths("a"), now);
        // another id takes nothing and leaves the drop
        assert_eq!(slot.take(id + 1, now), None);
        assert_eq!(slot.take(id, now), Some(paths("a")));
        assert_eq!(slot.take(id, now), None);
    }

    #[test]
    fn a_drop_expires_after_30_seconds() {
        let slot = DropSlot::default();
        let now = Instant::now();
        let id = slot.put(paths("a"), now);
        assert_eq!(
            slot.take(id, now + Duration::from_secs(29)),
            Some(paths("a"))
        );
        let id = slot.put(paths("b"), now);
        assert_eq!(slot.take(id, now + Duration::from_secs(31)), None);
        let id = slot.put(paths("c"), now);
        assert_eq!(slot.take(id, now + DROP_LIFETIME), None);
    }

    #[test]
    fn a_newer_drop_replaces_the_older() {
        let slot = DropSlot::default();
        let now = Instant::now();
        let older = slot.put(paths("a"), now);
        let newer = slot.put(paths("b"), now);
        assert_ne!(older, newer);
        assert_eq!(slot.take(older, now), None);
        assert_eq!(slot.take(newer, now), Some(paths("b")));
    }

    #[test]
    fn a_cleared_drop_is_gone_and_its_id_is_not_used_again() {
        let slot = DropSlot::default();
        let now = Instant::now();
        let id = slot.put(paths("a"), now);
        slot.clear();
        assert_eq!(slot.take(id, now), None);
        assert_ne!(slot.put(paths("b"), now), id);
    }

    #[test]
    fn only_windows_positions_are_scaled() {
        assert_eq!(css_position(300.0, 150.0, 1.5, true), (200.0, 100.0));
        assert_eq!(css_position(300.0, 150.0, 1.5, false), (300.0, 150.0));
    }

    /// An absolute path as this platform writes them.
    fn absolute(name: &str) -> PathBuf {
        let root = if cfg!(windows) { r"C:\" } else { "/" };
        PathBuf::from(format!("{root}{name}"))
    }

    /// Linux hands over a dropped link that names no file as it is: a relative "path", which
    /// would be read from wherever the app happens to run.
    #[test]
    fn only_absolute_paths_are_kept() {
        let slot = DropSlot::default();
        let now = Instant::now();
        let others = [
            PathBuf::from("https://example.org/a"),
            PathBuf::from("a"),
            PathBuf::from("./b"),
        ];
        assert!(receive(&slot, &others, (0.0, 0.0), 1.0, false, now).is_none());

        let dropped = [others[0].clone(), absolute("a"), others[1].clone()];
        let notice = receive(&slot, &dropped, (0.0, 0.0), 1.0, false, now).unwrap();
        assert_eq!(notice.count, 1);
        // a drop without a file leaves the pending one
        assert!(receive(&slot, &others, (0.0, 0.0), 1.0, false, now).is_none());
        assert_eq!(slot.take(notice.id, now), Some(vec![absolute("a")]));
    }

    #[test]
    fn a_received_drop_is_kept_and_announced() {
        let slot = DropSlot::default();
        let now = Instant::now();
        let dropped = [absolute("a"), absolute("b")];
        let notice = receive(&slot, &dropped, (300.0, 150.0), 1.5, true, now).unwrap();
        assert_eq!((notice.count, notice.x, notice.y), (2, 200.0, 100.0));
        // a drop without files (a dragged text) is ignored and leaves the pending one
        assert!(receive(&slot, &[], (0.0, 0.0), 1.0, true, now).is_none());
        assert_eq!(slot.take(notice.id, now), Some(dropped.to_vec()));
    }

    /// A page script can put a `file:` address on a drag it starts itself, and Linux hands that
    /// over like a file from the file manager (seen with WebKitGTK 2.50.4).
    #[test]
    fn a_drop_of_a_drag_the_app_started_is_ignored() {
        let slot = DropSlot::default();
        let now = Instant::now();
        let (theirs, own) = ([absolute("a")], [absolute("etc/secret")]);
        slot.note_drag_source(false);
        let notice = receive(&slot, &theirs, (0.0, 0.0), 1.0, false, now).unwrap();
        slot.note_drag_source(true);
        assert!(receive(&slot, &own, (0.0, 0.0), 1.0, false, now).is_none());
        // the drop from outside stays the pending one
        assert_eq!(slot.take(notice.id, now), Some(theirs.to_vec()));
        // and the next drag from outside counts again
        slot.note_drag_source(false);
        assert!(receive(&slot, &theirs, (0.0, 0.0), 1.0, false, now).is_some());
    }

    /// No test has a real web view, so that Linux is asked about every drag is pinned, line by
    /// line: a comment or an inverted answer does not pass.
    #[test]
    fn the_app_asks_linux_where_a_drag_began() {
        let lib = include_str!("lib.rs");
        let (_, setup) = lib.split_once(".setup(").unwrap();
        let (setup, _) = setup.split_once(".on_page_load(").unwrap();
        let has = |text: &str, line: &str| text.lines().any(|at| at.trim() == line);
        assert!(has(setup, "drag_origin::watch_main_window(app.handle());"));

        let source = include_str!("drag_origin.rs");
        for line in [
            // refused until a drag has been asked about
            ".note_drag_source(true);",
            ".note_drag_source(from_this_app);",
            "webview.connect_drag_data_received(move |_, context, _, _, _, _, _| {",
            "let from_this_app = context.drag_get_source_widget().is_some();",
            "asked(from_this_app);",
            // the drag that is dropped, asked again right before the drop; this may only refuse
            "webview.connect_drag_leave(move |_, context, _| {",
            "if context.drag_get_source_widget().is_some() {",
            "note(true);",
        ] {
            assert!(has(source, line), "{line}");
        }
        assert!(!source.contains("note(false)"));
        // refused also when there is no window to watch
        let refused = source.find(".note_drag_source(true);").unwrap();
        assert!(refused < source.find("get_webview_window(\"main\")").unwrap());
    }

    /// A real drop and a real page load cannot be made here, so the wiring is pinned.
    #[test]
    fn the_app_takes_drops_and_forgets_them_on_a_page_load() {
        let lib = include_str!("lib.rs");
        let (_, after) = lib.split_once(".on_page_load(").unwrap();
        let (page_load, window_events) = after.split_once(".on_window_event(").unwrap();
        assert!(page_load.contains("file_drop.clear()"));
        // only the main window's events get past this
        let (_, main_only) = window_events
            .split_once("if window.label() != \"main\"")
            .unwrap();
        assert!(main_only.contains("DragDropEvent::Drop"));
        assert!(main_only.contains("file_drop::dropped(window, paths, *position)"));
    }

    #[test]
    fn the_notice_carries_no_path() {
        let slot = DropSlot::default();
        let dropped = [absolute("home/user/very-private.txt")];
        let notice = receive(&slot, &dropped, (1.0, 2.0), 1.0, false, Instant::now()).unwrap();
        let value = serde_json::to_value(&notice).unwrap();
        let mut keys: Vec<&str> = value
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        keys.sort_unstable();
        assert_eq!(keys, ["count", "id", "x", "y"]);
        assert!(!value.to_string().contains("very-private"), "{value}");
    }
}
