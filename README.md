<p align="center">
  <img src="assets/icon_256.png" width="96" alt="UniFile Logo">
</p>

<h1 align="center">UniFile</h1>

<p align="center">
  Minimalist ~3.2 MB Windows 11 universal file viewer, lightweight editor, Quick Look previewer, and 7-Zip-style converter written in Rust.
</p>

<p align="center">
  <img src="https://img.shields.io/badge/Rust-2024-orange?style=flat-square&logo=rust" alt="Rust">
  <img src="https://img.shields.io/badge/Platform-Windows%2011%20%2F%2010-0067C0?style=flat-square&logo=windows11" alt="Windows 11">
  <img src="https://img.shields.io/badge/Binary-~3.2%20MB-2ea44f?style=flat-square" alt="Binary Size">
  <a href="https://github.com/Gl1ch5/unifile/releases"><img src="https://img.shields.io/github/v/release/Gl1ch5/unifile?style=flat-square" alt="Latest Release"></a>
</p>

---

## Overview

**UniFile** opens documents, spreadsheets, PDFs, Markdown, source code, images, audio, video, archives, and folders in a single fast Windows 11 Mica interface — without bundling Electron or LibreOffice.

It uses Windows 11's built-in **WebView2** (`wry` + `tao` + `window-vibrancy`) paired with pure-Rust parsers and an optional `ffmpeg` integration for media transcoding.

## Key Features

- **Tiny Footprint**: ~3.2 MB standalone executable (+158 KB `WebView2Loader.dll`), single-instance handoff so opening new files takes milliseconds.
- **Quick Look on Spacebar**: Hold `Space` over any selected file or folder in Windows Explorer (or on the Desktop) to pop up an instant floating preview; release `Space` to hide it immediately. Works inside UniFile's archive/folder lists too.
- **System Tray & Autostart**: Closing the main window minimizes to the system tray so Quick Look stays ready in the background. Supports 1-click Windows startup and `PATH` registration.
- **7-Zip-Style Context Menu & Built-in Converter**: Right-click any file in Explorer (`UniFile -> Convert to ...`) or convert right inside the app window.
- **Windows 11 Mica UI**: Automatic dark/light system theme, native rounded corners, multi-tab workspace, drag-and-drop, and Russian/English text encoding auto-detection (`UTF-8`, `UTF-16`, `Windows-1251`).

## Supported Formats

| Category | Formats | Capabilities |
| --- | --- | --- |
| **Text & Code** | `.txt`, `.md`, `.log`, `.json`, `.yaml`, `.toml`, `.xml`, `.html`, `.rs`, `.py`, `.js`, `.ts`, `.c`, `.cpp`, etc. | Syntax/monospace editor (`Ctrl+S`), Markdown live preview, Print / Save as PDF |
| **Documents** | `.pdf`, `.docx`, `.doc`, `.epub`, `.fb2`, `.rtf` | Native Chromium PDF viewer, pure-Rust `.docx` & legacy Word 97–2003 `.doc` parser, export to `TXT`/`MD`/`HTML` |
| **Spreadsheets** | `.xlsx`, `.xlsm`, `.xls`, `.ods`, `.csv`, `.tsv` | Multi-sheet tabs, live filter, inline cell editing, save back to `.xlsx` or `.csv`, export to `JSON`/`HTML`/`MD` |
| **Images** | `.png`, `.jpg`, `.webp`, `.gif`, `.bmp`, `.ico`, `.svg`, `.tiff` | Zoom, 90° rotation, transparency checkerboard, pure-Rust image conversion |
| **Video & Audio** | `.mp4`, `.webm`, `.mov`, `.mkv`, `.avi`, `.mp3`, `.wav`, `.flac`, `.ogg`, `.m4a` | Local HTTP `Range` streaming (`206 Partial Content`), live `ffmpeg` remux for `.mkv`/`.avi`, media conversion |
| **Archives & Folders** | `.zip`, `.tar`, `.tar.gz`, `.tgz`, folders | Tree inspection, preview inner files without extracting, extract all, pack to `.zip` / `.tar.gz` |

## CLI & Context Menu Usage

```powershell
# Open a file or folder (forwards to running instance if active)
unifile.exe path\to\file.docx

# Start silently in system tray with Spacebar Quick Look enabled
unifile.exe --quicklook

# Convert files headlessly from terminal or scripts
unifile.exe --convert mp3 video.mp4
unifile.exe --convert webp image.png
unifile.exe --convert csv report.xlsx
unifile.exe --convert zip my_folder

# Windows integration (no admin rights required, HKCU)
unifile.exe --install-menu
unifile.exe --install-autostart
unifile.exe --install-path
```

## Shortcuts

| Shortcut | Action |
| --- | --- |
| `Hold Space` (Explorer) | Instant Quick Look popup for selected file/folder (release to hide) |
| `Space` (Folder / Archive view) | Preview selected entry inside UniFile |
| `Ctrl + O` | Open file dialog |
| `Ctrl + S` | Save active text, code, or spreadsheet |
| `Ctrl + W` | Close active tab |

## Build from Source

Requires Rust (`x86_64-pc-windows-gnu` with MinGW-w64 `windres`/`gcc`, or MSVC toolchain) and Windows 10/11 WebView2 Runtime (preinstalled on Windows 11).

```powershell
cargo build --release
```

For video/audio conversion and `.mkv`/`.avi` streaming, ensure `ffmpeg.exe` is in `PATH` or placed next to `unifile.exe`.

---

## Русская версия

**UniFile** — минималистичный универсальный просмотрщик, лёгкий редактор, быстрый предпросмотр по Пробелу и конвертер файлов для Windows 11 на **Rust + WebView2**. Размер бинарника — **~3.2 МБ**.

### Основные возможности

- **Открывает почти всё**: `.txt`, `.md`, код, `.json`/`.yaml`, таблицы (`.xlsx`, `.xls`, `.ods`, `.csv`, `.tsv`), документы (`.pdf`, `.docx`, старый `.doc` Word 97–2003, `.epub`, `.fb2`, `.rtf`), картинки (`.png`, `.jpg`, `.webp`, `.gif`, `.bmp`, `.ico`, `.svg`), видео/аудио и архивы (`.zip`, `.tar`, `.tar.gz`).
- **Моментальный предпросмотр по Пробелу (Quick Look)**: зажмите `Space` на выделенном файле или папке в Проводнике — появится окно предпросмотра; отпустите `Space` — окно сразу скроется.
- **Конвертер как в 7-Zip**: кнопка **«Конвертировать»** внутри окна + подменю в контекстном меню Windows (ПКМ по любому файлу → `UniFile`) + CLI `unifile --convert mp3 video.mp4`.
- **Работа в трее и автозапуск**: при закрытии окно сворачивается в трей (быстрый просмотр по Пробелу продолжает работать), поддерживается автозапуск с Windows и добавление в `PATH`.
- **Автоопределение русских кодировок**: корректно читает `UTF-8`, `UTF-16` и `Windows-1251` без кракозябр.

### Установка из релизов

1. Скачайте `UniFile-v0.1.0-win64.zip` из раздела [Releases](https://github.com/Gl1ch5/unifile/releases) и распакуйте в удобную папку.
2. Запустите `unifile.exe`.
3. В **Настройках** (правый верхний угол) включите нужные опции: контекстное меню Windows, автозапуск в трее и добавление в `PATH`.
4. *(Опционально)* Для конвертации видео/аудио положите `ffmpeg.exe` рядом с `unifile.exe` или добавьте `ffmpeg` в `PATH`.
