use std::path::{Path, PathBuf};

#[cfg(windows)]
pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[cfg(windows)]
pub fn is_context_menu_installed() -> bool {
    use winreg::RegKey;
    use winreg::enums::HKEY_CURRENT_USER;
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    hkcu.open_subkey(r"Software\Classes\*\shell\UniFile").is_ok()
}

#[cfg(not(windows))]
pub fn is_context_menu_installed() -> bool {
    false
}

#[cfg(windows)]
pub fn install_context_menu() -> Result<String, String> {
    use winreg::RegKey;
    use winreg::enums::HKEY_CURRENT_USER;

    let exe = std::env::current_exe().map_err(|e| format!("Не удалось определить путь exe: {e}"))?;
    let exe_str = exe.to_string_lossy().to_string();
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);

    let base_path = r"Software\Classes\*\shell\UniFile";
    let (base_key, _) = hkcu
        .create_subkey(base_path)
        .map_err(|e| format!("Ошибка реестра: {e}"))?;
    base_key
        .set_value("MUIVerb", &"UniFile")
        .map_err(|e| e.to_string())?;
    base_key
        .set_value("Icon", &format!("\"{exe_str}\",1"))
        .map_err(|e| e.to_string())?;
    base_key
        .set_value("SubCommands", &"")
        .map_err(|e| e.to_string())?;

    let items: [(&str, &str, String); 10] = [
        ("01_open", "Открыть в UniFile", format!("\"{exe_str}\" \"%1\"")),
        ("02_mp3", "Конвертировать в MP3", format!("\"{exe_str}\" --convert mp3 \"%1\"")),
        ("03_wav", "Конвертировать в WAV", format!("\"{exe_str}\" --convert wav \"%1\"")),
        ("04_mp4", "Конвертировать в MP4", format!("\"{exe_str}\" --convert mp4 \"%1\"")),
        ("05_gif", "Конвертировать в GIF", format!("\"{exe_str}\" --convert gif \"%1\"")),
        ("06_png", "Конвертировать в PNG", format!("\"{exe_str}\" --convert png \"%1\"")),
        ("07_jpg", "Конвертировать в JPG", format!("\"{exe_str}\" --convert jpg \"%1\"")),
        ("08_webp", "Конвертировать в WebP", format!("\"{exe_str}\" --convert webp \"%1\"")),
        ("09_txt", "Конвертировать в TXT", format!("\"{exe_str}\" --convert txt \"%1\"")),
        ("10_zip", "Упаковать в ZIP", format!("\"{exe_str}\" --convert zip \"%1\"")),
    ];

    for (id, label, cmd) in items {
        let sub_path = format!(r"{base_path}\shell\{id}");
        let (sub_key, _) = hkcu.create_subkey(&sub_path).map_err(|e| e.to_string())?;
        sub_key.set_value("", &label).map_err(|e| e.to_string())?;
        if id == "02_mp3" {
            sub_key.set_value("CommandFlags", &0x20u32).ok();
        }
        let cmd_path = format!(r"{sub_path}\command");
        let (cmd_key, _) = hkcu.create_subkey(&cmd_path).map_err(|e| e.to_string())?;
        cmd_key.set_value("", &cmd).map_err(|e| e.to_string())?;
    }

    Ok("Пункт «UniFile» добавлен в контекстное меню Windows".to_string())
}

#[cfg(not(windows))]
pub fn install_context_menu() -> Result<String, String> {
    Err("Доступно только на Windows".to_string())
}

#[cfg(windows)]
pub fn uninstall_context_menu() -> Result<String, String> {
    use winreg::RegKey;
    use winreg::enums::HKEY_CURRENT_USER;

    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let _ = hkcu.delete_subkey_all(r"Software\Classes\*\shell\UniFile");
    Ok("Пункт «UniFile» удалён из контекстного меню".to_string())
}

#[cfg(not(windows))]
pub fn uninstall_context_menu() -> Result<String, String> {
    Err("Доступно только на Windows".to_string())
}

// ---------------- Autostart (Windows startup) ----------------

#[cfg(windows)]
pub fn is_autostart_installed() -> bool {
    use winreg::RegKey;
    use winreg::enums::HKEY_CURRENT_USER;
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    if let Ok(run) = hkcu.open_subkey(r"Software\Microsoft\Windows\CurrentVersion\Run") {
        let val: Result<String, _> = run.get_value("UniFile");
        return val.is_ok();
    }
    false
}

#[cfg(not(windows))]
pub fn is_autostart_installed() -> bool {
    false
}

#[cfg(windows)]
pub fn install_autostart() -> Result<String, String> {
    use winreg::RegKey;
    use winreg::enums::HKEY_CURRENT_USER;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let cmd = format!("\"{}\" --quicklook", exe.display());
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let (run, _) = hkcu
        .create_subkey(r"Software\Microsoft\Windows\CurrentVersion\Run")
        .map_err(|e| e.to_string())?;
    run.set_value("UniFile", &cmd).map_err(|e| e.to_string())?;
    Ok("Автозапуск при старте Windows включён (фоном в трее)".to_string())
}

#[cfg(not(windows))]
pub fn install_autostart() -> Result<String, String> {
    Err("Доступно только на Windows".to_string())
}

#[cfg(windows)]
pub fn uninstall_autostart() -> Result<String, String> {
    use winreg::RegKey;
    use winreg::enums::HKEY_CURRENT_USER;
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    if let Ok(run) = hkcu.open_subkey_with_flags(
        r"Software\Microsoft\Windows\CurrentVersion\Run",
        winreg::enums::KEY_SET_VALUE,
    ) {
        let _ = run.delete_value("UniFile");
    }
    Ok("Автозапуск при старте Windows отключён".to_string())
}

#[cfg(not(windows))]
pub fn uninstall_autostart() -> Result<String, String> {
    Err("Доступно только на Windows".to_string())
}

// ---------------- User PATH registration ----------------

#[cfg(windows)]
fn exe_dir_norm() -> Option<String> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    let s = dir.to_string_lossy().trim_end_matches('\\').to_string();
    Some(s)
}

#[cfg(windows)]
pub fn is_in_user_path() -> bool {
    use winreg::RegKey;
    use winreg::enums::HKEY_CURRENT_USER;
    let Some(dir) = exe_dir_norm() else {
        return false;
    };
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let Ok(env) = hkcu.open_subkey("Environment") else {
        return false;
    };
    let cur: String = env.get_value("Path").unwrap_or_default();
    cur.split(';')
        .any(|p| p.trim().trim_end_matches('\\').eq_ignore_ascii_case(&dir))
}

#[cfg(not(windows))]
pub fn is_in_user_path() -> bool {
    false
}

#[cfg(windows)]
pub fn install_to_user_path() -> Result<String, String> {
    use winreg::{RegKey, RegValue};
    use winreg::enums::{HKEY_CURRENT_USER, KEY_READ, KEY_WRITE, REG_EXPAND_SZ, REG_SZ};

    let dir = exe_dir_norm().ok_or_else(|| "Не удалось определить папку программы".to_string())?;
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let (env, _) = hkcu
        .create_subkey_with_flags("Environment", KEY_READ | KEY_WRITE)
        .map_err(|e| format!("Ошибка доступа к HKCU\\Environment: {e}"))?;

    let (cur, reg_type) = match env.get_raw_value("Path") {
        Ok(v) => {
            let s: String = env.get_value("Path").unwrap_or_default();
            (s, v.vtype)
        }
        Err(_) => (String::new(), REG_EXPAND_SZ),
    };

    let already = cur
        .split(';')
        .any(|p| p.trim().trim_end_matches('\\').eq_ignore_ascii_case(&dir));

    if !already {
        let mut parts: Vec<&str> = cur.split(';').map(str::trim).filter(|s| !s.is_empty()).collect();
        parts.push(&dir);
        let new_val = parts.join(";");
        let mut wide: Vec<u16> = new_val.encode_utf16().collect();
        wide.push(0);
        let bytes: Vec<u8> = wide.iter().flat_map(|w| w.to_le_bytes()).collect();
        let target_type = if reg_type == REG_SZ { REG_SZ } else { REG_EXPAND_SZ };
        env.set_raw_value(
            "Path",
            &RegValue {
                vtype: target_type,
                bytes: bytes.into(),
            },
        )
        .map_err(|e| format!("Не удалось записать Path: {e}"))?;
        broadcast_env_change();
    }

    Ok(format!("Папка добавлена в PATH: {dir}"))
}

#[cfg(not(windows))]
pub fn install_to_user_path() -> Result<String, String> {
    Err("Доступно только на Windows".to_string())
}

#[cfg(windows)]
pub fn uninstall_from_user_path() -> Result<String, String> {
    use winreg::{RegKey, RegValue};
    use winreg::enums::{HKEY_CURRENT_USER, KEY_READ, KEY_WRITE, REG_EXPAND_SZ, REG_SZ};

    let dir = exe_dir_norm().ok_or_else(|| "Не удалось определить папку программы".to_string())?;
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let Ok(env) = hkcu.open_subkey_with_flags("Environment", KEY_READ | KEY_WRITE) else {
        return Ok("PATH не изменён".to_string());
    };
    let Ok(raw) = env.get_raw_value("Path") else {
        return Ok("PATH не изменён".to_string());
    };
    let cur: String = env.get_value("Path").unwrap_or_default();
    let filtered: Vec<&str> = cur
        .split(';')
        .map(str::trim)
        .filter(|p| !p.is_empty() && !p.trim_end_matches('\\').eq_ignore_ascii_case(&dir))
        .collect();
    let new_val = filtered.join(";");
    let mut wide: Vec<u16> = new_val.encode_utf16().collect();
    wide.push(0);
    let bytes: Vec<u8> = wide.iter().flat_map(|w| w.to_le_bytes()).collect();
    let target_type = if raw.vtype == REG_SZ { REG_SZ } else { REG_EXPAND_SZ };
    let _ = env.set_raw_value(
        "Path",
        &RegValue {
            vtype: target_type,
            bytes: bytes.into(),
        },
    );
    broadcast_env_change();
    Ok("Папка удалена из PATH".to_string())
}

#[cfg(not(windows))]
pub fn uninstall_from_user_path() -> Result<String, String> {
    Err("Доступно только на Windows".to_string())
}

#[cfg(windows)]
fn broadcast_env_change() {
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{
        HWND_BROADCAST, SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_SETTINGCHANGE,
    };
    use windows::core::w;
    unsafe {
        let mut res = 0usize;
        let _ = SendMessageTimeoutW(
            HWND_BROADCAST,
            WM_SETTINGCHANGE,
            WPARAM(0),
            LPARAM(w!("Environment").as_ptr() as isize),
            SMTO_ABORTIFHUNG,
            1500,
            Some(&mut res),
        );
    }
}

// ---------------- Win11 DWM & Monitor Helpers ----------------

#[cfg(windows)]
pub fn is_system_dark_mode() -> bool {
    use winreg::RegKey;
    use winreg::enums::HKEY_CURRENT_USER;
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    if let Ok(key) = hkcu.open_subkey(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize") {
        let light: u32 = key.get_value("AppsUseLightTheme").unwrap_or(1);
        return light == 0;
    }
    true
}

#[cfg(windows)]
pub fn apply_win11_dwm(hwnd_raw: isize, round_corners: bool) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Dwm::{
        DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
        DwmSetWindowAttribute,
    };
    let hwnd = HWND(hwnd_raw as *mut _);
    let dark: i32 = if is_system_dark_mode() { 1 } else { 0 };
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            &dark as *const i32 as *const _,
            std::mem::size_of::<i32>() as u32,
        );
        if round_corners {
            let pref = DWMWCP_ROUND.0;
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_WINDOW_CORNER_PREFERENCE,
                &pref as *const i32 as *const _,
                std::mem::size_of::<i32>() as u32,
            );
        }
    }
}

#[cfg(windows)]
pub fn active_monitor_work_rect() -> Option<(i32, i32, i32, i32)> {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint, MonitorFromWindow,
    };
    use windows::Win32::UI::WindowsAndMessaging::{GetCursorPos, GetForegroundWindow};

    unsafe {
        let fg = GetForegroundWindow();
        let hmon = if !fg.0.is_null() {
            MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST)
        } else {
            let mut pt = POINT::default();
            let _ = GetCursorPos(&mut pt);
            MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST)
        };
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(hmon, &mut info).as_bool() {
            let r = info.rcWork;
            return Some((r.left, r.top, r.right - r.left, r.bottom - r.top));
        }
    }
    None
}

// ---------------- Explorer & FFmpeg ----------------

pub fn reveal_in_explorer(path: &Path) -> Result<(), String> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        std::process::Command::new("explorer.exe")
            .arg(format!("/select,{}", path.display()))
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map_err(|e| format!("Не удалось открыть Проводник: {e}"))?;
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        Err("Доступно только на Windows".to_string())
    }
}

pub fn find_ffmpeg() -> Option<PathBuf> {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let local = dir.join(if cfg!(windows) { "ffmpeg.exe" } else { "ffmpeg" });
            if local.is_file() {
                return Some(local);
            }
        }
    }
    let name = if cfg!(windows) { "ffmpeg.exe" } else { "ffmpeg" };
    if let Some(paths) = std::env::var_os("PATH") {
        for p in std::env::split_paths(&paths) {
            let cand = p.join(name);
            if cand.is_file() {
                return Some(cand);
            }
        }
    }
    None
}

// ---------------- Single Instance Lock File ----------------

pub fn instance_lock_path() -> PathBuf {
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        PathBuf::from(local).join("UniFile").join("instance.lock")
    } else {
        std::env::temp_dir().join("unifile_instance.lock")
    }
}
