#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod converter;
mod formats;
mod quicklook;
mod server;
mod tray;
mod win_shell;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use serde::Deserialize;
use serde_json::json;
use tao::dpi::LogicalSize;
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy};
use tao::window::{Icon, WindowBuilder};
use wry::{DragDropEvent, WebView, WebViewBuilder};

use crate::formats::{SheetData, inspect_file};
use crate::quicklook::{QuickLookCommand, spawn_quicklook_watcher};
use crate::server::{LocalServer, remove_instance_lock, try_forward_to_running_instance};
use crate::tray::{TrayAction, spawn_tray};

const APP_ICON_PNG: &[u8] = include_bytes!("../assets/icon_64.png");

fn load_window_icon() -> Option<Icon> {
    let img = image::load_from_memory(APP_ICON_PNG).ok()?.into_rgba8();
    let (w, h) = img.dimensions();
    Icon::from_rgba(img.into_raw(), w, h).ok()
}

#[derive(Debug)]
enum AppEvent {
    LoadFile(PathBuf),
    InnerPreview(PathBuf),
    EvalMain(String),
    QuickLook(QuickLookCommand),
    QuickLookReady(u64, String),
    IpcOpen(Option<PathBuf>),
    Tray(TrayAction),
}

#[derive(Debug, Deserialize)]
struct IpcMessage {
    action: String,
    #[serde(default)]
    quicklook: bool,
    path: Option<String>,
    content: Option<String>,
    sheets: Option<Vec<SheetData>>,
    target: Option<String>,
}

fn run_cli_toggle(res: Result<String, String>) {
    match res {
        Ok(msg) => println!("{msg}"),
        Err(err) => {
            eprintln!("{err}");
            std::process::exit(1);
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();

    if let Some(first) = args.first() {
        match first.as_str() {
            "--install-menu" => return run_cli_toggle(win_shell::install_context_menu()),
            "--uninstall-menu" => return run_cli_toggle(win_shell::uninstall_context_menu()),
            "--install-autostart" => return run_cli_toggle(win_shell::install_autostart()),
            "--uninstall-autostart" => return run_cli_toggle(win_shell::uninstall_autostart()),
            "--install-path" => return run_cli_toggle(win_shell::install_to_user_path()),
            "--uninstall-path" => return run_cli_toggle(win_shell::uninstall_from_user_path()),
            "--convert" => {
                if args.len() < 3 {
                    eprintln!("Использование: unifile --convert <формат> <файл> [--out <путь>]");
                    std::process::exit(2);
                }
                let target = &args[1];
                let input = PathBuf::from(&args[2]);
                let explicit_out = args
                    .windows(2)
                    .find(|w| w[0] == "--out")
                    .map(|w| PathBuf::from(&w[1]));

                if let Err(err) = converter::convert_file(&input, target, explicit_out.as_deref()) {
                    rfd::MessageDialog::new()
                        .set_title("UniFile — Ошибка конвертации")
                        .set_description(&err)
                        .set_level(rfd::MessageLevel::Error)
                        .show();
                    std::process::exit(1);
                }
                return;
            }
            _ => {}
        }
    }

    let background_quicklook = args.iter().any(|a| a == "--quicklook");
    let initial_file = args
        .iter()
        .find(|a| !a.starts_with('-'))
        .map(PathBuf::from);

    // Single-instance handoff: forward file / show window to already running UniFile
    if !background_quicklook && try_forward_to_running_instance(initial_file.as_deref()) {
        return;
    }

    let event_loop = EventLoopBuilder::<AppEvent>::with_user_event().build();
    let proxy = event_loop.create_proxy();

    let proxy_ipc_srv = proxy.clone();
    let server = match LocalServer::start(move |opt_path| {
        let _ = proxy_ipc_srv.send_event(AppEvent::IpcOpen(opt_path));
    }) {
        Ok(s) => s,
        Err(e) => {
            rfd::MessageDialog::new()
                .set_title("UniFile")
                .set_description(&e)
                .set_level(rfd::MessageLevel::Error)
                .show();
            return;
        }
    };

    let app_icon = load_window_icon();

    let main_window = WindowBuilder::new()
        .with_title("UniFile")
        .with_window_icon(app_icon.clone())
        .with_inner_size(LogicalSize::new(1160.0, 760.0))
        .with_min_inner_size(LogicalSize::new(640.0, 440.0))
        .with_transparent(true)
        .with_visible(!background_quicklook)
        .build(&event_loop)
        .expect("Не удалось создать окно");

    let ql_window = WindowBuilder::new()
        .with_title("UniFile Quick Look")
        .with_window_icon(app_icon)
        .with_inner_size(LogicalSize::new(860.0, 620.0))
        .with_decorations(false)
        .with_transparent(true)
        .with_always_on_top(true)
        .with_visible(false)
        .build(&event_loop)
        .expect("Не удалось создать окно предпросмотра");

    #[cfg(target_os = "windows")]
    {
        let _ = window_vibrancy::apply_mica(&main_window, None);
        let _ = window_vibrancy::apply_mica(&ql_window, None);
    }

    let own_hwnds = Arc::new(Mutex::new(Vec::<isize>::new()));
    #[cfg(target_os = "windows")]
    let ql_hwnd_raw: isize = {
        use tao::platform::windows::WindowExtWindows;
        let m = main_window.hwnd() as isize;
        let q = ql_window.hwnd() as isize;
        win_shell::apply_win11_dwm(m, false);
        win_shell::apply_win11_dwm(q, true);
        if let Ok(mut list) = own_hwnds.lock() {
            list.push(m);
            list.push(q);
        }
        q
    };
    #[cfg(not(target_os = "windows"))]
    let ql_hwnd_raw: isize = 0;

    let quicklook_enabled = Arc::new(AtomicBool::new(true));
    let ql_gen = Arc::new(AtomicU64::new(0));
    let ql_flag_ipc = quicklook_enabled.clone();
    let proxy_ipc = proxy.clone();
    let proxy_drop = proxy.clone();
    let init_file_clone = initial_file.clone();

    let main_url = format!("http://127.0.0.1:{}/?token={}", server.port, server.token);
    let ql_url = format!(
        "http://127.0.0.1:{}/?token={}&mode=quicklook",
        server.port, server.token
    );

    let main_webview: WebView = WebViewBuilder::new()
        .with_transparent(true)
        .with_url(&main_url)
        .with_ipc_handler(move |req| {
            let body = req.body();
            let Ok(msg) = serde_json::from_str::<IpcMessage>(body) else {
                return;
            };
            handle_ipc(msg, &proxy_ipc, &ql_flag_ipc, &init_file_clone);
        })
        .with_drag_drop_handler(move |ev| {
            match ev {
                DragDropEvent::Enter { .. } => {
                    let _ = proxy_drop.send_event(AppEvent::EvalMain(
                        "window.__unifile.onDragState(true)".to_string(),
                    ));
                }
                DragDropEvent::Leave => {
                    let _ = proxy_drop.send_event(AppEvent::EvalMain(
                        "window.__unifile.onDragState(false)".to_string(),
                    ));
                }
                DragDropEvent::Drop { paths, .. } => {
                    let _ = proxy_drop.send_event(AppEvent::EvalMain(
                        "window.__unifile.onDragState(false)".to_string(),
                    ));
                    for p in paths {
                        let _ = proxy_drop.send_event(AppEvent::LoadFile(p));
                    }
                }
                _ => {}
            }
            true
        })
        .build(&main_window)
        .expect("Не удалось инициализировать WebView2");

    let ql_webview: WebView = WebViewBuilder::new()
        .with_transparent(true)
        .with_url(&ql_url)
        .build(&ql_window)
        .expect("Не удалось инициализировать Quick Look WebView2");

    let proxy_ql = proxy.clone();
    let ql_gen_watch = ql_gen.clone();
    spawn_quicklook_watcher(
        quicklook_enabled.clone(),
        own_hwnds.clone(),
        ql_gen_watch,
        move |cmd| {
            #[cfg(target_os = "windows")]
            if let QuickLookCommand::Hide = cmd {
                quicklook::hide_window_fast(ql_hwnd_raw);
            }
            let _ = proxy_ql.send_event(AppEvent::QuickLook(cmd));
        },
    );

    let proxy_tray = proxy.clone();
    let tray_handle = spawn_tray(quicklook_enabled.clone(), move |action| {
        let _ = proxy_tray.send_event(AppEvent::Tray(action));
    });

    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;

        match event {
            Event::WindowEvent {
                window_id,
                event: WindowEvent::CloseRequested,
                ..
            } => {
                if window_id == main_window.id() {
                    // Minimize/hide to tray so Quick Look & context handoff remain instant
                    main_window.set_visible(false);
                } else {
                    ql_window.set_visible(false);
                }
            }
            Event::UserEvent(app_ev) => match app_ev {
                AppEvent::EvalMain(js) => {
                    let _ = main_webview.evaluate_script(&js);
                }
                AppEvent::IpcOpen(opt_path) => {
                    main_window.set_minimized(false);
                    main_window.set_visible(true);
                    main_window.set_focus();
                    if let Some(path) = opt_path {
                        let _ = proxy.send_event(AppEvent::LoadFile(path));
                    }
                }
                AppEvent::Tray(action) => match action {
                    TrayAction::OpenMain => {
                        main_window.set_minimized(false);
                        main_window.set_visible(true);
                        main_window.set_focus();
                    }
                    TrayAction::ToggleQuickLook => {
                        let prev = quicklook_enabled.load(Ordering::Relaxed);
                        quicklook_enabled.store(!prev, Ordering::Relaxed);
                        send_status(&proxy, &quicklook_enabled);
                    }
                    TrayAction::ToggleAutostart => {
                        let _ = if win_shell::is_autostart_installed() {
                            win_shell::uninstall_autostart()
                        } else {
                            win_shell::install_autostart()
                        };
                        send_status(&proxy, &quicklook_enabled);
                    }
                    TrayAction::Exit => {
                        tray_handle.remove();
                        remove_instance_lock();
                        *control_flow = ControlFlow::Exit;
                    }
                },
                AppEvent::LoadFile(path) => {
                    let proxy_bg = proxy.clone();
                    std::thread::spawn(move || {
                        let js = match inspect_file(&path) {
                            Ok(payload) => {
                                format!(
                                    "window.__unifile.onFileLoaded({})",
                                    serde_json::to_string(&payload).unwrap_or_default()
                                )
                            }
                            Err(err) => {
                                format!(
                                    "window.__unifile.onError({})",
                                    serde_json::to_string(&err).unwrap_or_default()
                                )
                            }
                        };
                        let _ = proxy_bg.send_event(AppEvent::EvalMain(js));
                    });
                }
                AppEvent::InnerPreview(path) => {
                    let proxy_bg = proxy.clone();
                    std::thread::spawn(move || {
                        let js = match inspect_file(&path) {
                            Ok(payload) => {
                                format!(
                                    "window.__unifile.onInnerPreviewLoaded({})",
                                    serde_json::to_string(&payload).unwrap_or_default()
                                )
                            }
                            Err(err) => {
                                format!(
                                    "window.__unifile.onError({})",
                                    serde_json::to_string(&err).unwrap_or_default()
                                )
                            }
                        };
                        let _ = proxy_bg.send_event(AppEvent::EvalMain(js));
                    });
                }
                AppEvent::QuickLook(cmd) => match cmd {
                    QuickLookCommand::Show(gen_id, path) => {
                        let proxy_bg = proxy.clone();
                        let ql_gen_bg = ql_gen.clone();
                        std::thread::spawn(move || {
                            if ql_gen_bg.load(Ordering::SeqCst) != gen_id {
                                return;
                            }
                            if let Ok(payload) = inspect_file(&path) {
                                if ql_gen_bg.load(Ordering::SeqCst) != gen_id {
                                    return;
                                }
                                let json_str = serde_json::to_string(&payload).unwrap_or_default();
                                let _ = proxy_bg
                                    .send_event(AppEvent::QuickLookReady(gen_id, json_str));
                            }
                        });
                    }
                    QuickLookCommand::Hide => {
                        #[cfg(target_os = "windows")]
                        quicklook::hide_window_fast(ql_hwnd_raw);
                        #[cfg(not(target_os = "windows"))]
                        ql_window.set_visible(false);
                        let _ = ql_webview.evaluate_script(
                            "window.__unifile && window.__unifile.onQuickLookClear()",
                        );
                    }
                },
                AppEvent::QuickLookReady(gen_id, json_str) => {
                    if ql_gen.load(Ordering::SeqCst) != gen_id {
                        return;
                    }
                    let js =
                        format!("window.__unifile && window.__unifile.onQuickLookLoad({json_str})");
                    let _ = ql_webview.evaluate_script(&js);
                    center_and_show_quicklook(&ql_window, ql_hwnd_raw);
                }
            },
            _ => {}
        }
    });
}

fn center_and_show_quicklook(ql_window: &tao::window::Window, ql_hwnd_raw: isize) {
    #[cfg(target_os = "windows")]
    if let Some((rx, ry, rw, rh)) = win_shell::active_monitor_work_rect() {
        let scale = ql_window
            .current_monitor()
            .or_else(|| ql_window.primary_monitor())
            .map(|m| m.scale_factor())
            .unwrap_or(1.0);
        let w = (860.0 * scale).round() as i32;
        let h = (620.0 * scale).round() as i32;
        let w = w.min(rw - 40);
        let h = h.min(rh - 40);
        let x = rx + (rw - w) / 2;
        let y = ry + (rh - h) / 2;
        quicklook::show_window_no_activate(ql_hwnd_raw, x, y, w, h);
        return;
    }

    if let Some(monitor) = ql_window.current_monitor().or_else(|| ql_window.primary_monitor()) {
        #[cfg(not(target_os = "windows"))]
        {
            let msize = monitor.size();
            let mpos = monitor.position();
            let wsize = ql_window.outer_size();
            let x = mpos.x + ((msize.width as i32 - wsize.width as i32) / 2);
            let y = mpos.y + ((msize.height as i32 - wsize.height as i32) / 2);
            let _ = ql_hwnd_raw;
            ql_window.set_outer_position(tao::dpi::PhysicalPosition::new(x, y));
            ql_window.set_visible(true);
        }
        #[cfg(target_os = "windows")]
        {
            let _ = monitor;
            ql_window.set_visible(true);
        }
    } else {
        ql_window.set_visible(true);
    }
}

fn send_status(proxy: &EventLoopProxy<AppEvent>, quicklook_enabled: &AtomicBool) {
    let ffmpeg = win_shell::find_ffmpeg();
    let status = json!({
        "menu_installed": win_shell::is_context_menu_installed(),
        "quicklook_enabled": quicklook_enabled.load(Ordering::Relaxed),
        "autostart_installed": win_shell::is_autostart_installed(),
        "path_installed": win_shell::is_in_user_path(),
        "ffmpeg_found": ffmpeg.is_some(),
        "ffmpeg_path": ffmpeg.map(|p| p.to_string_lossy().into_owned()).unwrap_or_default(),
    });
    let _ = proxy.send_event(AppEvent::EvalMain(format!(
        "window.__unifile.onStatus({status})"
    )));
}

fn emit_toast_res(proxy: &EventLoopProxy<AppEvent>, res: Result<String, String>) {
    match res {
        Ok(msg_txt) => {
            let _ = proxy.send_event(AppEvent::EvalMain(format!(
                "window.__unifile.onConverted({})",
                serde_json::to_string(&msg_txt).unwrap_or_default()
            )));
        }
        Err(err) => {
            let _ = proxy.send_event(AppEvent::EvalMain(format!(
                "window.__unifile.onError({})",
                serde_json::to_string(&err).unwrap_or_default()
            )));
        }
    }
}

fn handle_ipc(
    msg: IpcMessage,
    proxy: &EventLoopProxy<AppEvent>,
    quicklook_enabled: &Arc<AtomicBool>,
    initial_file: &Option<PathBuf>,
) {
    match msg.action.as_str() {
        "ready" => {
            if msg.quicklook {
                return;
            }
            send_status(proxy, quicklook_enabled);
            if let Some(path) = initial_file {
                let _ = proxy.send_event(AppEvent::LoadFile(path.clone()));
            }
        }
        "open_file_dialog" => {
            let proxy_bg = proxy.clone();
            std::thread::spawn(move || {
                if let Some(files) = rfd::FileDialog::new().pick_files() {
                    for f in files {
                        let _ = proxy_bg.send_event(AppEvent::LoadFile(f));
                    }
                }
            });
        }
        "open_folder_dialog" => {
            let proxy_bg = proxy.clone();
            std::thread::spawn(move || {
                if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                    let _ = proxy_bg.send_event(AppEvent::LoadFile(dir));
                }
            });
        }
        "open_path" => {
            if let Some(p) = msg.path {
                let _ = proxy.send_event(AppEvent::LoadFile(PathBuf::from(p)));
            }
        }
        "preview_inner_file" => {
            if let Some(p) = msg.path {
                let _ = proxy.send_event(AppEvent::InnerPreview(PathBuf::from(p)));
            }
        }
        "save_text" => {
            if let (Some(p), Some(content)) = (msg.path, msg.content) {
                let proxy_bg = proxy.clone();
                std::thread::spawn(move || {
                    let js = match formats::save_text_file(&PathBuf::from(&p), &content) {
                        Ok(()) => format!(
                            "window.__unifile.onSaved({})",
                            serde_json::to_string(&p).unwrap_or_default()
                        ),
                        Err(err) => format!(
                            "window.__unifile.onError({})",
                            serde_json::to_string(&err).unwrap_or_default()
                        ),
                    };
                    let _ = proxy_bg.send_event(AppEvent::EvalMain(js));
                });
            }
        }
        "save_table" => {
            if let (Some(p), Some(sheets)) = (msg.path, msg.sheets) {
                let proxy_bg = proxy.clone();
                std::thread::spawn(move || {
                    let js = match formats::save_table_file(&PathBuf::from(&p), &sheets) {
                        Ok(()) => format!(
                            "window.__unifile.onSaved({})",
                            serde_json::to_string(&p).unwrap_or_default()
                        ),
                        Err(err) => format!(
                            "window.__unifile.onError({})",
                            serde_json::to_string(&err).unwrap_or_default()
                        ),
                    };
                    let _ = proxy_bg.send_event(AppEvent::EvalMain(js));
                });
            }
        }
        "convert" => {
            if let (Some(p), Some(target)) = (msg.path, msg.target) {
                let proxy_bg = proxy.clone();
                std::thread::spawn(move || {
                    let js = match converter::convert_file(&PathBuf::from(&p), &target, None) {
                        Ok(out) => format!(
                            "window.__unifile.onConverted({})",
                            serde_json::to_string(&out.to_string_lossy().into_owned())
                                .unwrap_or_default()
                        ),
                        Err(err) => format!(
                            "window.__unifile.onError({})",
                            serde_json::to_string(&err).unwrap_or_default()
                        ),
                    };
                    let _ = proxy_bg.send_event(AppEvent::EvalMain(js));
                });
            }
        }
        "reveal" => {
            if let Some(p) = msg.path {
                if let Err(err) = win_shell::reveal_in_explorer(&PathBuf::from(p)) {
                    let _ = proxy.send_event(AppEvent::EvalMain(format!(
                        "window.__unifile.onError({})",
                        serde_json::to_string(&err).unwrap_or_default()
                    )));
                }
            }
        }
        "toggle_context_menu" => {
            let res = if win_shell::is_context_menu_installed() {
                win_shell::uninstall_context_menu()
            } else {
                win_shell::install_context_menu()
            };
            emit_toast_res(proxy, res);
            send_status(proxy, quicklook_enabled);
        }
        "toggle_quicklook" => {
            let prev = quicklook_enabled.load(Ordering::Relaxed);
            quicklook_enabled.store(!prev, Ordering::Relaxed);
            send_status(proxy, quicklook_enabled);
        }
        "toggle_autostart" => {
            let res = if win_shell::is_autostart_installed() {
                win_shell::uninstall_autostart()
            } else {
                win_shell::install_autostart()
            };
            emit_toast_res(proxy, res);
            send_status(proxy, quicklook_enabled);
        }
        "toggle_path" => {
            let res = if win_shell::is_in_user_path() {
                win_shell::uninstall_from_user_path()
            } else {
                win_shell::install_to_user_path()
            };
            emit_toast_res(proxy, res);
            send_status(proxy, quicklook_enabled);
        }
        _ => {}
    }
}
