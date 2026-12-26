#[cfg(target_os = "macos")]
mod accessibility;
#[cfg(target_os = "macos")]
mod clipboard;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
mod panel;
#[cfg(target_os = "windows")]
pub(crate) mod windows;

use crate::providers::TranslationProfile;
use serde::Deserialize;
#[cfg(any(target_os = "macos", target_os = "windows"))]
use tauri::Manager;

#[derive(Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct Labels {
    translate: String,
    translating: String,
    failed: String,
    selection_failed: String,
    retry: String,
    copy: String,
    target_language: String,
    close: String,
    result: String,
    copy_result: String,
    copied: String,
    copy_failed: String,
}

#[derive(Deserialize, serde::Serialize)]
#[serde(rename_all = "lowercase")]
enum Theme {
    Light,
    Dark,
    System,
}

#[derive(Deserialize, serde::Serialize)]
struct Language {
    value: String,
    label: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(not(any(target_os = "macos", target_os = "windows")), allow(dead_code))]
pub(crate) struct Configuration {
    profile: TranslationProfile,
    target: String,
    theme: Theme,
    #[cfg(target_os = "windows")]
    opacity: f64,
    languages: Vec<Language>,
    labels: Labels,
}

#[tauri::command]
pub(crate) async fn configure_selection_translation(
    window: tauri::WebviewWindow,
    configuration: Option<Configuration>,
) -> Result<(), String> {
    if window.label() != "main" {
        return Err("此操作仅限主窗口。".into());
    }
    #[cfg(target_os = "macos")]
    {
        let app = window.app_handle().clone();
        let (tx, rx) = tokio::sync::oneshot::channel();
        window
            .run_on_main_thread(move || {
                let _ = tx.send(macos::configure(app, configuration));
            })
            .map_err(|e| e.to_string())?;
        rx.await.map_err(|e| e.to_string())?
    }
    #[cfg(target_os = "windows")]
    return windows::configure(window.app_handle(), configuration).await;
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let _ = configuration;
        Ok(())
    }
}

#[tauri::command]
pub(crate) fn selection_panel_action(
    window: tauri::WebviewWindow,
    action: serde_json::Value,
) -> Result<(), String> {
    if window.label() != "selection" {
        return Err("此操作仅限划词窗口。".into());
    }
    #[cfg(target_os = "windows")]
    return windows::action(window.app_handle(), action);
    #[cfg(not(target_os = "windows"))]
    {
        let _ = action;
        Err("此平台不支持划词窗口。".into())
    }
}

#[tauri::command]
pub(crate) fn selection_translation_access(
    window: tauri::WebviewWindow,
    open_settings: bool,
) -> Result<bool, String> {
    if window.label() != "main" {
        return Err("此操作仅限主窗口。".into());
    }
    #[cfg(target_os = "macos")]
    return macos::access(open_settings);
    #[cfg(not(target_os = "macos"))]
    {
        let _ = open_settings;
        Ok(false)
    }
}

#[derive(serde::Serialize)]
pub(crate) struct ClipboardSample {
    sequence: Option<i64>,
    // Empty text establishes a non-text baseline. None means reading failed.
    text: Option<String>,
}

fn sample_clipboard(
    previous_sequence: Option<i64>,
    sequence: impl Fn() -> Option<i64>,
    has_text: impl FnOnce() -> bool,
    read: impl FnOnce() -> Result<String, String>,
) -> Option<ClipboardSample> {
    let before = sequence();
    if before.is_some() && previous_sequence == before {
        return None;
    }
    let text = if has_text() {
        read().ok()
    } else {
        Some(String::new())
    };
    // A write raced the read. Keep the initial sequence and try again.
    Some(ClipboardSample {
        sequence: before,
        text: if before == sequence() { text } else { None },
    })
}

#[tauri::command]
pub(crate) async fn read_clipboard_for_translation(
    window: tauri::WebviewWindow,
    previous_sequence: Option<i64>,
) -> Result<Option<ClipboardSample>, String> {
    use tauri_plugin_clipboard_manager::ClipboardExt;
    if window.label() != "main" {
        return Err("此操作仅限主窗口。".into());
    }
    let read = || {
        window
            .clipboard()
            .read_text()
            .map_err(|error| error.to_string())
    };
    #[cfg(target_os = "macos")]
    return Ok(clipboard::read_for_watcher(previous_sequence, read));
    #[cfg(target_os = "windows")]
    {
        use ::windows::Win32::System::{
            DataExchange::{GetClipboardSequenceNumber, IsClipboardFormatAvailable},
            Ole::CF_UNICODETEXT,
        };
        return Ok(sample_clipboard(
            previous_sequence,
            || {
                let n = unsafe { GetClipboardSequenceNumber() };
                (n != 0).then_some(n.into())
            },
            || unsafe { IsClipboardFormatAvailable(CF_UNICODETEXT.0.into()).is_ok() },
            read,
        ));
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    Ok(sample_clipboard(previous_sequence, || None, || true, read))
}

#[cfg(test)]
mod tests {
    use super::sample_clipboard;
    use std::cell::Cell;

    #[test]
    fn clipboard_samples_distinguish_unchanged_nontext_failed_and_racing_reads() {
        let version = Cell::new(7);
        let sequence = || Some(version.get());
        assert!(sample_clipboard(Some(7), sequence, || panic!(), || panic!()).is_none());
        let empty = sample_clipboard(None, sequence, || false, || panic!()).unwrap();
        assert_eq!(empty.text.as_deref(), Some(""));
        let failed = sample_clipboard(None, sequence, || true, || Err("busy".into())).unwrap();
        assert_eq!(failed.sequence, Some(7));
        assert_eq!(failed.text, None);
        let raced = sample_clipboard(
            None,
            sequence,
            || true,
            || {
                version.set(8);
                Ok("stale".into())
            },
        )
        .unwrap();
        assert_eq!(raced.sequence, Some(7));
        assert_eq!(raced.text, None);
        let new = sample_clipboard(Some(7), sequence, || true, || Ok("new".into())).unwrap();
        assert_eq!(new.sequence, Some(8));
        assert_eq!(new.text.as_deref(), Some("new"));
    }
}
