#[cfg(target_os = "macos")]
mod accessibility;
#[cfg(target_os = "macos")]
mod clipboard;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
mod panel;

use crate::providers::TranslationProfile;
use serde::Deserialize;
#[cfg(target_os = "macos")]
use tauri::Manager;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
struct Labels {
    translate: String,
    translating: String,
    failed: String,
    selection_failed: String,
    retry: String,
    copy: String,
    target_language: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum Theme {
    Light,
    Dark,
    System,
}

#[derive(Deserialize)]
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
struct Language {
    value: String,
    label: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) struct Configuration {
    profile: TranslationProfile,
    target: String,
    theme: Theme,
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
    #[cfg(not(target_os = "macos"))]
    {
        let _ = configuration;
        Ok(())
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

#[tauri::command]
pub(crate) async fn read_clipboard_for_translation(
    window: tauri::WebviewWindow,
) -> Result<Option<String>, String> {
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
    return clipboard::read_for_watcher(read);
    #[cfg(not(target_os = "macos"))]
    read().map(Some)
}
