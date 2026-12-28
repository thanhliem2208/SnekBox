use crate::AppState;
use tauri::{AppHandle, Manager, WindowEvent};

pub fn show_main_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
    }
}

pub fn hide_main_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.hide();
    }
}

pub fn handle_close_requested(app: &AppHandle, event: &WindowEvent) {
    if let WindowEvent::CloseRequested { api, .. } = event {
        let state = app.state::<AppState>();
        if state.is_quitting() {
            return;
        }
        let close_to_tray = state
            .settings
            .read()
            .map(|s| s.close_to_tray)
            .unwrap_or(true);
        if close_to_tray {
            api.prevent_close();
            hide_main_window(app);
        } else {
            api.prevent_close();
            let handle = app.clone();
            tauri::async_runtime::spawn(async move {
                let st = handle.state::<AppState>();
                st.shutdown_and_exit(&handle).await;
            });
        }
    }
}
