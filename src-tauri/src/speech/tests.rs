use super::*;
use std::io::{Read, Write};

const MP3: &[u8] = include_bytes!("fixtures/tone.mp3");
#[test]
fn websocket_http_200_explains_region_and_does_not_echo_response_text() {
    let url = url::Url::parse("wss://api.minimax.io/ws/v1/t2a_v2").unwrap();
    let missing_upgrade = websocket_handshake_failure(&url, 200, None);
    assert!(missing_upgrade.contains("HTTP 200"));
    assert!(missing_upgrade.contains("未建立 WebSocket"));
    assert!(missing_upgrade.contains("api.minimax.cn"));
    let auth = websocket_handshake_failure(
        &url,
        200,
        Some(br#"{"base_resp":{"status_code":2049,"status_msg":"private-key-do-not-display"}}"#),
    );
    assert!(auth.contains("认证"));
    assert!(auth.contains("2049"));
    assert!(!auth.contains("private-key"));
    let upstream = provider_status(503);
    assert!(upstream.contains("HTTP 503"));
    assert!(upstream.contains("暂时不可用"));
}
#[test]
fn minimax_errors_distinguish_balance_auth_and_voice_without_echoing_provider_text() {
    for (code, expected) in [
        (1004, "认证"),
        (1008, "余额"),
        (2054, "音色"),
        (2022, "模型"),
    ] {
        let error = minimax_failure(
            &json!({"base_resp":{"status_code":code,"status_msg":"private-secret"}}),
        );
        assert!(error.contains(expected));
        assert!(error.contains(&code.to_string()));
        assert!(!error.contains("private-secret"));
    }
}
pub(super) fn profile(adapter: &str, base_url: String) -> SpeechProfile {
    SpeechProfile {
        language: None,
        speed: 1.0,
        speech_options: options::SpeechOptions::default(),
        doubao_style_prompt: None,
        id: "test-profile".into(),
        stage: "tts".into(),
        adapter: adapter.into(),
        base_url,
        model_id: "test-model".into(),
        voice: "test-voice".into(),
    }
}

#[test]
fn endpoint_and_routing_reject_unsafe_configuration() {
    let mut p = profile("openai_audio_speech", "https://example.com/v1/".into());
    assert_eq!(
        endpoint(&p).unwrap().as_str(),
        "https://example.com/v1/audio/speech"
    );
    for address in [
        "http://example.com/v1",
        "https://secret@example.com/v1",
        "https://example.com/v1?key=secret",
        "https://example.com/v1/audio/speech",
    ] {
        p.base_url = address.into();
        assert!(endpoint(&p).is_err());
    }
    p.base_url = "http://[::1]:9000/v1".into();
    assert!(endpoint(&p).is_ok());
    p.voice.clear();
    assert!(endpoint(&p).is_err());
    let routing = Routing {
        preview_device_id: "speakers".into(),
        send_device_id: "virtual".into(),
        monitor_enabled: false,
        send_volume: default_send_volume(),
    };
    assert_eq!(routing.destination(&Route::Preview).unwrap(), "speakers");
    assert_eq!(routing.destination(&Route::Send).unwrap(), "virtual");
    assert_eq!(
        Routing {
            send_device_id: "speakers".into(),
            ..routing
        }
        .destination(&Route::Send)
        .unwrap(),
        "speakers"
    );
}

#[test]
fn registry_handles_early_cancel_busy_and_stale_stop() {
    let state = SpeechState::default();
    state.cancel("early".into()).unwrap();
    assert!(state.begin("early").is_err());
    let old = state.begin("old").unwrap();
    assert!(state.begin("new").is_err());
    state.cancel("old".into()).unwrap();
    assert!(old.active.token.is_cancelled());
    drop(old);
    let new = state.begin("new").unwrap();
    state.cancel("old".into()).unwrap();
    assert!(!new.active.token.is_cancelled());
    drop(new);
    for n in 0..100 {
        state.cancel(format!("missing-{n}")).unwrap();
    }
    assert_eq!(state.0.lock().unwrap().cancelled.len(), 64);
    assert!(state.begin("after").is_ok());
}

#[test]
fn final_outcome_preserves_cancellation_and_real_failure_priority() {
    for (synthesized, played, expected, phase) in [
        (Ok(()), Ok(()), Ok(()), "completed"),
        (Ok(()), Err(STOPPED.into()), Err(STOPPED.into()), "stopped"),
        (Err(STOPPED.into()), Ok(()), Err(STOPPED.into()), "stopped"),
        (
            Err(STOPPED.into()),
            Err(STOPPED.into()),
            Err(STOPPED.into()),
            "stopped",
        ),
        (
            Err("provider failed".into()),
            Err(STOPPED.into()),
            Err("provider failed".into()),
            "failed",
        ),
        (
            Err(STOPPED.into()),
            Err("device failed".into()),
            Err("device failed".into()),
            "failed",
        ),
        (
            Err("provider failed".into()),
            Err("device failed".into()),
            Err("provider failed".into()),
            "failed",
        ),
        (
            Ok(()),
            Err("worker failed".into()),
            Err("worker failed".into()),
            "failed",
        ),
    ] {
        assert_eq!(speech_outcome(synthesized, played), (expected, phase));
    }
}

#[tokio::test]
async fn cancel_after_synthesis_while_waiting_for_playback_reports_stopped() {
    let state = SpeechState::default();
    let job = state.begin("playing").unwrap();
    let token = job.active.token.clone();
    let (ready_tx, ready_rx) = tokio::sync::oneshot::channel();
    let worker = tokio::spawn(async move {
        ready_tx.send(()).unwrap();
        token.cancelled().await;
        Err(STOPPED.to_string())
    });
    ready_rx.await.unwrap();
    assert!(!job.active.token.is_cancelled());
    state.cancel("playing".into()).unwrap();
    assert_eq!(
        speech_outcome(Ok(()), worker.await.unwrap()),
        (Err(STOPPED.into()), "stopped")
    );
    drop(job);
    assert!(state.begin("next").is_ok());
}

#[test]
fn decode_generated_mp3_and_reject_invalid_audio_and_cancel() {
    let token = CancellationToken::new();
    let source = decode(MP3.to_vec(), &token).unwrap();
    assert_eq!(source.channels().get(), 1);
    assert_eq!(source.sample_rate().get(), 32_000);
    let samples: Vec<f32> = source.collect();
    assert!(samples.len() >= 3200 && samples.len() < 10000);
    assert!(samples.iter().any(|sample| sample.abs() > 0.01));
    assert!(decode(b"not audio".to_vec(), &token).is_err());
    token.cancel();
    assert!(decode(MP3.to_vec(), &token).is_err());
    let mut bytes = vec![0; MAX_AUDIO - 1];
    assert!(append_audio(&mut bytes, &[1, 2]).is_err());
    assert_eq!(bytes.len(), MAX_AUDIO - 1);
}

#[test]
fn streaming_mp3_with_unfinalized_frame_count_decodes_without_gapless_underflow() {
    let mut audio = MP3.to_vec();
    let info = audio
        .windows(4)
        .position(|bytes| bytes == b"Info" || bytes == b"Xing")
        .unwrap();
    // Reproduce a live TTS stream header: unknown final frame count, valid encoder padding.
    audio[info + 8..info + 12].copy_from_slice(&0_u32.to_be_bytes());
    let samples: Vec<f32> = decode(audio, &CancellationToken::new()).unwrap().collect();
    assert!(samples.len() > 3200);
    assert!(samples.iter().any(|sample| sample.abs() > 0.01));
}

fn http_server(status: &str, body: Vec<u8>) -> (String, std::thread::JoinHandle<String>) {
    let status = status.to_string();
    http_server_with(move |stream| {
        write!(stream, "HTTP/1.1 {status}\r\nContent-Length: {}\r\nContent-Type: audio/mpeg\r\nConnection: close\r\n\r\n", body.len()).unwrap();
        stream.write_all(&body).unwrap();
    })
}

fn http_server_with(
    respond: impl FnOnce(&mut std::net::TcpStream) + Send + 'static,
) -> (String, std::thread::JoinHandle<String>) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}/v1", listener.local_addr().unwrap());
    let task = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut received = Vec::new();
        let mut chunk = [0; 4096];
        loop {
            let size = stream.read(&mut chunk).unwrap();
            assert!(size > 0);
            received.extend_from_slice(&chunk[..size]);
            if let Some(end) = received.windows(4).position(|bytes| bytes == b"\r\n\r\n") {
                let headers = String::from_utf8_lossy(&received[..end]);
                let length = headers
                    .lines()
                    .find_map(|line| {
                        line.to_lowercase()
                            .strip_prefix("content-length: ")
                            .and_then(|s| s.parse::<usize>().ok())
                    })
                    .unwrap();
                if received.len() >= end + 4 + length {
                    break;
                }
            }
        }
        respond(&mut stream);
        String::from_utf8(received).unwrap()
    });
    (address, task)
}

#[tokio::test]
async fn doubao_assembles_audio_across_http_chunks_and_encodes_the_voice_path() {
    let (address, server) = http_server_with(|stream| {
        stream.write_all(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nContent-Type: text/plain\r\n\r\n").unwrap();
        for chunk in [
            "{\"event\":\"ready\"}\n{\"event\":\"au",
            "dio\",\"audio\":\"AQI=\"}\r\n{\"event\":\"audio\",\"audio\":\"\\/wQ=\"}\n",
            "{\"event\":\"final\",\"is_final\":true,\"reason\":\"TTS_STREAM_FINAL_REASON_CLOSED\"}",
        ] {
            write!(stream, "{:x}\r\n{chunk}\r\n", chunk.len()).unwrap();
        }
        stream.write_all(b"0\r\n\r\n").unwrap();
    });
    let mut p = profile(doubao::ADAPTER, format!("{address}/text-to-speech/"));
    p.model_id = "doubao-seed-tts-3.0".into();
    p.voice = "voice/语音".into();
    p.language = Some("粤语".into());
    p.speed = 1.25;
    p.doubao_style_prompt = Some("  语气平静克制。  ".into());
    let audio = synthesize(&p, endpoint(&p).unwrap(), "最近點呀？", "mock-key")
        .await
        .unwrap();
    assert_eq!(audio, [1, 2, 255, 4]);
    let request = server.join().unwrap();
    assert!(request.starts_with("POST /v1/text-to-speech/voice%2F%E8%AF%AD%E9%9F%B3/streaming "));
    let (headers, payload) = request.split_once("\r\n\r\n").unwrap();
    assert!(headers.to_lowercase().contains("x-api-key: mock-key"));
    let payload: Value = serde_json::from_str(payload).unwrap();
    assert_eq!(
        payload,
        json!({"model_id":"doubao-seed-tts-3.0","text":"最近點呀？","language_code":"yue","output_format":{"format":"mp3","sample_rate":24000},"voice_settings":{"speed":1.25,"instructions":["语气平静克制。"]},"enable_subtitle":false})
    );
}

#[tokio::test]
async fn doubao_buffers_decodable_mp3_and_rejects_a_missing_final_or_provider_error() {
    use base64::{engine::general_purpose::STANDARD, Engine};

    let audio = json!({"event":"audio","audio":STANDARD.encode(MP3)});
    let final_event =
        json!({"event":"final","is_final":true,"reason":"TTS_STREAM_FINAL_REASON_CLOSED"});
    let (address, server) = http_server("200 OK", format!("{audio}\n{final_event}\n").into_bytes());
    let mut p = profile(doubao::ADAPTER, address);
    p.doubao_style_prompt = Some("  \n  ".into());
    let result = synthesize(&p, endpoint(&p).unwrap(), "你好", "mock-key")
        .await
        .unwrap();
    assert_eq!(result, MP3);
    assert!(decode(result, &CancellationToken::new()).is_ok());
    let request = server.join().unwrap();
    let payload: Value = serde_json::from_str(request.split_once("\r\n\r\n").unwrap().1).unwrap();
    assert_eq!(payload["output_format"]["format"], "mp3");
    assert_eq!(payload["language_code"], "auto");
    assert_eq!(payload["voice_settings"], json!({"speed": 1.0}));

    for (body, expected) in [
        (format!("{audio}\n"), "语音响应中断。"),
        (
            format!(
                "{audio}\n{{\"event\":\"error\",\"error\":{{\"message\":\"private text\"}}}}\n"
            ),
            "豆包语音合成失败，请检查模型和音色或稍后重试。",
        ),
    ] {
        let (address, server) = http_server("200 OK", body.into_bytes());
        let p = profile(doubao::ADAPTER, address);
        let error = synthesize(&p, endpoint(&p).unwrap(), "你好", "mock-key")
            .await
            .unwrap_err();
        assert_eq!(error, expected);
        server.join().unwrap();
    }
}

#[tokio::test]
async fn doubao_distinguishes_auth_credits_and_permission_without_echoing_the_response() {
    for (status, expected) in [
        ("401 Unauthorized", "认证失败"),
        ("402 Payment Required", "额度不足"),
        ("403 Forbidden", "所属项目"),
    ] {
        let (address, server) = http_server(status, b"private provider detail".to_vec());
        let p = profile(doubao::ADAPTER, address);
        let error = synthesize(&p, endpoint(&p).unwrap(), "Hi", "mock-key")
            .await
            .unwrap_err();
        assert!(error.contains(expected));
        assert!(error.contains(&format!("HTTP {}", &status[..3])));
        assert!(!error.contains("private provider detail"));
        server.join().unwrap();
    }
}

#[tokio::test]
async fn openai_http_sends_exact_profile_and_returns_decodable_audio() {
    let (address, server) = http_server("200 OK", MP3.to_vec());
    let mut p = profile("openai_audio_speech", address);
    p.speed = 1.25;
    let audio = synthesize(&p, endpoint(&p).unwrap(), "你好", "mock-key")
        .await
        .unwrap();
    assert_eq!(audio, MP3);
    assert!(decode(audio, &CancellationToken::new()).is_ok());
    let request = server.join().unwrap();
    assert!(request.starts_with("POST /v1/audio/speech "));
    assert!(request
        .to_lowercase()
        .contains("authorization: bearer mock-key"));
    let payload: Value = serde_json::from_str(request.split("\r\n\r\n").nth(1).unwrap()).unwrap();
    assert_eq!(
        payload,
        json!({"model":"test-model","voice":"test-voice","input":"你好","response_format":"mp3","speed":1.25})
    );
}

#[tokio::test]
async fn authentication_error_does_not_echo_provider_body_or_secret() {
    let (address, server) = http_server(
        "401 Unauthorized",
        b"mock-key private provider error".to_vec(),
    );
    let p = profile("openai_audio_speech", address);
    let error = synthesize(&p, endpoint(&p).unwrap(), "hello", "mock-key")
        .await
        .unwrap_err();
    assert!(error.contains("认证"));
    assert!(!error.contains("mock-key"));
    assert!(!error.contains("private"));
    server.join().unwrap();
}

#[tokio::test]
async fn cancellation_drops_a_waiting_connection() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let p = profile(
        "openai_audio_speech",
        format!("http://{}", listener.local_addr().unwrap()),
    );
    let token = CancellationToken::new();
    let cancel = token.clone();
    let stop = async {
        let (_socket, _) = listener.accept().await.unwrap();
        cancel.cancel();
        tokio::time::sleep(Duration::from_millis(100)).await;
    };
    let call = synthesize_cancellable(&p, endpoint(&p).unwrap(), "hello", "mock-key", &token);
    let (result, _) = tokio::join!(call, stop);
    assert_eq!(result.unwrap_err(), STOPPED);
}

#[tokio::test]
async fn minimax_websocket_orders_messages_and_combines_audio_chunks() {
    for (language, boost) in [
        ("日语", "Japanese"),
        ("粤语", "Chinese,Yue"),
        ("芬兰语", "Finnish"),
        ("俄语", "Russian"),
        ("德语", "German"),
    ] {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut p = profile(
            "minimax_tts_ws",
            format!("ws://{}", listener.local_addr().unwrap()),
        );
        p.language = Some(language.into());
        p.speed = 1.35;
        let server = async {
            let (stream, _) = listener.accept().await.unwrap();
            let mut ws = tokio_tungstenite::accept_async(stream).await.unwrap();
            ws.send(Message::Text(
                json!({"event":"connected_success","base_resp":{"status_code":0}})
                    .to_string()
                    .into(),
            ))
            .await
            .unwrap();
            let start: Value =
                serde_json::from_str(ws.next().await.unwrap().unwrap().to_text().unwrap()).unwrap();
            assert_eq!(start["event"], "task_start");
            assert_eq!(start["language_boost"], boost);
            assert_eq!(start["voice_setting"]["voice_id"], "test-voice");
            assert_eq!(start["voice_setting"]["speed"], 1.35);
            assert_eq!(start["audio_setting"]["format"], "mp3");
            ws.send(Message::Text(
                json!({"event":"task_started"}).to_string().into(),
            ))
            .await
            .unwrap();
            let text: Value =
                serde_json::from_str(ws.next().await.unwrap().unwrap().to_text().unwrap()).unwrap();
            assert_eq!(text["text"], "hello");
            for (index, chunk) in MP3.chunks(MP3.len().div_ceil(2)).enumerate() {
                ws.send(Message::Text(
                    json!({"data":{"audio":hex::encode(chunk)},"is_final":index==1})
                        .to_string()
                        .into(),
                ))
                .await
                .unwrap();
            }
            let finish: Value =
                serde_json::from_str(ws.next().await.unwrap().unwrap().to_text().unwrap()).unwrap();
            assert_eq!(finish["event"], "task_finish");
            let _ = ws.close(None).await;
        };
        let (audio, _) = tokio::join!(
            synthesize(&p, endpoint(&p).unwrap(), "hello", "mock-key"),
            server
        );
        assert_eq!(audio.unwrap(), MP3);
    }
}

#[tokio::test]
async fn minimax_rejects_failed_handshake_without_echoing_message() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let p = profile(
        "minimax_tts_ws",
        format!("ws://{}", listener.local_addr().unwrap()),
    );
    let server = async {
        let (stream, _) = listener.accept().await.unwrap();
        let mut ws = tokio_tungstenite::accept_async(stream).await.unwrap();
        ws.send(Message::Text(
            json!({"event":"task_failed","base_resp":{"status_code":1004,"status_msg":"mock-key"}})
                .to_string()
                .into(),
        ))
        .await
        .unwrap();
    };
    let (result, _) = tokio::join!(
        synthesize(&p, endpoint(&p).unwrap(), "hello", "mock-key"),
        server
    );
    let error = result.unwrap_err();
    assert!(!error.contains("mock-key"));
}

#[test]
fn monitoring_is_live_request_scoped_and_early_overrides_are_bounded() {
    let state = SpeechState::default();
    state.set_monitoring("first", false).unwrap();
    let first = state.begin_playback("first", true, None).unwrap();
    assert!(!first.active.monitor.load(Ordering::SeqCst));
    state.set_monitoring("first", true).unwrap();
    assert!(first.active.monitor.load(Ordering::SeqCst));
    assert!(!first.active.token.is_cancelled());
    drop(first);
    let next = state.begin_playback("next", false, None).unwrap();
    state.set_monitoring("first", true).unwrap();
    assert!(!next.active.monitor.load(Ordering::SeqCst));
    for n in 0..100 {
        state.set_monitoring(&format!("missing-{n}"), true).unwrap();
    }
    assert_eq!(state.0.lock().unwrap().monitor_overrides.len(), 64);
    state.stop_all();
    assert!(next.active.token.is_cancelled());
}

#[test]
fn monitoring_requires_a_preview_when_enabled_on_send_route() {
    let mut routing: Routing = serde_json::from_value(
        json!({"previewDeviceId":"","sendDeviceId":"virtual","monitorEnabled":true}),
    )
    .unwrap();
    assert!(routing.destination(&Route::Send).is_err());
    routing.monitor_enabled = false;
    assert_eq!(routing.destination(&Route::Send).unwrap(), "virtual");
}

#[test]
fn system_defaults_are_valid_for_both_routes_with_or_without_monitoring() {
    for enabled in [false, true] {
        let routing = Routing {
            preview_device_id: crate::platform::SYSTEM_DEFAULT_OUTPUT.into(),
            send_device_id: crate::platform::SYSTEM_DEFAULT_OUTPUT.into(),
            monitor_enabled: enabled,
            send_volume: default_send_volume(),
        };
        assert_eq!(
            routing.destination(&Route::Preview).unwrap(),
            crate::platform::SYSTEM_DEFAULT_OUTPUT
        );
        assert_eq!(
            routing.destination(&Route::Send).unwrap(),
            crate::platform::SYSTEM_DEFAULT_OUTPUT
        );
    }
}

#[test]
fn speed_defaults_and_bounds_are_checked_before_connecting() {
    let old: SpeechProfile = serde_json::from_value(json!({"id":"old","stage":"tts","adapter":"minimax_tts_ws","baseUrl":"wss://example.com","modelId":"m","voice":"v"})).unwrap();
    assert_eq!(old.speed, 1.0);
    let mut p = profile("minimax_tts_ws", "wss://example.com".into());
    for speed in [0.49, 2.01, f64::NAN, f64::INFINITY] {
        p.speed = speed;
        assert!(endpoint(&p).is_err());
    }
    for speed in [0.5, 1.0, 1.35, 2.0] {
        p.speed = speed;
        assert!(endpoint(&p).is_ok());
    }
}
