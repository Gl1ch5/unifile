use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

#[derive(Debug, Clone)]
pub enum QuickLookCommand {
    Show(u64, PathBuf),
    Hide,
}

pub fn spawn_quicklook_watcher<F>(
    enabled: Arc<AtomicBool>,
    own_hwnds: Arc<std::sync::Mutex<Vec<isize>>>,
    ql_gen: Arc<std::sync::atomic::AtomicU64>,
    on_event: F,
) where
    F: Fn(QuickLookCommand) + Send + 'static,
{
    #[cfg(windows)]
    std::thread::spawn(move || {
        use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        }

        let mut space_down_at: Option<Instant> = None;
        let mut showing = false;
        let mut last_selection_poll = Instant::now();
        let mut last_path: Option<PathBuf> = None;

        loop {
            std::thread::sleep(Duration::from_millis(10));
            if !enabled.load(Ordering::Relaxed) {
                if showing {
                    showing = false;
                    last_path = None;
                    ql_gen.fetch_add(1, Ordering::SeqCst);
                    on_event(QuickLookCommand::Hide);
                }
                space_down_at = None;
                continue;
            }

            let is_down = unsafe {
                use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_SPACE};
                (GetAsyncKeyState(VK_SPACE.0 as i32) as u16 & 0x8000) != 0
            };

            if is_down {
                if space_down_at.is_none() {
                    if is_explorer_file_selection_context(&own_hwnds) {
                        space_down_at = Some(Instant::now());
                    }
                }
                if let Some(started) = space_down_at {
                    if !showing && started.elapsed() >= Duration::from_millis(85) {
                        if let Some(path) = get_explorer_selected_file() {
                            // Re-check key immediately after COM call in case user already released Space
                            let still_down = unsafe {
                                use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_SPACE};
                                (GetAsyncKeyState(VK_SPACE.0 as i32) as u16 & 0x8000) != 0
                            };
                            if still_down {
                                showing = true;
                                last_path = Some(path.clone());
                                last_selection_poll = Instant::now();
                                let g = ql_gen.fetch_add(1, Ordering::SeqCst) + 1;
                                on_event(QuickLookCommand::Show(g, path));
                            } else {
                                space_down_at = None;
                            }
                        } else {
                            space_down_at = None;
                        }
                    } else if showing && last_selection_poll.elapsed() >= Duration::from_millis(220) {
                        last_selection_poll = Instant::now();
                        if let Some(path) = get_explorer_selected_file() {
                            if last_path.as_ref() != Some(&path) {
                                last_path = Some(path.clone());
                                let g = ql_gen.fetch_add(1, Ordering::SeqCst) + 1;
                                on_event(QuickLookCommand::Show(g, path));
                            }
                        }
                    }
                }
            } else {
                space_down_at = None;
                if showing {
                    showing = false;
                    last_path = None;
                    ql_gen.fetch_add(1, Ordering::SeqCst);
                    on_event(QuickLookCommand::Hide);
                }
            }
        }

        #[allow(unreachable_code)]
        unsafe {
            CoUninitialize();
        }
    });

    #[cfg(not(windows))]
    {
        let _ = (enabled, own_hwnds, ql_gen, on_event);
    }
}

#[cfg(windows)]
fn hwnd_class_name(hwnd: windows::Win32::Foundation::HWND) -> String {
    use windows::Win32::UI::WindowsAndMessaging::GetClassNameW;
    let mut buf = [0u16; 128];
    let len = unsafe { GetClassNameW(hwnd, &mut buf) };
    if len <= 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buf[..len as usize])
}

#[cfg(windows)]
fn is_explorer_file_selection_context(own_hwnds: &Arc<std::sync::Mutex<Vec<isize>>>) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{
        GUITHREADINFO, GetForegroundWindow, GetGUIThreadInfo, GetWindowThreadProcessId,
    };

    let fg = unsafe { GetForegroundWindow() };
    if fg.0.is_null() {
        return false;
    }

    if let Ok(list) = own_hwnds.lock() {
        if list.contains(&(fg.0 as isize)) {
            return false;
        }
    }

    let cls = hwnd_class_name(fg);
    let is_explorer = matches!(
        cls.as_str(),
        "CabinetWClass" | "ExploreWClass" | "Progman" | "WorkerW"
    );
    if !is_explorer {
        return false;
    }

    let tid = unsafe { GetWindowThreadProcessId(fg, None) };
    let mut gui = GUITHREADINFO {
        cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
        ..Default::default()
    };
    if unsafe { GetGUIThreadInfo(tid, &mut gui) }.is_ok() && !gui.hwndFocus.0.is_null() {
        let focus_cls = hwnd_class_name(gui.hwndFocus);
        if matches!(
            focus_cls.as_str(),
            "Edit" | "RichEdit20W" | "RichEditD2DPT" | "ComboBox" | "TextBox"
        ) {
            return false;
        }
    }

    true
}

#[cfg(windows)]
fn get_explorer_selected_file() -> Option<PathBuf> {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::Com::{
        CLSCTX_ALL, CoCreateInstance, IServiceProvider,
    };
    use windows::Win32::System::Variant::VARIANT;
    use windows::Win32::UI::Shell::{
        IFolderView, IShellBrowser, IShellItem, IShellItemArray, IShellWindows,
        IWebBrowserApp, SID_STopLevelBrowser, SIGDN_FILESYSPATH, SVGIO_SELECTION,
        SWC_DESKTOP, SWFO_NEEDDISPATCH, ShellWindows,
    };
    use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;
    use windows::core::{Interface, PWSTR};

    unsafe {
        let fg = GetForegroundWindow();
        if fg.0.is_null() {
            return None;
        }
        let fg_cls = hwnd_class_name(fg);
        let shell_windows: IShellWindows =
            CoCreateInstance(&ShellWindows, None, CLSCTX_ALL).ok()?;

        let target_browser: Option<IWebBrowserApp> =
            if fg_cls == "Progman" || fg_cls == "WorkerW" {
                let mut empty = VARIANT::default();
                let mut hwnd_out = 0i32;
                shell_windows
                    .FindWindowSW(
                        &VARIANT::default(),
                        &mut empty,
                        SWC_DESKTOP,
                        &mut hwnd_out,
                        SWFO_NEEDDISPATCH,
                    )
                    .ok()
                    .and_then(|disp| disp.cast::<IWebBrowserApp>().ok())
            } else {
                let count = shell_windows.Count().ok()?;
                let mut found = None;
                for i in 0..count {
                    let v = VARIANT::from(i);
                    if let Ok(disp) = shell_windows.Item(&v) {
                        if let Ok(wb) = disp.cast::<IWebBrowserApp>() {
                            if let Ok(hwnd) = wb.HWND() {
                                if hwnd.0 == fg.0 as isize {
                                    found = Some(wb);
                                    break;
                                }
                            }
                        }
                    }
                }
                found
            };

        let wb = target_browser?;
        let sp: IServiceProvider = wb.cast().ok()?;
        let sb: IShellBrowser = sp.QueryService(&SID_STopLevelBrowser).ok()?;
        let sv = sb.QueryActiveShellView().ok()?;
        let fv: IFolderView = sv.cast().ok()?;

        let items: IShellItemArray = fv.Items(SVGIO_SELECTION).ok()?;
        let count = items.GetCount().ok()?;
        if count == 0 {
            return None;
        }
        let item: IShellItem = items.GetItemAt(0).ok()?;
        let pwstr: PWSTR = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let path_str = pwstr.to_string().ok();
        windows::Win32::System::Com::CoTaskMemFree(Some(pwstr.0 as *const _));
        let _ = HWND(std::ptr::null_mut());
        path_str.map(PathBuf::from)
    }
}

#[cfg(windows)]
pub fn show_window_no_activate(hwnd_raw: isize, x: i32, y: i32, w: i32, h: i32) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{
        HWND_TOPMOST, SWP_NOACTIVATE, SWP_SHOWWINDOW, SetWindowPos,
    };
    let hwnd = HWND(hwnd_raw as *mut _);
    unsafe {
        let _ = SetWindowPos(
            hwnd,
            Some(HWND_TOPMOST),
            x,
            y,
            w,
            h,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
    }
}

#[cfg(windows)]
pub fn hide_window_fast(hwnd_raw: isize) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{SW_HIDE, ShowWindow};
    unsafe {
        let _ = ShowWindow(HWND(hwnd_raw as *mut _), SW_HIDE);
    }
}
