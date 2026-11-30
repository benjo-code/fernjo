//! Where a drag began (M17 review #110). A script in the page can start a drag of its own and put
//! a `file:` address on it, and WebKitGTK hands that to the drop handler like a file from the file
//! manager. GTK knows the widget a drag began on when it is one of this app's own, and knows none
//! for a drag from another program, so on Linux a drop counts only for the latter.
//!
//! macOS and Windows are not asked: on macOS this is unchecked, on Windows the drop target takes
//! file system items.

/// Tells the drop slot, for every drag that hands the main window data, whether the app started
/// it. Until a drag has been asked about, a drop does not count.
pub(crate) fn watch_main_window(app: &tauri::AppHandle) {
    #[cfg(target_os = "linux")]
    {
        use tauri::Manager as _;

        let Some(window) = app.get_webview_window("main") else {
            return;
        };
        app.state::<crate::AppState>()
            .file_drop
            .note_drag_source(true);
        let app = app.clone();
        // Should this fail, every drop stays refused.
        let _ = window.with_webview(move |webview| {
            watch(&webview.inner(), move |from_this_app| {
                app.state::<crate::AppState>()
                    .file_drop
                    .note_drag_source(from_this_app);
            });
        });
    }
    #[cfg(not(target_os = "linux"))]
    let _ = app;
}

/// Calls `note` with every piece of drag data `webview` receives, before the drop. Connected after
/// the web view's own drop handling, so the drop follows both.
#[cfg(target_os = "linux")]
fn watch(webview: &webkit2gtk::WebView, note: impl Fn(bool) + 'static) {
    use gtk::prelude::{DragContextExtManual as _, WidgetExt as _};

    webview.connect_drag_data_received(move |_, context, _, _, _, _, _| {
        let from_this_app = context.drag_get_source_widget().is_some();
        note(from_this_app);
    });
}
