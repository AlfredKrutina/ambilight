use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager, RunEvent, WebviewUrl, WebviewWindowBuilder, WindowEvent};

static QUITTING: AtomicBool = AtomicBool::new(false);
static MINIMIZED_START: AtomicBool = AtomicBool::new(false);

fn hide_console(cmd: &mut std::process::Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd.stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
}

fn spawn_engine(minimized: bool) {
    let mut cmd = std::process::Command::new(engine_path());
    if minimized {
        cmd.arg("--minimized");
    }
    hide_console(&mut cmd);
    let _ = cmd.spawn();
}

fn engine_path() -> std::path::PathBuf {
    let mut p = std::env::current_exe().unwrap_or_else(|_| std::path::PathBuf::from("."));
    p.pop();
    #[cfg(windows)]
    p.push("ambilight-engine.exe");
    #[cfg(not(windows))]
    p.push("ambilight-engine");
    if p.exists() {
        return p;
    }
    #[cfg(windows)]
    {
        return std::path::PathBuf::from("ambilight-engine.exe");
    }
    #[cfg(not(windows))]
    std::path::PathBuf::from("ambilight-engine")
}

fn destroy_main(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.destroy();
    }
}

fn engine_http(method: &str, path: &str, body: Option<&str>) -> Option<String> {
    let mut stream = TcpStream::connect_timeout(
        &"127.0.0.1:17820".parse().ok()?,
        Duration::from_millis(400),
    )
    .ok()?;
    let _ = stream.set_read_timeout(Some(Duration::from_millis(800)));
    let _ = stream.set_write_timeout(Some(Duration::from_millis(400)));
    let payload = body.unwrap_or("");
    let req = if method == "GET" {
        format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1:17820\r\nConnection: close\r\n\r\n")
    } else {
        format!(
            "POST {path} HTTP/1.1\r\nHost: 127.0.0.1:17820\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
            payload.len()
        )
    };
    stream.write_all(req.as_bytes()).ok()?;
    let mut buf = String::new();
    stream.read_to_string(&mut buf).ok()?;
    buf.split("\r\n\r\n").nth(1).map(|s| s.to_string())
}

fn send_engine(path: &str, body: &str) {
    let _ = engine_http("POST", path, Some(body));
}

fn overlay_is_on() -> bool {
    engine_http("GET", "/api/overlay", None)
        .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
        .and_then(|v| v.get("on").and_then(|x| x.as_bool()))
        .unwrap_or(false)
}

fn hide_engine_overlay() {
    send_engine("/api/overlay", "{\"on\":false}");
}

fn toggle_engine_overlay() -> bool {
    let want_on = !overlay_is_on();
    let payload = if want_on { "{\"on\":true}" } else { "{\"on\":false}" };
    if let Some(body) = engine_http("POST", "/api/overlay", Some(payload)) {
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(&body) {
            if let Some(on) = v.get("on").and_then(|x| x.as_bool()) {
                return on;
            }
        }
    }
    overlay_is_on()
}

fn force_overlay_off_on_startup() {
    std::thread::spawn(|| {
        for _ in 0..20 {
            if engine_http("POST", "/api/overlay", Some("{\"on\":false}")).is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(150));
        }
    });
}

fn apply_overlay_tray(app: &AppHandle, on: bool) {
    if let Some(tray) = app.tray_by_id("main") {
        let _ = tray.set_tooltip(Some(if on {
            "AmbiLight · live overlay"
        } else {
            "AmbiLight"
        }));
        let icon = if on {
            tauri::image::Image::from_bytes(include_bytes!("../icons/tray-overlay.png")).ok()
        } else {
            tauri::image::Image::from_bytes(include_bytes!("../icons/tray.png")).ok()
        };
        if let Some(icon) = icon {
            let _ = tray.set_icon(Some(icon));
        }
    }
}

fn open_main(app: &AppHandle) {
    if app.get_webview_window("main").is_some() {
        if let Some(w) = app.get_webview_window("main") {
            let _ = w.show();
            let _ = w.set_focus();
        }
        return;
    }
    let _ = WebviewWindowBuilder::new(app, "main", WebviewUrl::App("index.html".into()))
        .title("AmbiLight")
        .inner_size(980.0, 640.0)
        .min_inner_size(400.0, 480.0)
        .transparent(false)
        .decorations(false)
        .background_color(tauri::window::Color(0x16, 0x11, 0x0E, 255))
        .drag_and_drop(false)
        .build();
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let minimized = std::env::args().any(|a| a == "--minimized");
    MINIMIZED_START.store(minimized, Ordering::SeqCst);
    spawn_engine(minimized);
    force_overlay_off_on_startup();

    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            open_main(app);
        }))
        .setup(move |app| {
            let handle = app.handle().clone();
            let on = MenuItem::with_id(app, "on", "ON", true, None::<&str>)?;
            let off = MenuItem::with_id(app, "off", "OFF", true, None::<&str>)?;
            let b25 = MenuItem::with_id(app, "b25", "25%", true, None::<&str>)?;
            let b50 = MenuItem::with_id(app, "b50", "50%", true, None::<&str>)?;
            let b75 = MenuItem::with_id(app, "b75", "75%", true, None::<&str>)?;
            let b100 = MenuItem::with_id(app, "b100", "100%", true, None::<&str>)?;
            let auto = MenuItem::with_id(app, "auto", "Ambilight", true, None::<&str>)?;
            let light = MenuItem::with_id(app, "light", "Light", true, None::<&str>)?;
            let hide_scan = MenuItem::with_id(app, "hide_scan", "Show live overlay", true, None::<&str>)?;
            let open = MenuItem::with_id(app, "open", "Open", true, None::<&str>)?;
            let quit = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;
            let sep = PredefinedMenuItem::separator(app)?;
            let menu = Menu::with_items(
                app,
                &[
                    &on, &off, &sep, &b25, &b50, &b75, &b100, &sep, &auto, &light,
                    &sep, &hide_scan, &open, &quit,
                ],
            )?;

            let tray_icon = tauri::image::Image::from_bytes(include_bytes!("../icons/tray.png"))
                .ok()
                .or_else(|| app.default_window_icon().cloned())
                .or_else(|| tauri::image::Image::from_bytes(include_bytes!("../icons/32x32.png")).ok());

            let mut tray_builder = TrayIconBuilder::with_id("main")
                .menu(&menu)
                .tooltip("AmbiLight");
            if let Some(icon) = tray_icon {
                tray_builder = tray_builder.icon(icon);
            }
            tray_builder
                .on_menu_event(move |app, event| match event.id.as_ref() {
                    "on" => send_engine("/api/power", "{\"on\":true}"),
                    "off" => send_engine("/api/power", "{\"on\":false}"),
                    "b25" => send_engine("/api/brightness", "{\"v\":25}"),
                    "b50" => send_engine("/api/brightness", "{\"v\":50}"),
                    "b75" => send_engine("/api/brightness", "{\"v\":75}"),
                    "b100" => send_engine("/api/brightness", "{\"v\":100}"),
                    "auto" => send_engine("/api/mode", "{\"mode\":\"screen\"}"),
                    "light" => send_engine("/api/mode", "{\"mode\":\"light\"}"),
                    "hide_scan" => {
                        let on = toggle_engine_overlay();
                        apply_overlay_tray(app, on);
                    }
                    "open" => open_main(app),
                    "quit" => {
                        QUITTING.store(true, Ordering::SeqCst);
                        hide_engine_overlay();
                        app.exit(0);
                    }
                    _ => {}
                })
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = event
                    {
                        open_main(tray.app_handle());
                    }
                })
                .build(app)?;

            if minimized {
                destroy_main(&handle);
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            if window.label() == "main" {
                if let WindowEvent::CloseRequested { api, .. } = event {
                    api.prevent_close();
                    let _ = window.hide();
                    let _ = window.destroy();
                }
            }
        })
        .build(tauri::generate_context!())
        .expect("tauri build")
        .run(|_app, event| {
            if let RunEvent::ExitRequested { api, .. } = event {
                if !QUITTING.load(Ordering::SeqCst) {
                    api.prevent_exit();
                }
            }
        });
}
