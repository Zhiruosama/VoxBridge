use crate::speech::{default_send_volume, MAX_SEND_VOLUME};
use serde::{Deserialize, Serialize};
use std::sync::Mutex;
use tauri::{Emitter, Manager};

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VoiceSnapshot {
    version: u64,
    phase: String,
    level: f64,
    mode: String,
    enabled: bool,
    target_language: String,
    #[serde(default = "normal_speed")]
    speed: f64,
    #[serde(default = "default_send_volume")]
    send_volume: u16,
    error: String,
    draft: String,
    #[serde(default)]
    submission: Option<Submission>,
    #[serde(default)]
    queue: QueueSnapshot,
}
#[derive(Clone, Deserialize, Serialize)]
struct Submission {
    id: String,
    accepted: bool,
    error: String,
}
#[derive(Clone, Default, Deserialize, Serialize)]
struct QueueSnapshot {
    paused: bool,
    items: Vec<QueueItem>,
}
#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct QueueItem {
    #[serde(default)]
    target_language: String,
    id: String,
    text: String,
    status: String,
    error: String,
    active: bool,
}
fn normal_speed() -> f64 {
    1.0
}
impl Default for VoiceSnapshot {
    fn default() -> Self {
        Self {
            version: 0,
            phase: "idle".into(),
            level: 0.0,
            mode: "dictate".into(),
            enabled: false,
            target_language: "英语".into(),
            speed: 1.0,
            send_volume: default_send_volume(),
            error: String::new(),
            draft: String::new(),
            submission: None,
            queue: QueueSnapshot::default(),
        }
    }
}
#[derive(Default)]
pub struct OverlayVoiceState(Mutex<VoiceSnapshot>);
#[derive(Clone, Deserialize, Serialize)]
#[serde(tag = "action", rename_all = "camelCase")]
pub enum VoiceRequest {
    Start,
    Finish,
    Cancel,
    Stop,
    TogglePlayback {
        id: String,
    },
    Discard,
    EditorDraft {
        revision: u64,
        text: String,
    },
    Send {
        text: String,
        #[serde(default, rename = "requestId")]
        request_id: Option<String>,
    },
    Speed {
        speed: f64,
    },
    SendVolume {
        volume: u16,
    },
    SubtitleContent {
        bilingual: bool,
    },
    QueuePause,
    QueueResume,
    QueueCancel {
        id: String,
    },
    QueueRetry {
        id: String,
    },
    QueueEdit {
        id: String,
        text: String,
    },
}
fn validate(state: &VoiceSnapshot) -> Result<(), String> {
    if state
        .submission
        .as_ref()
        .is_some_and(|value| !valid_submission_id(&value.id) || value.error.chars().count() > 400)
    {
        return Err("悬浮窗发送确认无效。".into());
    }
    if state.queue.items.len() > 10
        || state.queue.items.iter().any(|item| {
            item.target_language.chars().count() > 32
                || item.id.len() > 128
                || item.text.chars().count() > 2000
                || item.status.len() > 32
                || item.error.chars().count() > 400
        })
    {
        return Err("发送队列状态无效。".into());
    }
    if state.version == 0
        || state.version > 9_007_199_254_740_991
        || !state.speed.is_finite()
        || !(0.5..=2.0).contains(&state.speed)
        || state.send_volume > MAX_SEND_VOLUME
        || !state.level.is_finite()
        || !(0.0..=1.0).contains(&state.level)
        || !matches!(state.mode.as_str(), "dictate" | "send")
        || !matches!(
            state.phase.as_str(),
            "idle"
                | "starting"
                | "recording"
                | "recognizing"
                | "cancelling"
                | "waitingDevice"
                | "detecting"
                | "translating"
                | "synthesizing"
                | "decoding"
                | "playing"
                | "playbackPaused"
                | "stopping"
        )
        || state.target_language.chars().count() > 32
        || state.error.chars().count() > 400
        || state.draft.chars().count() > 6000
    {
        return Err("悬浮窗语音状态无效。".into());
    }
    Ok(())
}
fn valid_submission_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 128 && id.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
}
fn validate_request(label: &str, request: &VoiceRequest) -> Result<(), String> {
    if label != "subtitle" {
        return Err("此操作仅限字幕窗。".into());
    }
    match request {
        VoiceRequest::EditorDraft { revision, text }
            if !(1..=9_007_199_254_740_991).contains(revision) || text.chars().count() > 6000 =>
        {
            return Err("悬浮窗草稿无效。".into())
        }
        VoiceRequest::TogglePlayback { id }
        | VoiceRequest::QueueCancel { id }
        | VoiceRequest::QueueRetry { id }
        | VoiceRequest::QueueEdit { id, .. }
            if id.is_empty() || id.len() > 128 =>
        {
            return Err("队列标识无效。".into())
        }
        VoiceRequest::QueueEdit { text, .. }
            if text.trim().is_empty() || text.chars().count() > 2000 =>
        {
            return Err("请输入 1–2000 字的内容。".into())
        }
        VoiceRequest::SendVolume { volume } if *volume > MAX_SEND_VOLUME => {
            return Err("发送音量应在 0–200% 之间。".into())
        }
        _ => {}
    }
    if let VoiceRequest::Speed { speed } = request {
        if !speed.is_finite() || !(0.5..=2.0).contains(speed) {
            return Err("语速应在 0.5–2.0 倍之间。".into());
        }
    }
    if let VoiceRequest::Send { text, request_id } = request {
        if text.trim().is_empty()
            || text.chars().count() > 2000
            || request_id
                .as_ref()
                .is_some_and(|id| !valid_submission_id(id))
        {
            return Err("请输入 1–2000 字的内容。".into());
        }
    }
    Ok(())
}
#[tauri::command]
pub fn publish_overlay_voice(
    window: tauri::WebviewWindow,
    state: VoiceSnapshot,
    shared: tauri::State<'_, OverlayVoiceState>,
) -> Result<(), String> {
    super::require_main(window.label())?;
    validate(&state)?;
    let mut current = shared.0.lock().map_err(|_| "悬浮窗语音状态不可用。")?;
    if state.version <= current.version {
        return Ok(());
    }
    *current = state.clone();
    drop(current);
    window
        .app_handle()
        .emit_to("subtitle", "overlay-voice-state", &state)
        .map_err(|_| "无法同步悬浮窗语音状态。".into())
}
#[tauri::command]
pub fn read_overlay_voice(
    shared: tauri::State<'_, OverlayVoiceState>,
) -> Result<VoiceSnapshot, String> {
    shared
        .0
        .lock()
        .map(|value| value.clone())
        .map_err(|_| "悬浮窗语音状态不可用。".into())
}
#[tauri::command]
pub fn overlay_voice_action(
    window: tauri::WebviewWindow,
    request: VoiceRequest,
) -> Result<(), String> {
    validate_request(window.label(), &request)?;
    window
        .app_handle()
        .emit_to("main", "overlay-voice-request", &request)
        .map_err(|_| "主窗口未就绪，请重新打开软件。".into())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn send_acknowledgement_round_trip_keeps_request_identity_and_bounds() {
        let request: VoiceRequest = serde_json::from_value(serde_json::json!({
            "action": "send", "text": "你好", "requestId": "send-test-1"
        }))
        .unwrap();
        assert!(
            matches!(&request, VoiceRequest::Send { request_id: Some(id), .. } if id == "send-test-1")
        );
        assert_eq!(
            serde_json::to_value(request).unwrap()["requestId"],
            "send-test-1"
        );
        let mut state = VoiceSnapshot {
            version: 1,
            submission: Some(Submission {
                id: "send-test-1".into(),
                accepted: true,
                error: String::new(),
            }),
            ..Default::default()
        };
        assert!(validate(&state).is_ok());
        let encoded = serde_json::to_value(&state).unwrap();
        assert_eq!(encoded["submission"]["accepted"], true);
        state.submission.as_mut().unwrap().error = "错".repeat(401);
        assert!(validate(&state).is_err());
        for id in ["", "invalid/id"] {
            let request = VoiceRequest::Send {
                text: "你好".into(),
                request_id: Some(id.into()),
            };
            assert!(validate_request("subtitle", &request).is_err());
        }
    }
    #[test]
    fn editor_drafts_accept_clears_and_reject_unbounded_or_untrusted_updates() {
        for (revision, size, valid) in [
            (1, 0, true),
            (2, 6000, true),
            (3, 6001, false),
            (0, 1, false),
            (9_007_199_254_740_992_u64, 1, false),
        ] {
            let data = serde_json::json!({
                "action": "editorDraft", "revision": revision, "text": "文".repeat(size)
            });
            let request: VoiceRequest = serde_json::from_value(data).unwrap();
            assert_eq!(validate_request("subtitle", &request).is_ok(), valid);
            assert!(validate_request("main", &request).is_err());
        }
    }
    #[test]
    fn only_subtitle_can_request_a_boolean_content_toggle() {
        for bilingual in [true, false] {
            let value = serde_json::json!({"action":"subtitleContent", "bilingual":bilingual});
            let request: VoiceRequest = serde_json::from_value(value.clone()).unwrap();
            assert!(validate_request("subtitle", &request).is_ok());
            assert!(validate_request("main", &request).is_err());
            assert_eq!(serde_json::to_value(request).unwrap(), value);
        }
        assert!(serde_json::from_value::<VoiceRequest>(
            serde_json::json!({"action":"subtitleContent","bilingual":"yes"})
        )
        .is_err());
    }
    #[test]
    fn only_subtitle_can_request_voice_and_text_is_bounded() {
        assert!(validate_request("main", &VoiceRequest::Start).is_err());
        assert!(validate_request("subtitle", &VoiceRequest::Start).is_ok());
        for text in [String::new(), " ".into(), "a".repeat(2001)] {
            assert!(validate_request(
                "subtitle",
                &VoiceRequest::Send {
                    text,
                    request_id: None
                }
            )
            .is_err());
        }
        assert!(validate_request(
            "subtitle",
            &VoiceRequest::Send {
                text: "你好".into(),
                request_id: None
            }
        )
        .is_ok());
    }
    #[test]
    fn speed_changes_require_subtitle_origin_and_valid_bounds() {
        assert!(validate_request("main", &VoiceRequest::Speed { speed: 1.25 }).is_err());
        for speed in [0.5, 1.25, 2.0] {
            assert!(validate_request("subtitle", &VoiceRequest::Speed { speed }).is_ok());
        }
        for speed in [0.49, 2.01, f64::NAN, f64::INFINITY] {
            assert!(validate_request("subtitle", &VoiceRequest::Speed { speed }).is_err());
            assert!(validate(&VoiceSnapshot {
                version: 1,
                speed,
                ..Default::default()
            })
            .is_err());
        }
    }
    #[test]
    fn send_volume_requires_subtitle_origin_and_a_bounded_percentage() {
        for volume in [0, 100, 200] {
            let request: VoiceRequest = serde_json::from_value(
                serde_json::json!({ "action": "sendVolume", "volume": volume }),
            )
            .unwrap();
            assert!(validate_request("subtitle", &request).is_ok());
            assert!(validate_request("main", &request).is_err());
        }
        assert!(validate_request("subtitle", &VoiceRequest::SendVolume { volume: 201 }).is_err());
        assert!(validate(&VoiceSnapshot {
            version: 1,
            send_volume: 201,
            ..Default::default()
        })
        .is_err());
    }
    #[test]
    fn voice_state_rejects_invalid_progress_and_unbounded_content() {
        let mut state = VoiceSnapshot {
            version: 1,
            ..Default::default()
        };
        assert!(validate(&state).is_ok());
        state.level = f64::NAN;
        assert!(validate(&state).is_err());
        state.level = 0.5;
        state.phase = "unknown".into();
        assert!(validate(&state).is_err());
        state.phase = "recording".into();
        state.draft = "a".repeat(6001);
        assert!(validate(&state).is_err());
    }
}
