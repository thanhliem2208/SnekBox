use crate::AppState;
use std::sync::atomic::Ordering;
use tauri::{AppHandle, Emitter, Manager, WindowEvent};

pub fn emit_window_visibility(app: &AppHandle) {
    let Some(state) = app.try_state::<AppState>() else { return };
    let Some(window) = app.get_webview_window("main") else { return };
    let visible = window.is_visible().unwrap_or(false) && !window.is_minimized().unwrap_or(false);
    if state.window_visible.swap(visible, Ordering::SeqCst) != visible {
        let _ = app.emit("window-visibility", visible);
    }
}

pub fn show_main_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
        emit_window_visibility(app);
    }
}

pub fn hide_main_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.hide();
        emit_window_visibility(app);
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
