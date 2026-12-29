use crate::desktop::window::show_main_window;
use crate::AppState;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager};

pub fn setup_tray(app: &AppHandle) -> tauri::Result<()> {
    let open_item = MenuItem::with_id(app, "tray_open", "Mở Dashboard", true, None::<&str>)?;
    let start_all_item = MenuItem::with_id(app, "tray_start_all", "Chạy tất cả", true, None::<&str>)?;
    let stop_all_item = MenuItem::with_id(app, "tray_stop_all", "Dừng tất cả", true, None::<&str>)?;
    let sep = PredefinedMenuItem::separator(app)?;
    let quit_item = MenuItem::with_id(app, "tray_quit", "Thoát hẳn", true, None::<&str>)?;

    let menu = Menu::with_items(
        app,
        &[&open_item, &start_all_item, &stop_all_item, &sep, &quit_item],
    )?;

    let mut builder = TrayIconBuilder::with_id("snekbox-tray")
        .menu(&menu)
        .tooltip("SnekBox 2.1")
        .on_menu_event(|app, event| {
            let id = event.id().as_ref();
            match id {
                "tray_open" => show_main_window(app),
                "tray_start_all" => {
                    let handle = app.clone();
                    tauri::async_runtime::spawn(async move {
                        let st = handle.state::<AppState>();
                        if let Err(err) = crate::ipc::services::run_start_all(&st).await {
                            let _ = handle.emit("notice", err.to_string());
                        }
                        st.emit_status(&handle);
                    });
                }
                "tray_stop_all" => {
                    let handle = app.clone();
                    tauri::async_runtime::spawn(async move {
                        let st = handle.state::<AppState>();
                        let settings = st.settings.read().unwrap().clone();
                        let mut mgr = st.manager.lock().await;
                        let _ = mgr.stop_all(&settings).await;
                        drop(mgr);
                        st.track_active_processes();
                        st.emit_status(&handle);
                    });
                }
                "tray_quit" => {
                    let handle = app.clone();
                    tauri::async_runtime::spawn(async move {
                        let st = handle.state::<AppState>();
                        st.shutdown_and_exit(&handle).await;
                    });
                }
                _ => {}
            }
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                show_main_window(tray.app_handle());
            }
        });

    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }

    let _tray = builder.build(app)?;
    Ok(())
}
