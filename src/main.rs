#![windows_subsystem = "windows"]

use arboard::Clipboard;
use enigo::{Direction, Enigo, Key, Keyboard, Settings};
use mameo::microphone::{self, Microphone, DEFAULT_DEVICE};
use mameo::{get_base_dir, is_noise_transcription, load_transcription_prompt, Config};
use muda::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};
use rdev::{listen, Event, EventType, Key as RKey};
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, RwLock};
use std::thread;
use std::time::Instant;
use tray_icon::{Icon, TrayIconBuilder};

mod audio_capture;
use audio_capture::Command as CaptureCommand;

#[cfg(windows)]
use windows::core::PCWSTR;
#[cfg(windows)]
use windows::Win32::Foundation::HWND;
#[cfg(windows)]
use windows::Win32::System::Threading::{
    CreateMutexW, OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION,
};
#[cfg(windows)]
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, GetForegroundWindow, GetMessageW, GetWindowThreadProcessId, KillTimer,
    MessageBoxW, SetTimer, TranslateMessage, MB_ICONWARNING, MB_OK, MB_SETFOREGROUND, MSG,
    WM_TIMER,
};

fn load_or_create_config(base_dir: &Path) -> Config {
    Config::load_or_create(base_dir)
}

#[cfg(windows)]
fn get_active_process_name() -> Option<String> {
    unsafe {
        let hwnd: HWND = GetForegroundWindow();
        if hwnd.is_invalid() || hwnd.0.is_null() {
            return None;
        }
        let mut pid: u32 = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == 0 {
            return None;
        }

        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 1024];
        let mut size = buf.len() as u32;

        let res = QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            windows::core::PWSTR(buf.as_mut_ptr()),
            &mut size,
        );
        let _ = windows::Win32::Foundation::CloseHandle(handle);

        if res.is_ok() && size > 0 {
            let full_path = String::from_utf16_lossy(&buf[..size as usize]);
            Path::new(&full_path)
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
        } else {
            None
        }
    }
}

#[cfg(not(windows))]
fn get_active_process_name() -> Option<String> {
    None
}

// 16x16 のミニマムな赤丸アイコンをインメモリ生成
fn create_default_icon() -> Icon {
    let width = 16;
    let height = 16;
    let mut rgba = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        for x in 0..width {
            let dx = x as f32 - 7.5;
            let dy = y as f32 - 7.5;
            let dist_sq = dx * dx + dy * dy;
            if dist_sq <= 36.0 {
                // 赤色ドット（マイク録音・常駐のシンボル）
                rgba.extend_from_slice(&[220, 50, 50, 255]);
            } else {
                rgba.extend_from_slice(&[0, 0, 0, 0]);
            }
        }
    }
    Icon::from_rgba(rgba, width, height).expect("Failed to create tray icon")
}

// 関連付けられた既定エディタで開く
fn open_file(path: &Path) {
    let _ = std::process::Command::new("cmd")
        .args(["/c", "start", "", &path.to_string_lossy()])
        .spawn();
}

/// ファイルの mtime を取得（存在しない場合は None）。
fn file_mtime(path: &Path) -> Option<std::time::SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

fn trigger_key(config: &Config) -> RKey {
    match config.trigger_key.to_ascii_lowercase().as_str() {
        "rightcontrol" | "rcontrol" => RKey::ControlRight,
        "rightshift" | "rshift" => RKey::ShiftRight,
        _ => RKey::AltGr,
    }
}

/// GUI (mameo-config.exe) を起動する。tab は設定タブ指定。
/// exe が無い場合はフォールバック (config.toml を既定エディタで開く)。
///
/// GUI は自己 exe (mameo.exe) と同じディレクトリを優先して探す。
fn launch_gui_or_editor(base_dir: &Path, tab: Option<&str>, fallback: &Path) {
    let mut gui_dirs: Vec<PathBuf> = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            gui_dirs.push(dir.to_path_buf());
        }
    }
    gui_dirs.push(base_dir.to_path_buf());

    for dir in &gui_dirs {
        let gui_exe = dir.join("mameo-config.exe");
        if gui_exe.exists() {
            let mut cmd = std::process::Command::new(&gui_exe);
            if let Some(t) = tab {
                cmd.arg(t);
            }
            let _ = cmd.spawn();
            return;
        }
    }
    open_file(fallback);
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Windows 多重起動防止ガード
    #[cfg(windows)]
    unsafe {
        use windows::Win32::Foundation::GetLastError;
        let mutex_name: Vec<u16> = "Global\\mameo_single_instance_mutex\0"
            .encode_utf16()
            .collect();
        let _ = CreateMutexW(None, true, PCWSTR(mutex_name.as_ptr()));
        if GetLastError().0 == 183 {
            // ERROR_ALREADY_EXISTS
            return Ok(());
        }
    }

    let base_dir = get_base_dir()?;
    let config = Arc::new(RwLock::new(load_or_create_config(&base_dir)));
    // 初回起動時に指示ファイルを用意する。読み取り不可なら既定の本文を使う。
    let _ = load_transcription_prompt(&base_dir, &config.read().unwrap().llm_prompt_file);

    // --- タスクトレイメニューの構築 ---
    let tray_menu = Menu::new();
    let item_open_config = MenuItem::new("設定を開く", true, None);
    let item_open_folder = MenuItem::new("設定フォルダを開く", true, None);
    let item_reload = MenuItem::new("設定の再読み込み", true, None);
    let item_microphone = Submenu::new("入力マイク", true);
    let item_exit = MenuItem::new("終了 (Exit)", true, None);

    let _ = tray_menu.append(&item_open_config);
    let _ = tray_menu.append(&item_open_folder);
    let _ = tray_menu.append(&item_reload);
    let _ = tray_menu.append(&item_microphone);
    let _ = tray_menu.append(&PredefinedMenuItem::separator());
    let _ = tray_menu.append(&item_exit);

    let tray_icon = TrayIconBuilder::new()
        .with_menu(Box::new(tray_menu))
        .with_tooltip("mameo - 音声入力")
        .with_icon(create_default_icon())
        .build()?;

    let host = cpal::default_host();
    let config_path = base_dir.join("config.toml");
    let mut last_config_mtime = file_mtime(&config_path);
    let mut menu_devices = Vec::new();
    let mut microphone_items = Vec::new();
    let mut selected = config.read().unwrap().microphone_device.clone();
    refresh_microphone_menu(
        &host,
        &item_microphone,
        &selected,
        &mut menu_devices,
        &mut microphone_items,
    );

    let (send_capture, receive_capture) = mpsc::channel();
    let (send_status, receive_status) = mpsc::channel();
    let capture_config = Arc::clone(&config);
    let capture_base = base_dir.clone();
    let capture_worker = thread::spawn(move || {
        audio_capture::run(receive_capture, capture_config, capture_base, send_status);
    });

    let keyboard_config = Arc::clone(&config);
    let keyboard_capture = send_capture.clone();
    let initial_key = trigger_key(&config.read().unwrap());
    thread::spawn(move || {
        let mut held_key = None;
        let mut target_key = initial_key;
        let _ = listen(move |event: Event| {
            if let Some(key) = held_key {
                if event.event_type == EventType::KeyRelease(key) {
                    held_key = None;
                    let _ = keyboard_capture.send(CaptureCommand::Release(Instant::now()));
                }
                return;
            }
            if let EventType::KeyPress(key) = event.event_type {
                if let Ok(config) = keyboard_config.try_read() {
                    target_key = trigger_key(&config);
                }
                if key == target_key {
                    held_key = Some(key);
                    let _ = keyboard_capture.send(CaptureCommand::Start);
                }
            }
        });
    });

    let menu_channel = MenuEvent::receiver();
    let warning_open = Arc::new(AtomicBool::new(false));
    let mut capture_issue = None;
    let mut last_issue = None;
    let mut last_warning = None;

    unsafe {
        // A thread timer also wakes the loop when the tray is untouched.
        let timer = SetTimer(None, 0, 1000, None);
        if timer == 0 {
            let error = windows::core::Error::from_win32();
            let _ = send_capture.send(CaptureCommand::Exit);
            let _ = capture_worker.join();
            return Err(error.into());
        }
        let mut msg = MSG::default();
        'events: while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);

            let mut refresh = msg.message == WM_TIMER && msg.wParam.0 == timer;
            for event in menu_channel.try_iter() {
                if event.id == item_open_config.id() {
                    launch_gui_or_editor(&base_dir, None, &config_path);
                } else if event.id == item_open_folder.id() {
                    open_file(&base_dir);
                } else if event.id == item_reload.id() {
                    let updated = load_or_create_config(&base_dir);
                    *config.write().unwrap() = updated;
                    let _ = send_capture.send(CaptureCommand::Refresh);
                    refresh = true;
                } else if event.id == item_exit.id() {
                    break 'events;
                } else if let Some((_, device)) = microphone_items
                    .iter()
                    .find(|(item, _)| event.id == item.id())
                {
                    match microphone::save_selection(&config_path, device) {
                        Ok(()) => {
                            config.write().unwrap().microphone_device.clone_from(device);
                            let _ = send_capture.send(CaptureCommand::Refresh);
                        }
                        Err(error) => {
                            notify_warning(
                                format!("マイクの選択を保存できませんでした。\n{error}"),
                                &warning_open,
                            );
                        }
                    }
                    refresh = true;
                }
            }

            if refresh {
                let modified = file_mtime(&config_path);
                if modified != last_config_mtime {
                    if let Some(updated) = std::fs::read_to_string(&config_path)
                        .ok()
                        .and_then(|text| toml::from_str::<Config>(&text).ok())
                    {
                        *config.write().unwrap() = updated;
                        last_config_mtime = modified;
                        let _ = send_capture.send(CaptureCommand::Refresh);
                    }
                }
                selected = config.read().unwrap().microphone_device.clone();
                let missing = refresh_microphone_menu(
                    &host,
                    &item_microphone,
                    &selected,
                    &mut menu_devices,
                    &mut microphone_items,
                );
                for issue in receive_status.try_iter() {
                    capture_issue = issue;
                }
                let issue = if missing {
                    capture_issue = None;
                    Some("選択したマイクが見つかりません。接続を確認してください。".to_owned())
                } else {
                    capture_issue.clone()
                };
                if issue != last_issue {
                    let tooltip = if issue.is_some() {
                        "mameo - マイクを確認してください"
                    } else {
                        "mameo - 音声入力"
                    };
                    let _ = tray_icon.set_tooltip(Some(tooltip));
                    last_issue.clone_from(&issue);
                }
                if issue != last_warning {
                    if let Some(message) = issue.as_ref() {
                        if notify_warning(message.clone(), &warning_open) {
                            last_warning = issue;
                            capture_issue = None;
                        }
                    } else {
                        last_warning = None;
                    }
                }
            }
        }
        let _ = KillTimer(None, timer);
    }

    let _ = send_capture.send(CaptureCommand::Exit);
    let _ = capture_worker.join();
    Ok(())
}

fn refresh_microphone_menu(
    host: &cpal::Host,
    menu: &Submenu,
    selected: &str,
    known: &mut Vec<Microphone>,
    items: &mut Vec<(CheckMenuItem, String)>,
) -> bool {
    let devices = microphone::microphones(host, selected);
    let missing = devices
        .last()
        .is_some_and(|device| device.id == selected && !device.connected);
    if *known != devices {
        for (item, _) in items.drain(..) {
            let _ = menu.remove(&item);
        }
        for device in &devices {
            let item = CheckMenuItem::new(
                device.to_string(),
                device.connected,
                device.id == selected,
                None,
            );
            let _ = menu.append(&item);
            items.push((item, device.id.clone()));
        }
        *known = devices;
    } else {
        for (item, id) in items {
            item.set_checked(id == selected);
        }
    }
    missing && selected != DEFAULT_DEVICE
}

fn notify_warning(message: String, open: &Arc<AtomicBool>) -> bool {
    if open.swap(true, Ordering::AcqRel) {
        return false;
    }
    let open = Arc::clone(open);
    thread::spawn(move || {
        let message: Vec<u16> = message.encode_utf16().chain([0]).collect();
        unsafe {
            MessageBoxW(
                None,
                PCWSTR(message.as_ptr()),
                windows::core::w!("mameo"),
                MB_OK | MB_ICONWARNING | MB_SETFOREGROUND,
            );
        }
        open.store(false, Ordering::Release);
    });
    true
}

/// 明示的に有効化した場合だけ保存。API キーやプロンプトは記録しない。
fn save_diagnostic_audio(base: &Path, wav: &[u8]) -> Option<PathBuf> {
    let result = (|| -> std::io::Result<PathBuf> {
        let dir = base.join("diagnostics");
        std::fs::create_dir_all(&dir)?;
        let id = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(std::io::Error::other)?
            .as_nanos();
        let path = dir.join(format!("{}-{id}.wav", std::process::id()));
        use std::io::Write;
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)?
            .write_all(wav)?;
        Ok(path)
    })();
    match result {
        Ok(path) => Some(path),
        Err(error) => {
            eprintln!("Cannot save diagnostic audio: {error}");
            None
        }
    }
}

fn save_diagnostic_text(
    path: &Path,
    raw: &str,
    config: &Config,
    discarded: bool,
    timing: Option<&serde_json::Value>,
) {
    let data = serde_json::json!({
        "raw_text": raw,
        "language": config.language,
        "provider": config.transcription_provider,
        "model": match config.transcription_provider.trim().to_ascii_lowercase().as_str() {
            "gemini" => &config.gemini_model,
            "soniox" => &config.soniox_model,
            _ => &config.groq_model,
        },
        "discarded": discarded,
        "timing": timing,
    });
    let result = serde_json::to_vec_pretty(&data)
        .map_err(std::io::Error::other)
        .and_then(|bytes| std::fs::write(path.with_extension("json"), bytes));
    if let Err(error) = result {
        eprintln!("Cannot save diagnostic text: {error}");
    }
}

fn deliver_transcription(
    text: String,
    request_config: &Config,
    paste_config: &RwLock<Config>,
    diagnostic: Option<&Path>,
    timing: Option<&serde_json::Value>,
) {
    if is_noise_transcription(&text) {
        if let Some(path) = diagnostic {
            save_diagnostic_text(path, &text, request_config, true, timing);
        }
        return;
    }
    if let Some(path) = diagnostic {
        save_diagnostic_text(path, &text, request_config, false, timing);
    }
    if !text.trim().is_empty() {
        let config = paste_config.read().unwrap().clone();
        dispatch_paste(text.trim(), &config);
    }
}

fn dispatch_paste(text: &str, config: &Config) {
    let active_proc = get_active_process_name().unwrap_or_default().to_lowercase();
    let mut paste_mode = config.default_paste_mode.as_str();

    for rule in &config.app_rules {
        if rule.process_name.to_lowercase() == active_proc {
            paste_mode = &rule.paste_mode;
            break;
        }
    }

    let mut clipboard = match Clipboard::new() {
        Ok(c) => c,
        Err(_) => return,
    };
    let prev_clip = clipboard.get_text().unwrap_or_default();
    let _ = clipboard.set_text(text);

    match paste_mode {
        "copy_only" => {
            // Emacs などの場合はクリップボードに格納したまま保持
        }
        "ctrl_y" => {
            if let Ok(mut enigo) = Enigo::new(&Settings::default()) {
                let _ = enigo.key(Key::Control, Direction::Press);
                let _ = enigo.key(Key::Unicode('y'), Direction::Click);
                let _ = enigo.key(Key::Control, Direction::Release);
            }
            if config.restore_clipboard {
                thread::sleep(std::time::Duration::from_millis(200));
                let _ = clipboard.set_text(prev_clip);
            }
        }
        _ => {
            if let Ok(mut enigo) = Enigo::new(&Settings::default()) {
                let _ = enigo.key(Key::Control, Direction::Press);
                let _ = enigo.key(Key::Unicode('v'), Direction::Click);
                let _ = enigo.key(Key::Control, Direction::Release);
            }
            if config.restore_clipboard {
                thread::sleep(std::time::Duration::from_millis(200));
                let _ = clipboard.set_text(prev_clip);
            }
        }
    }
}

fn samples_to_wav(
    samples: &[f32],
    sample_rate: u32,
) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let mut cursor = Cursor::new(Vec::new());
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut writer = hound::WavWriter::new(&mut cursor, spec)?;
    for sample in samples {
        let val = (sample.clamp(-1.0, 1.0) * i16::MAX as f32) as i16;
        writer.write_sample(val)?;
    }
    writer.finalize()?;
    Ok(cursor.into_inner())
}
