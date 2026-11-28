use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Debug, Clone, Copy)]
pub enum TrayAction {
    OpenMain,
    ToggleQuickLook,
    ToggleAutostart,
    Exit,
}

#[cfg(windows)]
pub fn spawn_tray<F>(quicklook_enabled: Arc<AtomicBool>, on_action: F) -> TrayHandle
where
    F: Fn(TrayAction) + Send + Sync + 'static,
{
    use std::sync::OnceLock;
    use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::Shell::{
        NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
        Shell_NotifyIconW,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu,
        DispatchMessageW, GetCursorPos, GetMessageW, LoadIconW, MF_CHECKED, MF_SEPARATOR,
        MF_STRING, MF_UNCHECKED, MSG, PostMessageW, RegisterClassW, RegisterWindowMessageW,
        SetForegroundWindow, TPM_BOTTOMALIGN, TPM_LEFTALIGN, TPM_RIGHTBUTTON, TrackPopupMenu,
        TranslateMessage, WM_APP, WM_COMMAND, WM_DESTROY, WM_LBUTTONDBLCLK, WM_LBUTTONUP,
        WM_NULL, WM_RBUTTONUP, WNDCLASSW,
    };
    use windows::core::{PCWSTR, w};

    const WM_TRAY: u32 = WM_APP + 1;
    const ID_OPEN: usize = 1001;
    const ID_QUICKLOOK: usize = 1002;
    const ID_AUTOSTART: usize = 1003;
    const ID_EXIT: usize = 1004;

    struct SendNid(NOTIFYICONDATAW);
    unsafe impl Send for SendNid {}
    unsafe impl Sync for SendNid {}

    struct TrayCtx {
        quicklook_enabled: Arc<AtomicBool>,
        on_action: Arc<dyn Fn(TrayAction) + Send + Sync>,
        taskbar_created_msg: u32,
        nid: SendNid,
    }

    static CTX: OnceLock<TrayCtx> = OnceLock::new();
    let (tx, rx) = std::sync::mpsc::channel::<isize>();

    std::thread::spawn(move || unsafe {
        let hinst = GetModuleHandleW(None).unwrap_or_default();
        let class_name = w!("UniFileTrayWndClass");
        let taskbar_msg = RegisterWindowMessageW(w!("TaskbarCreated"));

        unsafe extern "system" fn wnd_proc(
            hwnd: HWND,
            msg: u32,
            wparam: WPARAM,
            lparam: LPARAM,
        ) -> LRESULT {
            unsafe {
                if let Some(ctx) = CTX.get() {
                    if msg == ctx.taskbar_created_msg && ctx.taskbar_created_msg != 0 {
                        let _ = Shell_NotifyIconW(NIM_ADD, &ctx.nid.0);
                        return LRESULT(0);
                    }
                    if msg == WM_TRAY {
                        let ev = (lparam.0 as u32) & 0xFFFF;
                        if ev == WM_LBUTTONUP || ev == WM_LBUTTONDBLCLK {
                            (ctx.on_action)(TrayAction::OpenMain);
                        } else if ev == WM_RBUTTONUP {
                            let mut pt = POINT::default();
                            let _ = GetCursorPos(&mut pt);
                            if let Ok(menu) = CreatePopupMenu() {
                                let ql_flag = if ctx.quicklook_enabled.load(Ordering::Relaxed) {
                                    MF_CHECKED
                                } else {
                                    MF_UNCHECKED
                                };
                                let auto_flag = if crate::win_shell::is_autostart_installed() {
                                    MF_CHECKED
                                } else {
                                    MF_UNCHECKED
                                };
                                let _ = AppendMenuW(menu, MF_STRING, ID_OPEN, w!("Открыть UniFile"));
                                let _ = AppendMenuW(
                                    menu,
                                    MF_STRING | ql_flag,
                                    ID_QUICKLOOK,
                                    w!("Предпросмотр по Пробелу"),
                                );
                                let _ = AppendMenuW(
                                    menu,
                                    MF_STRING | auto_flag,
                                    ID_AUTOSTART,
                                    w!("Автозапуск Windows"),
                                );
                                let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
                                let _ = AppendMenuW(menu, MF_STRING, ID_EXIT, w!("Выход"));

                                let _ = SetForegroundWindow(hwnd);
                                let _ = TrackPopupMenu(
                                    menu,
                                    TPM_LEFTALIGN | TPM_BOTTOMALIGN | TPM_RIGHTBUTTON,
                                    pt.x,
                                    pt.y,
                                    None,
                                    hwnd,
                                    None,
                                );
                                let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
                                let _ = DestroyMenu(menu);
                            }
                        }
                        return LRESULT(0);
                    }
                    if msg == WM_COMMAND {
                        let id = wparam.0 & 0xFFFF;
                        match id {
                            ID_OPEN => (ctx.on_action)(TrayAction::OpenMain),
                            ID_QUICKLOOK => (ctx.on_action)(TrayAction::ToggleQuickLook),
                            ID_AUTOSTART => (ctx.on_action)(TrayAction::ToggleAutostart),
                            ID_EXIT => (ctx.on_action)(TrayAction::Exit),
                            _ => {}
                        }
                        return LRESULT(0);
                    }
                    if msg == WM_DESTROY {
                        let _ = Shell_NotifyIconW(NIM_DELETE, &ctx.nid.0);
                    }
                }
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
        }

        let wc = WNDCLASSW {
            lpfnWndProc: Some(wnd_proc),
            hInstance: hinst.into(),
            lpszClassName: class_name,
            ..Default::default()
        };
        let _ = RegisterClassW(&wc);

        let hwnd = CreateWindowExW(
            Default::default(),
            class_name,
            w!("UniFileTray"),
            Default::default(),
            0,
            0,
            0,
            0,
            None,
            None,
            Some(hinst.into()),
            None,
        )
        .unwrap_or_default();

        let hicon = LoadIconW(Some(hinst.into()), PCWSTR(1 as *const u16)).unwrap_or_default();
        let mut nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: 1,
            uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
            uCallbackMessage: WM_TRAY,
            hIcon: hicon,
            ..Default::default()
        };
        let tip: Vec<u16> = "UniFile — просмотр и конвертация"
            .encode_utf16()
            .collect();
        let copy_len = tip.len().min(nid.szTip.len() - 1);
        nid.szTip[..copy_len].copy_from_slice(&tip[..copy_len]);

        let _ = CTX.set(TrayCtx {
            quicklook_enabled,
            on_action: Arc::new(on_action),
            taskbar_created_msg: taskbar_msg,
            nid: SendNid(nid),
        });

        if let Some(ctx) = CTX.get() {
            let _ = Shell_NotifyIconW(NIM_ADD, &ctx.nid.0);
        }
        let _ = tx.send(hwnd.0 as isize);

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    });

    let hwnd_raw = rx.recv().unwrap_or(0);
    TrayHandle { hwnd_raw }
}

pub struct TrayHandle {
    hwnd_raw: isize,
}

impl TrayHandle {
    pub fn remove(&self) {
        #[cfg(windows)]
        if self.hwnd_raw != 0 {
            use windows::Win32::Foundation::HWND;
            use windows::Win32::UI::Shell::{NIM_DELETE, NOTIFYICONDATAW, Shell_NotifyIconW};
            let nid = NOTIFYICONDATAW {
                cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
                hWnd: HWND(self.hwnd_raw as *mut _),
                uID: 1,
                ..Default::default()
            };
            unsafe {
                let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
            }
        }
    }
}

#[cfg(not(windows))]
pub fn spawn_tray<F>(_quicklook_enabled: Arc<AtomicBool>, _on_action: F) -> TrayHandle
where
    F: Fn(TrayAction) + Send + Sync + 'static,
{
    TrayHandle { hwnd_raw: 0 }
}
