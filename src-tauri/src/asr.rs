use base64::{engine::general_purpose::STANDARD, Engine};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio_util::sync::CancellationToken;

const MAX_WAV: usize = 1_000_000;
const MAX_RESPONSE: usize = 256 * 1024;
const STOPPED: &str = "语音识别已停止。";
mod language;
mod openai;
pub(crate) mod realtime;

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AsrProfile {
    pub id: String,
    stage: String,
    adapter: String,
    base_url: String,
    pub model_id: String,
    #[serde(default)]
    pub(crate) speaker_labels: bool,
    #[serde(default)]
    hotwords: Vec<String>,
}

impl AsrProfile {
    pub(crate) fn is_realtime(&self) -> bool {
        self.adapter == "qwen_dashscope_asr" || self.is_doubao()
    }

    fn uses_speaker_labels(&self) -> bool {
        self.speaker_labels
            && self.is_doubao()
            && matches!(
                self.model_id.trim(),
                "volc.seedasr.sauc.duration" | "volc.seedasr.sauc.concurrent"
            )
    }

    pub(crate) fn is_doubao(&self) -> bool {
        self.adapter == "doubao_realtime_asr"
    }
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Transcript {
    pub text: String,
    pub audio_seconds: f64,
}

pub(crate) fn endpoint(profile: &AsrProfile) -> Result<url::Url, String> {
    if profile.is_realtime() {
        return realtime::endpoint(profile);
    }
    if profile.stage != "asr"
        || !matches!(
            profile.adapter.as_str(),
            "qwen_chat_asr" | "openai_audio_transcriptions"
        )
    {
        return Err("此配置不支持 HTTP 分段语音识别。".into());
    }
    if profile.model_id.trim().is_empty() || profile.model_id.len() > 200 {
        return Err("请输入有效的 ASR 模型 ID。".into());
    }
    let mut url = url::Url::parse(profile.base_url.trim()).map_err(|_| "ASR API 地址无效。")?;
    let local = matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"));
    if url.scheme() != "https" && !(local && url.scheme() == "http") {
        return Err("远程 ASR 必须使用 HTTPS。".into());
    }
    if url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err("ASR 地址不能包含凭据、查询参数或片段。".into());
    }
    let path = url.path().trim_end_matches('/');
    if path.ends_with("/chat/completions") {
        return Err("请填写 ASR API 根地址，不包含 /chat/completions。".into());
    }
    if path.ends_with("/audio/transcriptions") {
        return Err("请填写 ASR API 根地址，不包含 /audio/transcriptions。".into());
    }
    let suffix = if profile.adapter == "openai_audio_transcriptions" {
        "audio/transcriptions"
    } else {
        "chat/completions"
    };
    url.set_path(&format!("{path}/{suffix}"));
    Ok(url)
}

pub(crate) fn validate_wav(audio: &[u8]) -> Result<f64, String> {
    wav_pcm(audio).map(|pcm| pcm.len() as f64 / 32_000.0)
}

fn wav_pcm(audio: &[u8]) -> Result<&[u8], String> {
    let invalid = || "仅支持 0.1–30 秒、16 kHz 单声道 PCM16 WAV，请先转换音频格式。".to_string();
    if audio.len() < 44
        || audio.len() > MAX_WAV
        || &audio[..4] != b"RIFF"
        || &audio[8..12] != b"WAVE"
    {
        return Err(invalid());
    }
    let length = u32::from_le_bytes(audio[4..8].try_into().unwrap()) as usize;
    if length.checked_add(8) != Some(audio.len()) {
        return Err(invalid());
    }
    let mut offset = 12;
    let mut format = false;
    let mut pcm = None;
    while offset + 8 <= audio.len() {
        let id = &audio[offset..offset + 4];
        let size = u32::from_le_bytes(audio[offset + 4..offset + 8].try_into().unwrap()) as usize;
        let start = offset + 8;
        let end = start
            .checked_add(size)
            .filter(|end| *end <= audio.len())
            .ok_or_else(invalid)?;
        if id == b"fmt " {
            if format || size < 16 {
                return Err(invalid());
            }
            let payload = &audio[start..end];
            if u16::from_le_bytes(payload[..2].try_into().unwrap()) != 1
                || u16::from_le_bytes(payload[2..4].try_into().unwrap()) != 1
                || u32::from_le_bytes(payload[4..8].try_into().unwrap()) != 16_000
                || u32::from_le_bytes(payload[8..12].try_into().unwrap()) != 32_000
                || u16::from_le_bytes(payload[12..14].try_into().unwrap()) != 2
                || u16::from_le_bytes(payload[14..16].try_into().unwrap()) != 16
            {
                return Err(invalid());
            }
            format = true;
        } else if id == b"data" {
            if !format || pcm.is_some() || !size.is_multiple_of(2) {
                return Err(invalid());
            }
            pcm = Some(&audio[start..end]);
        }
        offset = end + size % 2;
    }
    let pcm = pcm.ok_or_else(invalid)?;
    let seconds = pcm.len() as f64 / 32_000.0;
    if !format || offset != audio.len() || !(0.1..=30.0).contains(&seconds) {
        return Err(invalid());
    }
    Ok(pcm)
}

fn status_error(status: u16) -> String {
    let message = match status {
        401 | 403 => "ASR 认证失败或无模型权限，请检查密钥与账号。",
        402 => "ASR 服务余额不足。",
        404 => "ASR 模型或接口不存在，请检查模型名与 API 地址。",
        429 => "ASR 限流或额度不足，请检查账户。",
        500..=599 => "ASR 服务暂时不可用。",
        _ => "ASR 拒绝音频请求，请检查模型与音频协议。",
    };
    format!("{message}（HTTP {status}）")
}

fn parse_response(bytes: &[u8], seconds: f64) -> Result<Transcript, String> {
    let body: Value = serde_json::from_slice(bytes).map_err(|_| "ASR 返回了无法解析的响应。")?;
    if body.get("error").is_some_and(|error| !error.is_null()) {
        return Err("ASR 返回了服务错误，请检查模型权限与协议。".into());
    }
    let reason = body
        .pointer("/choices/0/finish_reason")
        .and_then(Value::as_str);
    if !matches!(reason, Some("stop")) {
        return Err("ASR 未正常完成转写，请检查模型与音频长度。".into());
    }
    let text = body
        .pointer("/choices/0/message/content")
        .and_then(Value::as_str)
        .ok_or("ASR 响应缺少文本。")?
        .trim();
    if text.chars().count() > 6000 {
        return Err("ASR 文本超过长度限制。".into());
    }
    Ok(Transcript {
        text: text.into(),
        audio_seconds: seconds,
    })
}

#[cfg(test)]
pub(crate) async fn recognize(
    profile: &AsrProfile,
    audio: &[u8],
    key: &str,
    token: &CancellationToken,
) -> Result<Transcript, String> {
    recognize_with_language(profile, audio, "自动识别", key, token).await
}

pub(crate) async fn recognize_with_language(
    profile: &AsrProfile,
    audio: &[u8],
    language: &str,
    key: &str,
    token: &CancellationToken,
) -> Result<Transcript, String> {
    if !matches!(
        profile.adapter.as_str(),
        "qwen_chat_asr" | "openai_audio_transcriptions"
    ) {
        return Err("文件转写需要 HTTP 语音识别配置。".into());
    }
    let url = endpoint(profile)?;
    let seconds = validate_wav(audio)?;
    tokio::select! {
        biased;
        _ = token.cancelled() => Err(STOPPED.into()),
        result = async {
            let client = reqwest::Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .connect_timeout(Duration::from_secs(10))
                .timeout(Duration::from_secs(30))
                .build()
                .map_err(|_| "无法初始化 ASR 连接。")?;
            let request = client.post(url).bearer_auth(key);
            let request = if profile.adapter == "openai_audio_transcriptions" {
                request.multipart(openai::form(profile, audio, language)?)
            } else {
                let mut body = json!({
                    "model": profile.model_id,
                    "stream": false,
                    "messages": [{"role":"user","content":[{
                        "type":"input_audio", "input_audio":{"data":format!("data:audio/wav;base64,{}", STANDARD.encode(audio))}
                    }]}]
                });
                if let Some(code) = language::code(language) {
                    body["asr_options"] = json!({"language": code});
                }
                request.json(&body)
            };
            let mut response = request.send().await
                .map_err(|error| if error.is_timeout() { "ASR 请求超时。" } else { "无法连接 ASR 服务，请检查地址与网络。" })?;
            if !response.status().is_success() {
                return Err(status_error(response.status().as_u16()));
            }
            let mut bytes = Vec::new();
            while let Some(chunk) = response.chunk().await.map_err(|_| "ASR 响应中断。")? {
                if bytes.len() + chunk.len() > MAX_RESPONSE {
                    return Err("ASR 响应超过大小限制。".into());
                }
                bytes.extend_from_slice(&chunk);
            }
            if profile.adapter == "openai_audio_transcriptions" {
                openai::parse_response(&bytes, seconds)
            } else {
                parse_response(&bytes, seconds)
            }
        } => result,
    }
}

#[derive(Default)]
struct Registry {
    active: Option<(String, CancellationToken)>,
    cancelled: VecDeque<String>,
}
#[derive(Default)]
pub struct AsrState(Arc<Mutex<Registry>>);
pub(crate) struct Job {
    id: String,
    pub(crate) token: CancellationToken,
    registry: Arc<Mutex<Registry>>,
}
impl Drop for Job {
    fn drop(&mut self) {
        self.token.cancel();
        if let Ok(mut registry) = self.registry.lock() {
            if registry
                .active
                .as_ref()
                .is_some_and(|(id, _)| id == &self.id)
            {
                registry.active = None;
            }
        }
    }
}
impl AsrState {
    pub fn stop_all(&self) {
        if let Ok(registry) = self.0.lock() {
            if let Some((_, token)) = &registry.active {
                token.cancel();
            }
        }
    }

    pub(crate) fn begin(&self, id: &str) -> Result<Job, String> {
        if id.is_empty() || id.len() > 128 {
            return Err("ASR 请求标识无效。".into());
        }
        let mut registry = self.0.lock().map_err(|_| "ASR 任务状态不可用。")?;
        if let Some(index) = registry.cancelled.iter().position(|old| old == id) {
            registry.cancelled.remove(index);
            return Err(STOPPED.into());
        }
        if registry.active.is_some() {
            return Err("已有 ASR 任务，请先停止。".into());
        }
        let token = CancellationToken::new();
        registry.active = Some((id.into(), token.clone()));
        Ok(Job {
            id: id.into(),
            token,
            registry: self.0.clone(),
        })
    }
    fn cancel(&self, id: &str) -> Result<(), String> {
        if id.is_empty() || id.len() > 128 {
            return Err("ASR 请求标识无效。".into());
        }
        let mut registry = self.0.lock().map_err(|_| "ASR 任务状态不可用。")?;
        if let Some((active, token)) = &registry.active {
            if active == id {
                token.cancel();
                return Ok(());
            }
        }
        if !registry.cancelled.iter().any(|old| old == id) {
            registry.cancelled.push_back(id.into());
            if registry.cancelled.len() > 64 {
                registry.cancelled.pop_front();
            }
        }
        Ok(())
    }
}

#[tauri::command]
pub fn stop_asr(request_id: String, state: tauri::State<'_, AsrState>) -> Result<(), String> {
    state.cancel(&request_id)
}

#[tauri::command]
pub async fn transcribe_wav(
    mut profile: AsrProfile,
    audio: Vec<u8>,
    request_id: String,
    language: Option<String>,
    state: tauri::State<'_, AsrState>,
) -> Result<Transcript, String> {
    endpoint(&profile)?;
    validate_wav(&audio)?;
    let job = state.begin(&request_id)?;
    let key = tokio::select! { biased;
        _ = job.token.cancelled() => return Err(STOPPED.into()),
        result = crate::credentials::read_async(&profile.id) => result?,
    };
    if profile.is_doubao() {
        profile.speaker_labels = false;
        return recognize_wav_stream(
            &profile,
            wav_pcm(&audio)?,
            language.as_deref().unwrap_or("自动识别"),
            &key,
            &job.token,
        )
        .await;
    }
    recognize_with_language(
        &profile,
        &audio,
        language.as_deref().unwrap_or("自动识别"),
        &key,
        &job.token,
    )
    .await
}

async fn recognize_wav_stream(
    profile: &AsrProfile,
    pcm: &[u8],
    language: &str,
    key: &str,
    token: &CancellationToken,
) -> Result<Transcript, String> {
    let (sender, receiver) = tokio::sync::mpsc::channel(1);
    let (ready_sender, ready_receiver) = tokio::sync::oneshot::channel();
    let send_pcm = async move {
        if ready_receiver.await.is_err() {
            return;
        }
        let start = tokio::time::Instant::now();
        let mut elapsed_bytes = 0;
        for bytes in pcm.chunks(3200) {
            elapsed_bytes += bytes.len();
            let available_at = start + Duration::from_secs_f64(elapsed_bytes as f64 / 32_000.0);
            tokio::select! { biased;
                _ = sender.closed() => return,
                _ = tokio::time::sleep_until(available_at) => {}
            }
            if sender.send(bytes.to_vec()).await.is_err() {
                return;
            }
        }
    };
    let mut sentences = Vec::new();
    let receive = realtime::recognize_stream_with_language(
        profile,
        language,
        key,
        token,
        receiver,
        ready_sender,
        |sentence| {
            if sentence.final_text {
                sentences.push(sentence.text);
            }
            Ok(())
        },
    );
    let (result, ()) = tokio::join!(receive, send_pcm);
    result?;
    if token.is_cancelled() {
        return Err(STOPPED.into());
    }
    Ok(Transcript {
        text: sentences.join(" "),
        audio_seconds: pcm.len() as f64 / 32_000.0,
    })
}

#[cfg(test)]
mod tests;
