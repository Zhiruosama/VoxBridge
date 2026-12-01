use super::{append_audio, provider_status, SpeechProfile, MAX_AUDIO};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde::Deserialize;
use serde_json::json;
use std::{borrow::Cow, time::Duration};

pub(super) const ADAPTER: &str = "doubao_tts_http";
const MAX_EVENT_BYTES: usize = MAX_AUDIO.div_ceil(3) * 4 + 1024;

pub(super) fn set_voice_path(url: &mut url::Url, voice: &str) -> Result<(), String> {
    if matches!(voice, "." | "..") {
        return Err("请输入音色 ID。".into());
    }
    url.path_segments_mut()
        .map_err(|_| "API 地址无效。")?
        .pop_if_empty()
        .push(voice)
        .push("streaming");
    Ok(())
}

fn language_code(language: Option<&str>) -> Result<&'static str, String> {
    Ok(match language {
        None => "auto",
        Some("简体中文") => "zh",
        Some("英语") => "en",
        Some("日语") => "ja",
        Some("韩语") => "ko",
        Some("西班牙语") => "es",
        Some("印尼语") => "id",
        Some("粤语") => "yue",
        Some("芬兰语") => "fi",
        Some("俄语") => "ru",
        Some("德语") => "de",
        _ => return Err("不支持所选语音语言。".into()),
    })
}

#[derive(Deserialize)]
#[serde(tag = "event", rename_all = "lowercase")]
enum Event<'a> {
    Audio {
        #[serde(borrow)]
        audio: Cow<'a, str>,
    },
    Final {
        is_final: bool,
        reason: String,
    },
    Error,
    #[serde(other)]
    Other,
}

fn receive_event(line: &[u8], audio: &mut Vec<u8>) -> Result<bool, String> {
    if line.iter().all(u8::is_ascii_whitespace) {
        return Ok(false);
    }
    match serde_json::from_slice(line).map_err(|_| "语音服务返回了无效消息。")? {
        Event::Audio { audio: encoded } => {
            let bytes = STANDARD
                .decode(encoded.as_bytes())
                .map_err(|_| "语音服务返回了无效音频编码。")?;
            append_audio(audio, &bytes)?;
            Ok(false)
        }
        Event::Final {
            is_final: true,
            reason,
        } if reason == "TTS_STREAM_FINAL_REASON_CLOSED" => Ok(true),
        Event::Error | Event::Final { .. } => {
            Err("豆包语音合成失败，请检查模型和音色或稍后重试。".into())
        }
        Event::Other => Ok(false),
    }
}

pub(super) async fn synthesize(
    profile: &SpeechProfile,
    url: url::Url,
    text: &str,
    key: &str,
) -> Result<Vec<u8>, String> {
    let language = language_code(profile.language.as_deref())?;
    let mut voice_settings = json!({"speed": profile.speed});
    if let Some(prompt) = profile
        .doubao_style_prompt
        .as_deref()
        .map(str::trim)
        .filter(|prompt| !prompt.is_empty())
    {
        voice_settings["instructions"] = json!([prompt]);
    }
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(10))
        .read_timeout(Duration::from_secs(20))
        .build()
        .map_err(|_| "无法创建语音连接。")?;
    let mut response = client
        .post(url)
        .header("X-Api-Key", key)
        .header("X-Request-Id", uuid::Uuid::new_v4().to_string())
        .json(&json!({
            "text": text,
            "model_id": profile.model_id.trim(),
            "language_code": language,
            "output_format": {"format": "mp3", "sample_rate": 24000},
            "voice_settings": voice_settings,
            "enable_subtitle": false,
        }))
        .send()
        .await
        .map_err(|_| "语音服务连接失败或超时。")?;
    if !response.status().is_success() {
        let status = response.status().as_u16();
        let message = match status {
            401 => "豆包 API Key 认证失败，请检查密钥是否有效。",
            402 => "豆包语音合成额度不足，请检查项目余额或资源包。",
            403 => "豆包拒绝语音合成请求，请核对 API Key 所属项目和模型、音色的授权。",
            _ => return Err(provider_status(status)),
        };
        return Err(format!("{message}（HTTP {status}）"));
    }

    let mut audio = Vec::new();
    let mut line = Vec::new();
    let mut finished = false;
    'response: while let Some(chunk) = response.chunk().await.map_err(|_| "语音响应中断。")?
    {
        for part in chunk.split_inclusive(|byte| *byte == b'\n') {
            if part.len() > MAX_EVENT_BYTES.saturating_sub(line.len()) {
                return Err("语音响应超过 8 MiB 限制，请缩短文字。".into());
            }
            line.extend_from_slice(part);
            if part.ends_with(b"\n") {
                finished = receive_event(&line, &mut audio)?;
                if finished {
                    break 'response;
                }
                line.clear();
            }
        }
    }
    if !finished && !receive_event(&line, &mut audio)? {
        return Err("语音响应中断。".into());
    }
    if audio.is_empty() {
        return Err("服务返回了空音频。".into());
    }
    Ok(audio)
}
