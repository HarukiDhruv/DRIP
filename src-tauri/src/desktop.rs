use rusqlite::{params, Connection};
use std::{
    path::{Path, PathBuf},
    sync::{
        mpsc::{self, Receiver, Sender},
        Mutex,
    },
    thread::{self, JoinHandle},
    time::Duration,
};
use tauri::{
    menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    App, AppHandle, Emitter, LogicalSize, Manager, Monitor, PhysicalPosition, WebviewWindow,
    WindowEvent,
};
use tauri_plugin_autostart::ManagerExt;

const COLLAPSED_WIDTH: u32 = 116;
const COLLAPSED_HEIGHT: u32 = 228;
const EXPANDED_WIDTH: u32 = 336;
const EXPANDED_HEIGHT: u32 = 704;

enum Save {
    Move(PhysicalPosition<i32>),
    Exit,
}

struct SettingsWriter {
    send: Sender<Save>,
    worker: Mutex<Option<JoinHandle<()>>>,
}

#[derive(Default)]
struct Placement(Mutex<Option<(PhysicalPosition<i32>, PhysicalPosition<i32>)>>);

#[derive(Clone, Copy, Default)]
struct Preferences {
    position: Option<PhysicalPosition<i32>>,
}

fn settings_db(path: &Path) -> rusqlite::Result<Connection> {
    let database = Connection::open(path)?;
    database.execute_batch(
        "CREATE TABLE IF NOT EXISTS preferences(id INTEGER PRIMARY KEY CHECK(id=1), x INTEGER, y INTEGER, above INTEGER NOT NULL)"
    )?;
    Ok(database)
}

fn preferences(path: &Path) -> Preferences {
    settings_db(path)
        .and_then(|db| {
            db.query_row("SELECT x,y FROM preferences WHERE id=1", [], |row| {
                let x = row.get::<_, Option<i32>>(0)?;
                let y = row.get::<_, Option<i32>>(1)?;
                Ok(Preferences {
                    position: x.zip(y).map(|(x, y)| PhysicalPosition::new(x, y)),
                })
            })
        })
        .unwrap_or_default()
}

fn store(path: PathBuf, mut preferences: Preferences, receive: Receiver<Save>) {
    let database = settings_db(&path).ok();
    loop {
        let Ok(mut message) = receive.recv() else {
            break;
        };
        let mut exiting = false;
        loop {
            match message {
                Save::Move(position) => preferences.position = Some(position),
                Save::Exit => {
                    exiting = true;
                    break;
                }
            }
            let Ok(next) = receive.recv_timeout(Duration::from_millis(250)) else {
                break;
            };
            message = next;
        }
        if let Some(db) = &database {
            let _ = db.execute(
                "INSERT OR REPLACE INTO preferences(id,x,y,above) VALUES(1,?1,?2,0)",
                params![
                    preferences.position.map(|p| p.x),
                    preferences.position.map(|p| p.y)
                ],
            );
        }
        if exiting {
            break;
        }
    }
}

fn fit(
    position: PhysicalPosition<i32>,
    monitor: &Monitor,
    width: u32,
    height: u32,
) -> PhysicalPosition<i32> {
    let area = monitor.work_area();
    let scale = monitor.scale_factor();
    let width = (width as f64 * scale).round() as i32;
    let height = (height as f64 * scale).round() as i32;
    let x = area.position.x;
    let y = area.position.y;
    PhysicalPosition::new(
        position
            .x
            .clamp(x, x + (area.size.width as i32 - width).max(0)),
        position
            .y
            .clamp(y, y + (area.size.height as i32 - height).max(0)),
    )
}

#[tauri::command]
pub fn resize_widget(window: WebviewWindow, expanded: bool, zoom: u32) -> Result<u32, String> {
    let scale = f64::from(zoom.clamp(70, 150)) / 100.0;
    let base_height = if expanded {
        EXPANDED_HEIGHT
    } else {
        COLLAPSED_HEIGHT
    };
    let base_width = if expanded {
        EXPANDED_WIDTH
    } else {
        COLLAPSED_WIDTH
    };
    let width = (f64::from(base_width) * scale).ceil() as u32;
    let mut height = (f64::from(base_height) * scale).ceil() as u32;
    let placement = window.state::<Placement>();
    let mut anchor = placement
        .0
        .lock()
        .map_err(|_| "Widget position unavailable")?;
    let position = window.outer_position().ok();
    let original = position.map(|position| match *anchor {
        Some((original, adjusted)) if adjusted == position => original,
        _ => position,
    });
    let monitor = original
        .and_then(|position| {
            window
                .monitor_from_point(position.x.into(), position.y.into())
                .ok()
                .flatten()
        })
        .or_else(|| window.current_monitor().ok().flatten());
    if let Some(monitor) = monitor {
        let available =
            (monitor.work_area().size.height as f64 / monitor.scale_factor()).floor() as u32;
        height = height.min(available.max(1));
        if let Some(original) = original {
            let target = fit(original, &monitor, width, height);
            if position != Some(target) {
                window
                    .set_position(target)
                    .map_err(|error| error.to_string())?;
            }
            *anchor = expanded.then_some((original, target));
        }
    }
    window
        .set_size(LogicalSize::new(width, height))
        .map_err(|error| error.to_string())?;
    Ok(((f64::from(height) / scale).floor() as u32).min(base_height))
}

#[tauri::command]
pub fn show_ready_widget(window: WebviewWindow, zoom: u32) -> Result<(), String> {
    resize_widget(window.clone(), false, zoom)?;
    window.show().map_err(|error| error.to_string())?;
    window
        .set_always_on_bottom(true)
        .map_err(|error| error.to_string())
}

pub fn show(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.set_focus();
    }
}

pub fn shutdown(app: &AppHandle) {
    if let Some(writer) = app.try_state::<SettingsWriter>() {
        let _ = writer.send.send(Save::Exit);
        if let Ok(mut worker) = writer.worker.lock() {
            if let Some(worker) = worker.take() {
                let _ = worker.join();
            }
        }
    }
}

pub fn setup(app: &App, private_dir: &Path) -> tauri::Result<()> {
    let window = app
        .get_webview_window("main")
        .ok_or(tauri::Error::WindowNotFound)?;
    let path = private_dir.join("settings.sqlite3");
    app.manage(Placement::default());
    let prefs = preferences(&path);
    let monitor = prefs
        .position
        .and_then(|p| {
            window
                .monitor_from_point(p.x.into(), p.y.into())
                .ok()
                .flatten()
        })
        .or_else(|| window.primary_monitor().ok().flatten());
    if let Some(monitor) = monitor {
        let area = monitor.work_area();
        let default = PhysicalPosition::new(
            area.position.x + area.size.width as i32
                - (140.0 * monitor.scale_factor()).round() as i32,
            area.position.y + (24.0 * monitor.scale_factor()).round() as i32,
        );
        let position = prefs
            .position
            .filter(|p| {
                window
                    .monitor_from_point(p.x.into(), p.y.into())
                    .ok()
                    .flatten()
                    .is_some()
            })
            .unwrap_or(default);
        window.set_position(fit(position, &monitor, COLLAPSED_WIDTH, COLLAPSED_HEIGHT))?;
    }
    let (send, receive) = mpsc::channel();
    let worker = thread::spawn(move || store(path, prefs, receive));
    app.manage(SettingsWriter {
        send: send.clone(),
        worker: Mutex::new(Some(worker)),
    });
    let moving = window.clone();
    window.on_window_event(move |event| match event {
        WindowEvent::Moved(position) => {
            let _ = send.send(Save::Move(*position));
        }
        WindowEvent::Focused(focused) => {
            let _ = moving.set_always_on_bottom(!focused);
        }
        WindowEvent::CloseRequested { api, .. } => {
            api.prevent_close();
            let _ = moving.hide();
        }
        _ => {}
    });

    let visibility = MenuItem::with_id(app, "visibility", "Show / hide DRIP", true, None::<&str>)?;
    let panel = MenuItem::with_id(app, "panel", "Expand / collapse", true, None::<&str>)?;
    let refresh = MenuItem::with_id(app, "refresh", "Refresh now", true, None::<&str>)?;
    let separator = PredefinedMenuItem::separator(app)?;
    let size = MenuItem::with_id(app, "size", "Widget size…", true, None::<&str>)?;
    let autoplay = app.autolaunch().is_enabled();
    let startup = CheckMenuItem::with_id(
        app,
        "startup",
        "Launch at Windows startup",
        autoplay.is_ok(),
        autoplay.unwrap_or(false),
        None::<&str>,
    )?;
    let preview = CheckMenuItem::with_id(
        app,
        "preview",
        "Preview sample data",
        true,
        false,
        None::<&str>,
    )?;
    let separator2 = PredefinedMenuItem::separator(app)?;
    let quit = MenuItem::with_id(app, "quit", "Quit DRIP", true, None::<&str>)?;
    let menu = Menu::with_items(
        app,
        &[
            &visibility,
            &panel,
            &refresh,
            &separator,
            &size,
            &startup,
            &preview,
            &separator2,
            &quit,
        ],
    )?;
    let mut tray = TrayIconBuilder::with_id("drip")
        .tooltip("DRIP · ChatGPT and Codex usage")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_tray_icon_event(|tray, event| {
            if matches!(
                event,
                TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                }
            ) {
                toggle_visibility(tray.app_handle());
            }
        })
        .on_menu_event(move |app, event| {
            let Some(window) = app.get_webview_window("main") else {
                return;
            };
            match event.id().as_ref() {
                "visibility" => toggle_visibility(app),
                "panel" => {
                    show(app);
                    let _ = window.emit("drip-toggle", ());
                }
                "refresh" => {
                    let _ = window.emit("drip-refresh", ());
                }
                "size" => {
                    show(app);
                    let _ = window.emit("drip-size", ());
                }
                "startup" => {
                    let launch = app.autolaunch();
                    if let Ok(enabled) = startup.is_checked() {
                        let result = if enabled {
                            launch.enable()
                        } else {
                            launch.disable()
                        };
                        if result.is_err() {
                            let _ = startup.set_checked(!enabled);
                        }
                    }
                }
                "preview" => {
                    if let Ok(enabled) = preview.is_checked() {
                        show(app);
                        let _ = window.emit("drip-preview", enabled);
                    }
                }
                "quit" => {
                    shutdown(app);
                    app.exit(0);
                }
                _ => {}
            }
        });
    if let Some(icon) = app.default_window_icon() {
        tray = tray.icon(icon.clone());
    }
    tray.build(app)?;
    Ok(())
}

fn toggle_visibility(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        if window.is_visible().unwrap_or(false) {
            let _ = window.hide();
        } else {
            show(app);
        }
    }
}
