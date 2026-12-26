use super::{CaptureSource, CaptureState};
use crate::{
    asr::AsrProfile,
    providers::{SubtitleContextMode, TranslationProfile},
};
use serde::{Deserialize, Serialize};
#[cfg(any(target_os = "macos", target_os = "windows"))]
use std::{
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};

#[cfg(any(target_os = "macos", target_os = "windows"))]
mod http;
#[cfg(any(target_os = "macos", target_os = "windows"))]
mod realtime;
#[cfg(any(target_os = "macos", target_os = "windows"))]
mod recovery;
#[cfg(any(target_os = "macos", target_os = "windows"))]
mod translations;

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListeningRequest {
    source: CaptureSource,
    session_id: String,
    asr_profile: AsrProfile,
    translation_profile: TranslationProfile,
    source_language: String,
    target_language: String,
    #[serde(default)]
    subtitle_context_mode: SubtitleContextMode,
    #[serde(skip)]
    generation: u32,
    #[serde(skip)]
    offset_ms: u64,
}

#[derive(Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecognitionMetrics {
    pub first_partial_ms: Option<u64>,
    pub first_final_ms: Option<u64>,
    pub provider_finals: u64,
    pub committed_captions: u64,
    pub corrected_captions: u64,
    pub final_disagreements: u64,
    pub finalization_samples: usize,
    pub commit_samples: usize,
    pub partial_to_final_p50_ms: u64,
    pub partial_to_final_p95_ms: u64,
    pub commit_hold_p50_ms: u64,
    pub commit_hold_p95_ms: u64,
}

#[derive(Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TranslationMetrics {
    pub completed: u64,
    pub failed: u64,
    pub sample_count: usize,
    pub queued: usize,
    pub inflight: usize,
    pub queue_p50_ms: u64,
    pub queue_p95_ms: u64,
    pub request_p50_ms: u64,
    pub request_p95_ms: u64,
    pub total_p50_ms: u64,
    pub total_p95_ms: u64,
}

#[derive(Clone, Serialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum ListeningEvent {
    RecognitionMetrics {
        session_id: String,
        generation: u32,
        metrics: RecognitionMetrics,
    },
    TranslationMetrics {
        session_id: String,
        generation: u32,
        metrics: TranslationMetrics,
    },
    Recovering {
        session_id: String,
        attempt: u32,
        delay_ms: u64,
        reason: String,
    },
    SourceChanged {
        session_id: String,
        generation: u32,
        source: CaptureSource,
    },
    Progress {
        session_id: String,
        generation: u32,
        phase: &'static str,
        sample_rate: u32,
        frames: u64,
        rms: f64,
        #[serde(skip_serializing_if = "Option::is_none")]
        audio_quality: Option<crate::pcm::AudioQuality>,
        dropped_frames: u64,
        dropped_segments: u64,
        discontinuities: u64,
    },
    Transcript {
        session_id: String,
        generation: u32,
        segment_id: String,
        revision: u32,
        text: String,
        r#final: bool,
        correction: bool,
        start_ms: u64,
        #[serde(skip_serializing_if = "Option::is_none")]
        speaker_id: Option<String>,
    },
    TranslationError {
        session_id: String,
        generation: u32,
        segment_id: String,
        revision: u32,
    },
    Translation {
        session_id: String,
        generation: u32,
        segment_id: String,
        revision: u32,
        text: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        source_text: Option<String>,
    },
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
fn segment_id(session: &str, generation: u32, sequence: u64) -> String {
    if generation == 0 {
        format!("{session}-{sequence}")
    } else {
        format!("{session}-r{generation}-{sequence}")
    }
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
struct QueuedSegment {
    audio: crate::audio_pipeline::AudioSegment,
    created: Instant,
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
fn send(
    channel: &tauri::ipc::Channel<ListeningEvent>,
    event: ListeningEvent,
) -> Result<(), String> {
    channel.send(event).map_err(|_| "字幕界面已关闭。".into())
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
fn capture_segments(
    source: CaptureSource,
    session_id: String,
    token: tokio_util::sync::CancellationToken,
    sender: tokio::sync::mpsc::Sender<QueuedSegment>,
    mut emit: impl FnMut(ListeningEvent) -> Result<(), String>,
    skipped: Arc<AtomicU64>,
    generation: u32,
) -> Result<(), String> {
    if token.is_cancelled() {
        return Ok(());
    }
    let (writer, mut reader, dropped) = crate::pcm::channel(192_000);
    let capture = match super::native::Capture::start(&source, writer, &token) {
        Ok(capture) => capture,
        Err(error) if error == "采集已停止。" => return Ok(()),
        Err(error) => return Err(error),
    };
    let mut pipeline = crate::audio_pipeline::AudioPipeline::new(capture.sample_rate)?;
    let mut meter = crate::pcm::Meter::default();
    let mut reported = Instant::now() - Duration::from_secs(1);
    let mut last_frame = Instant::now();
    let mut last_poll = std::time::SystemTime::now();
    loop {
        let now = std::time::SystemTime::now();
        if now.duration_since(last_poll).unwrap_or_default() > Duration::from_secs(5) {
            return Err("系统暂停后需要重新连接音频。".into());
        }
        last_poll = now;
        if capture.failed() {
            return Err("监听采集设备已断开或发生错误。".into());
        }
        if token.is_cancelled() || sender.is_closed() {
            return Ok(());
        }
        for _ in 0..48_000 {
            if token.is_cancelled() {
                return Ok(());
            }
            let Ok(frame) = reader.pop() else {
                break;
            };
            last_frame = Instant::now();
            meter.consume(frame);
            if let Some(audio) = pipeline.consume(frame) {
                let segment = QueuedSegment {
                    audio,
                    created: Instant::now(),
                };
                match sender.try_send(segment) {
                    Ok(()) => {}
                    Err(tokio::sync::mpsc::error::TrySendError::Full(_)) => {
                        skipped.fetch_add(1, Ordering::Relaxed);
                    }
                    Err(tokio::sync::mpsc::error::TrySendError::Closed(_)) => return Ok(()),
                }
            }
        }
        if last_frame.elapsed() > Duration::from_secs(5) {
            return Err("监听采集回调中断。".into());
        }
        if reported.elapsed() >= Duration::from_millis(250) {
            if !capture.source_current(&source) {
                return Err("目标音频进程已退出或改变，请刷新后重新监听。".into());
            }
            emit(ListeningEvent::Progress {
                session_id: session_id.clone(),
                generation,
                phase: "running",
                sample_rate: capture.sample_rate,
                frames: meter.frames,
                rms: meter.rms(),
                audio_quality: Some(meter.quality()),
                dropped_frames: dropped.load(Ordering::Relaxed),
                dropped_segments: skipped.load(Ordering::Relaxed),
                discontinuities: pipeline.discontinuities,
            })?;
            reported = Instant::now();
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[tauri::command]
pub async fn start_listening(
    request: ListeningRequest,
    on_event: tauri::ipc::Channel<ListeningEvent>,
    state: tauri::State<'_, CaptureState>,
    asr_state: tauri::State<'_, crate::asr::AsrState>,
    translations: tauri::State<'_, crate::providers::Requests>,
) -> Result<(), String> {
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    {
        if request.source.pid <= 0
            || request.source.pid as u32 == std::process::id()
            || request.source.bundle_id.len() > 512
            || request.source_language.is_empty()
            || request.target_language.is_empty()
            || request.source_language.len() > 100
            || request.target_language.len() > 100
        {
            return Err("监听进程或语言参数无效。".into());
        }
        crate::asr::endpoint(&request.asr_profile)?;
        let job = state.begin_mode(&request.session_id, request.asr_profile.is_realtime())?;
        let asr_job = asr_state.begin(&request.session_id)?;
        let translation = tokio::select! { biased;
            _ = job.token.cancelled() => return Ok(()),
            _ = asr_job.token.cancelled() => return Ok(()),
            result = translations.listening_session(request.translation_profile.clone(), &request.session_id) => result?,
        };
        let key = tokio::select! { biased;
            _ = job.token.cancelled() => return Ok(()),
            _ = asr_job.token.cancelled() => return Ok(()),
            _ = translation.token.cancelled() => return Ok(()),
            result = crate::credentials::read_async(&request.asr_profile.id) => result.map_err(|error| format!("语音识别服务密钥：{error}"))?,
        };
        let result = recovery::run(
            &request,
            &on_event,
            &job.token,
            &job.finish,
            &asr_job.token,
            &translation,
            &key,
        )
        .await;
        job.token.cancel();
        let _ = send(
            &on_event,
            ListeningEvent::Progress {
                session_id: request.session_id,
                generation: 0,
                phase: if result.is_ok() { "stopped" } else { "failed" },
                sample_rate: 0,
                frames: 0,
                rms: 0.0,
                audio_quality: None,
                dropped_frames: 0,
                dropped_segments: 0,
                discontinuities: 0,
            },
        );
        result
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let _ = (request, on_event, state, asr_state, translations);
        Err("分段监听暂仅支持 Mac 桌面版。".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn channel_events_match_frontend_contract() {
        let event = ListeningEvent::Transcript {
            session_id: "s".into(),
            generation: 0,
            segment_id: "s-1".into(),
            revision: 1,
            text: "hello".into(),
            r#final: true,
            correction: false,
            start_ms: 100,
            speaker_id: Some("2".into()),
        };
        let value = serde_json::to_value(event).unwrap();
        assert_eq!(value["type"], "transcript");
        assert_eq!(value["sessionId"], "s");
        assert_eq!(value["final"], true);
        assert_eq!(value["startMs"], 100);
        assert_eq!(value["speakerId"], "2");
        let progress = serde_json::to_value(ListeningEvent::Progress {
            session_id: "s".into(),
            generation: 0,
            phase: "running",
            sample_rate: 48000,
            frames: 12000,
            rms: 0.1,
            audio_quality: None,
            dropped_frames: 0,
            dropped_segments: 0,
            discontinuities: 0,
        })
        .unwrap();
        assert_eq!(progress["frames"], 12000);
        assert_eq!(progress["sampleRate"], 48000);
    }

    #[cfg(any(target_os = "macos", target_os = "windows"))]
    fn http_request(
        asr_profile: AsrProfile,
        translation_profile: TranslationProfile,
    ) -> ListeningRequest {
        ListeningRequest {
            source: CaptureSource {
                pid: 999,
                bundle_id: "fixture".into(),
                name: String::new(),
                app_scoped: false,
            },
            session_id: "session".into(),
            asr_profile,
            translation_profile,
            source_language: "英语".into(),
            target_language: "简体中文".into(),
            subtitle_context_mode: SubtitleContextMode::default(),
            generation: 0,
            offset_ms: 0,
        }
    }

    #[cfg(any(target_os = "macos", target_os = "windows"))]
    fn audio(sequence: u64) -> crate::audio_pipeline::AudioSegment {
        crate::audio_pipeline::AudioSegment {
            sequence,
            start_ms: sequence * 2000,
            wav: crate::audio_pipeline::encode_wav(&vec![1000; 3200]),
        }
    }

    /// Feed one segment per completed translation to keep the scripted service replies ordered.
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    async fn http_events(
        request: &ListeningRequest,
        key: &str,
        translation: &crate::providers::TranslationSession<'_>,
        token: &tokio_util::sync::CancellationToken,
        segments: Vec<crate::audio_pipeline::AudioSegment>,
    ) -> Vec<serde_json::Value> {
        let (tx, rx) = tokio::sync::mpsc::channel(http::AUDIO_CAPACITY);
        let (done, mut next) = tokio::sync::mpsc::channel(1);
        let feed = async move {
            for audio in segments {
                if tx
                    .send(QueuedSegment {
                        audio,
                        created: Instant::now(),
                    })
                    .await
                    .is_err()
                    || next.recv().await.is_none()
                {
                    break;
                }
            }
        };
        let events = std::cell::RefCell::new(Vec::new());
        let skipped = AtomicU64::new(0);
        let collect = &events;
        let process = http::process_segments(
            request,
            key,
            translation,
            token,
            rx,
            &skipped,
            move |event| {
                if matches!(event, ListeningEvent::TranslationMetrics { .. }) {
                    return Ok(());
                }
                if matches!(
                    event,
                    ListeningEvent::Translation { .. } | ListeningEvent::TranslationError { .. }
                ) {
                    done.try_send(()).unwrap();
                }
                collect
                    .borrow_mut()
                    .push(serde_json::to_value(event).unwrap());
                Ok(())
            },
        );
        let ((), result) = tokio::join!(feed, process);
        result.unwrap();
        assert_eq!(skipped.load(Ordering::Relaxed), 0);
        events.into_inner()
    }

    #[cfg(any(target_os = "macos", target_os = "windows"))]
    fn http_response(text: &str) -> (String, std::thread::JoinHandle<serde_json::Value>) {
        http_responses(text, 1)
    }

    #[cfg(any(target_os = "macos", target_os = "windows"))]
    fn http_responses(
        text: &str,
        count: usize,
    ) -> (String, std::thread::JoinHandle<serde_json::Value>) {
        http_replies(vec![(200, text); count])
    }

    #[cfg(any(target_os = "macos", target_os = "windows"))]
    fn http_replies(
        replies: Vec<(u16, &str)>,
    ) -> (String, std::thread::JoinHandle<serde_json::Value>) {
        http_replies_with_first_pending(replies, None)
    }

    #[cfg(any(target_os = "macos", target_os = "windows"))]
    fn http_replies_with_first_pending(
        replies: Vec<(u16, &str)>,
        mut pending: Option<tokio::sync::oneshot::Sender<(std::net::TcpStream, String)>>,
    ) -> (String, std::thread::JoinHandle<serde_json::Value>) {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/v1", listener.local_addr().unwrap());
        let replies: Vec<_> = replies.into_iter().map(|(status, text)| {
            let body = serde_json::json!({"choices":[{"finish_reason":"stop","message":{"content":text}}]})
                .to_string();
            (status, body)
        }).collect();
        let server = std::thread::spawn(move || {
            let mut request = serde_json::Value::Null;
            for (status, body) in replies {
                let (mut stream, _) = listener.accept().unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                let mut bytes = Vec::new();
                let end = loop {
                    let mut buffer = [0; 4096];
                    let count = stream.read(&mut buffer).unwrap();
                    assert!(count > 0);
                    bytes.extend_from_slice(&buffer[..count]);
                    if let Some(end) = bytes.windows(4).position(|v| v == b"\r\n\r\n") {
                        let headers = String::from_utf8_lossy(&bytes[..end]);
                        let length = headers
                            .lines()
                            .find_map(|line| {
                                line.to_lowercase()
                                    .strip_prefix("content-length: ")
                                    .and_then(|v| v.parse::<usize>().ok())
                            })
                            .unwrap();
                        if bytes.len() >= end + 4 + length {
                            break end;
                        }
                    }
                };
                let response = format!("HTTP/1.1 {status} Response\r\nContent-Length: {}\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n{body}", body.len());
                if let Some(first) = pending.take() {
                    first.send((stream, response)).unwrap();
                } else {
                    stream.write_all(response.as_bytes()).unwrap();
                }
                request = serde_json::from_slice(&bytes[end + 4..]).unwrap();
            }
            request
        });
        (url, server)
    }

    #[cfg(any(target_os = "macos", target_os = "windows"))]
    #[tokio::test]
    async fn slow_first_http_translation_does_not_block_six_originals_or_mix_results() {
        use std::io::Write;
        use tokio::sync::{mpsc, oneshot};
        // Advance the simulated clock between loopback calls, keeping real time for socket I/O.
        async fn next_interval() {
            tokio::time::pause();
            tokio::time::advance(Duration::from_secs(2)).await;
            tokio::time::resume();
        }
        // Each simulated turn needs its own provider request. Identical greetings
        // intentionally share the same in-flight translation within a session.
        let (asr_url, asr_server) = http_replies(
            [
                "First line.",
                "Second line.",
                "Third line.",
                "Fourth line.",
                "Fifth line.",
                "Sixth line.",
            ]
            .map(|text| (200, text))
            .to_vec(),
        );
        let (first, pending) = oneshot::channel();
        let replies = ["第一句", "第二句", "第三句", "第四句", "第五句", "第六句"];
        let (url, server) =
            http_replies_with_first_pending(replies.map(|s| (200, s)).to_vec(), Some(first));
        let request = http_request(
            serde_json::from_value(serde_json::json!({"id":"test-asr","stage":"asr","adapter":"qwen_chat_asr","baseUrl":asr_url,"modelId":"test"})).unwrap(),
            serde_json::from_value(serde_json::json!({"id":"test-translation","stage":"translation","adapter":"openai_chat_completions","baseUrl":url,"modelId":"test"})).unwrap(),
        );
        let registry = crate::providers::Requests::default();
        let translation = registry
            .reserve_listening(
                request.translation_profile.clone(),
                "session",
                "test-key".into(),
            )
            .unwrap();
        let token = tokio_util::sync::CancellationToken::new();
        let skipped = AtomicU64::new(0);
        let (tx, rx) = mpsc::channel(http::AUDIO_CAPACITY);
        let (done, mut next) = mpsc::channel(1);
        let originals = std::cell::RefCell::new(Vec::new());
        let metrics = std::cell::RefCell::new(None);
        let process = http::process_segments(
            &request,
            "test-key",
            &translation,
            &token,
            rx,
            &skipped,
            |event| {
                match event {
                    ListeningEvent::Transcript { segment_id, .. } => {
                        originals.borrow_mut().push(segment_id)
                    }
                    ListeningEvent::Translation {
                        segment_id, text, ..
                    } => done.try_send((segment_id, text)).unwrap(),
                    ListeningEvent::TranslationMetrics {
                        metrics: report, ..
                    } => *metrics.borrow_mut() = Some(report),
                    _ => panic!("Unexpected event"),
                }
                Ok(())
            },
        );
        let drive = async move {
            let feed = |sequence| {
                tx.try_send(QueuedSegment {
                    audio: audio(sequence),
                    created: Instant::now(),
                })
                .unwrap()
            };
            feed(1);
            let (mut stream, response) = pending.await.unwrap();
            for id in 2..=6 {
                next_interval().await;
                feed(id);
                assert_eq!(
                    next.recv().await.unwrap(),
                    (format!("session-{id}"), replies[id as usize - 1].into())
                );
            }
            next_interval().await;
            stream.write_all(response.as_bytes()).unwrap();
            assert_eq!(
                next.recv().await.unwrap(),
                ("session-1".into(), replies[0].into())
            );
        };
        let (result, ()) = tokio::time::timeout(Duration::from_secs(18), async {
            tokio::join!(process, drive)
        })
        .await
        .unwrap();
        result.unwrap();
        assert_eq!(skipped.load(Ordering::Relaxed), 0);
        assert_eq!(
            originals.into_inner(),
            (1..=6)
                .map(|id| format!("session-{id}"))
                .collect::<Vec<_>>()
        );
        let metrics = metrics.into_inner().unwrap();
        assert_eq!(
            (
                metrics.completed,
                metrics.failed,
                metrics.inflight,
                metrics.queued
            ),
            (6, 0, 0, 0)
        );
        assert!(metrics.request_p95_ms >= 12000);
        assert!(metrics.queue_p95_ms < 2000);
        asr_server.join().unwrap();
        server.join().unwrap();
    }

    #[cfg(any(target_os = "macos", target_os = "windows"))]
    #[tokio::test]
    async fn full_http_translation_queue_keeps_originals_and_stops_without_drain() {
        let count = translations::QUEUE_CAPACITY + 3 + 1;
        // Keep the three network slots occupied with a non-cacheable caption.
        let (asr_url, server) = http_responses("What happened next?", count);
        // Leave all three translation connections pending while ASR fills the queue.
        let stalled = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", stalled.local_addr().unwrap());
        let request = http_request(
            serde_json::from_value(serde_json::json!({"id":"test-asr","stage":"asr","adapter":"qwen_chat_asr","baseUrl":asr_url,"modelId":"test"})).unwrap(),
            serde_json::from_value(serde_json::json!({"id":"test-translation","stage":"translation","adapter":"openai_chat_completions","baseUrl":url,"modelId":"test"})).unwrap(),
        );
        let registry = crate::providers::Requests::default();
        let translation = registry
            .reserve_listening(
                request.translation_profile.clone(),
                "session",
                "test-key".into(),
            )
            .unwrap();
        let token = tokio_util::sync::CancellationToken::new();
        let skipped = AtomicU64::new(0);
        let (tx, rx) = tokio::sync::mpsc::channel(http::AUDIO_CAPACITY);
        let originals = std::cell::Cell::new(0);
        let process = http::process_segments(
            &request,
            "test-key",
            &translation,
            &token,
            rx,
            &skipped,
            |event| {
                match event {
                    ListeningEvent::Transcript { .. } => originals.set(originals.get() + 1),
                    ListeningEvent::TranslationError { segment_id, .. } => {
                        // Three are in flight. Keep the newest utterance and evict
                        // the oldest translation still waiting for a slot.
                        assert_eq!(segment_id, "session-4");
                        token.cancel();
                    }
                    ListeningEvent::TranslationMetrics { .. } => (),
                    _ => panic!("unexpected event"),
                }
                Ok(())
            },
        );
        let feed = async move {
            for id in 1..=count {
                tx.send(QueuedSegment {
                    audio: audio(id as u64),
                    created: Instant::now(),
                })
                .await
                .unwrap();
            }
        };
        let (result, ()) = tokio::time::timeout(Duration::from_secs(10), async {
            tokio::join!(process, feed)
        })
        .await
        .unwrap();
        result.unwrap();
        assert!(token.is_cancelled());
        assert_eq!(originals.get(), count);
        assert_eq!(skipped.load(Ordering::Relaxed), 0);
        server.join().unwrap();
    }

    #[cfg(any(target_os = "macos", target_os = "windows"))]
    #[tokio::test]
    async fn http_translation_service_failure_preserves_original_and_next_segment_recovers() {
        let (asr_url, asr_server) = http_replies(vec![
            (200, "We are testing subtitles"),
            (200, "Good morning"),
        ]);
        let (translation_url, translation_server) = http_replies(vec![(401, ""), (200, "早上好")]);
        let profile: AsrProfile = serde_json::from_value(serde_json::json!({"id":"test-asr","stage":"asr","adapter":"qwen_chat_asr","baseUrl":asr_url,"modelId":"test"})).unwrap();
        let translations = crate::providers::Requests::default();
        let translation_profile = serde_json::from_value(serde_json::json!({"id":"test-translation","stage":"translation","adapter":"openai_chat_completions","baseUrl":translation_url,"modelId":"test"})).unwrap();
        let request = http_request(profile, translation_profile);
        let translation = translations
            .reserve_listening(
                request.translation_profile.clone(),
                "session",
                "test-key".into(),
            )
            .unwrap();
        let token = tokio_util::sync::CancellationToken::new();
        let events = http_events(
            &request,
            "test-key",
            &translation,
            &token,
            vec![audio(1), audio(2)],
        )
        .await;
        assert!(!token.is_cancelled());
        assert_eq!(events.len(), 4);
        assert_eq!(events[0]["type"], "transcript");
        assert_eq!(events[0]["text"], "We are testing subtitles");
        assert_eq!(events[1]["type"], "translationError");
        assert_eq!(events[0]["segmentId"], events[1]["segmentId"]);
        assert_eq!(events[2]["type"], "transcript");
        assert_eq!(events[3]["type"], "translation");
        assert_eq!(events[3]["text"], "早上好");
        assert_eq!(events[2]["segmentId"], events[3]["segmentId"]);
        asr_server.join().unwrap();
        let last_request = translation_server.join().unwrap();
        let message = last_request["messages"][1]["content"].as_str().unwrap();
        let quoted: serde_json::Value = serde_json::from_str(message).unwrap();
        assert_eq!(quoted["currentText"], "Good morning");
        assert_eq!(
            quoted["previousCaptions"],
            serde_json::json!(["We are testing subtitles"])
        );
    }

    #[cfg(any(target_os = "macos", target_os = "windows"))]
    #[tokio::test]
    async fn pcm_segment_reaches_asr_then_corresponding_translation_without_real_credentials() {
        for (source, reply, attempts, event_type) in [
            ("Good morning", "早上好", 1, "translation"),
            ("Entar, yuk.", "Entar, yuk.", 2, "translationError"),
        ] {
            let (asr_url, asr_server) = http_response(source);
            let (translation_url, translation_server) = http_responses(reply, attempts);
            let profile: AsrProfile = serde_json::from_value(serde_json::json!({"id":"test-asr","stage":"asr","adapter":"qwen_chat_asr","baseUrl":asr_url,"modelId":"test-model"})).unwrap();
            let translations = crate::providers::Requests::default();
            let translation_profile = serde_json::from_value(serde_json::json!({"id":"test-translation","stage":"translation","adapter":"openai_chat_completions","baseUrl":translation_url,"modelId":"test-model"})).unwrap();
            let request = http_request(profile, translation_profile);
            let translation = translations
                .reserve_listening(
                    request.translation_profile.clone(),
                    "session",
                    "test-key".into(),
                )
                .unwrap();
            let mut pipeline = crate::audio_pipeline::AudioPipeline::new(48000).unwrap();
            let mut segment = None;
            for index in 0..96000 {
                let value = if (9600..48000).contains(&index) {
                    0.2
                } else {
                    0.0
                };
                if let Some(audio) = pipeline.consume(crate::pcm::Frame {
                    index,
                    samples: [value; 2],
                }) {
                    segment = Some(audio);
                }
            }
            let events = http_events(
                &request,
                "test-key",
                &translation,
                &tokio_util::sync::CancellationToken::new(),
                vec![segment.unwrap()],
            )
            .await;
            assert_eq!(events.len(), 2);
            let transcript = &events[0];
            let translated = &events[1];
            assert_eq!(transcript["type"], "transcript");
            assert_eq!(transcript["text"], source);
            assert_eq!(translated["type"], event_type);
            if event_type == "translation" {
                assert_eq!(translated["text"], reply);
            }
            assert_eq!(transcript["segmentId"], translated["segmentId"]);
            let asr_body = asr_server.join().unwrap();
            assert_eq!(asr_body["asr_options"]["language"], "en");
            assert!(asr_body
                .pointer("/messages/0/content/0/input_audio/data")
                .unwrap()
                .as_str()
                .unwrap()
                .starts_with("data:audio/wav;base64,"));
            let request = translation_server.join().unwrap();
            let content = request
                .pointer("/messages/1/content")
                .unwrap()
                .as_str()
                .unwrap();
            if attempts == 1 {
                assert_eq!(content, source);
            } else {
                let envelope: serde_json::Value = serde_json::from_str(content).unwrap();
                assert_eq!(envelope["currentText"], source);
            }
        }
    }

    #[cfg(any(target_os = "macos", target_os = "windows"))]
    #[tokio::test]
    async fn cancelled_pipeline_emits_no_events_and_translation_slot_is_released() {
        let profile: AsrProfile = serde_json::from_value(serde_json::json!({"id":"test-asr","stage":"asr","adapter":"qwen_chat_asr","baseUrl":"http://127.0.0.1:1/v1","modelId":"test"})).unwrap();
        let translations = crate::providers::Requests::default();
        let translation_profile: TranslationProfile = serde_json::from_value(serde_json::json!({"id":"test-translation","stage":"translation","adapter":"openai_chat_completions","baseUrl":"http://127.0.0.1:1/v1","modelId":"test"})).unwrap();
        let translation = translations
            .reserve_listening(translation_profile.clone(), "session", "test-key".into())
            .unwrap();
        assert!(translations
            .reserve_listening(translation_profile.clone(), "session", "test-key".into())
            .is_err());
        let request = http_request(profile, translation_profile.clone());
        let token = tokio_util::sync::CancellationToken::new();
        token.cancel();
        let events = http_events(&request, "test-key", &translation, &token, vec![audio(1)]).await;
        assert!(events.is_empty());
        drop(translation);
        assert!(translations
            .reserve_listening(translation_profile, "session", "test-key".into())
            .is_ok());
    }

    #[cfg(target_os = "macos")]
    #[tokio::test]
    #[ignore = "manual native capture of generated speech and paid ASR/translation; uses Keychain"]
    async fn live_synthetic_process_to_bilingual_subtitle() {
        crate::credentials::read_for_test("provider-deepseek-flash")
            .expect("explicit legacy fixture setup");

        let mut player = super::super::test_audio::SyntheticPlayer::start();
        let token = tokio_util::sync::CancellationToken::new();
        let _cancel_on_drop = token.clone().drop_guard();
        let worker_token = token.clone();
        let (sender, mut receiver) = tokio::sync::mpsc::channel(4);
        let (ready_sender, ready) = std::sync::mpsc::sync_channel(1);
        let source = player.source.clone();
        let initialized = Instant::now();
        let worker = std::thread::spawn(move || {
            let mut ready_sent = false;
            let mut received = 0;
            let result = capture_segments(
                source,
                "live-synthetic".into(),
                worker_token,
                sender,
                |event| {
                    if let ListeningEvent::Progress {
                        frames,
                        rms,
                        dropped_frames,
                        ..
                    } = event
                    {
                        received = frames;
                        assert_eq!(dropped_frames, 0);
                        if !ready_sent && frames > 0 {
                            assert_eq!(rms, 0.0, "fixture must start silent");
                            ready_sender.try_send(()).unwrap();
                            ready_sent = true;
                        }
                    }
                    Ok(())
                },
                Arc::new(AtomicU64::new(0)),
                0,
            );
            println!("SYNTHETIC_CAPTURE_METRICS: {received} frames delivered through production segment queue");
            result
        });
        // Always cancel and join before unwrapping so failures do not leave a tap running.
        let captured = async {
            ready
                .recv_timeout(Duration::from_secs(20))
                .map_err(|_| "capture not ready")?;
            println!(
                "SYNTHETIC_INITIALIZED: {} ms",
                initialized.elapsed().as_millis()
            );
            player.command("speech");
            tokio::time::timeout(Duration::from_secs(15), receiver.recv())
                .await
                .map_err(|_| "synthetic speech segment timed out")?
                .ok_or("capture worker exited")
        }
        .await;
        token.cancel();
        worker
            .join()
            .expect("native capture worker")
            .expect("production capture pipeline");
        drop(player);
        let segment = captured.expect("native synthetic capture").audio;
        let profile: AsrProfile = serde_json::from_value(serde_json::json!({"id":"provider-qwen-asr","stage":"asr","adapter":"qwen_chat_asr","baseUrl":"https://maas.qianwenaiapi.com/compatible-mode/v1","modelId":"qwen3-asr-flash"})).unwrap();
        let translations = crate::providers::Requests::default();
        let translation_profile = serde_json::from_value(serde_json::json!({"id":"provider-deepseek-flash","stage":"translation","adapter":"openai_chat_completions","baseUrl":"https://api.deepseek.com","modelId":"deepseek-flash","thinking":"disabled"})).unwrap();
        let mut request = http_request(profile, translation_profile);
        request.session_id = "live-synthetic".into();
        let translation = translations
            .listening_session(request.translation_profile.clone(), &request.session_id)
            .await
            .unwrap();
        let key = crate::credentials::read_for_test("provider-qwen-asr").unwrap();
        let events = http_events(
            &request,
            &key,
            &translation,
            &tokio_util::sync::CancellationToken::new(),
            vec![segment],
        )
        .await;
        assert_eq!(
            events.len(),
            2,
            "synthetic capture must produce transcript and translation"
        );
        let transcript = &events[0];
        let translated = &events[1];
        println!(
            "SYNTHETIC_SUBTITLE: {} | {}",
            transcript["text"], translated["text"]
        );
        assert!(
            transcript["text"]
                .as_str()
                .unwrap()
                .to_lowercase()
                .contains("meeting"),
            "synthetic meeting sentence must be recognized"
        );
        let chinese = translated["text"].as_str().unwrap();
        assert!(
            (chinese.contains("会议") || chinese.contains("开会"))
                && (chinese.contains('十') || chinese.contains("10")),
            "meeting time must be translated into Chinese"
        );
        assert_eq!(transcript["segmentId"], translated["segmentId"]);
        println!(
            "SYNTHETIC_CAPTURE_TO_SUBTITLE: passed; selected process only, no recording stored."
        );
    }

    #[cfg(any(target_os = "macos", target_os = "windows"))]
    #[tokio::test]
    async fn full_queue_rejects_new_segments_without_blocking() {
        let (sender, mut receiver) = tokio::sync::mpsc::channel(1);
        let segment = || QueuedSegment {
            audio: crate::audio_pipeline::AudioSegment {
                sequence: 1,
                start_ms: 0,
                wav: vec![],
            },
            created: Instant::now(),
        };
        sender.try_send(segment()).unwrap();
        assert!(matches!(
            sender.try_send(segment()),
            Err(tokio::sync::mpsc::error::TrySendError::Full(_))
        ));
        assert!(receiver.recv().await.is_some());
        drop(receiver);
        assert!(sender.is_closed());
    }
}
