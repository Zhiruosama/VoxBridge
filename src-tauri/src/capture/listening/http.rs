use super::*;
use crate::asr::realtime::Sentence;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

pub(super) const AUDIO_CAPACITY: usize = 4;

pub(super) async fn process_segments(
    request: &ListeningRequest,
    key: &str,
    translation: &crate::providers::TranslationSession<'_>,
    token: &CancellationToken,
    mut receiver: mpsc::Receiver<QueuedSegment>,
    skipped: &AtomicU64,
    emit: impl Fn(ListeningEvent) -> Result<(), String>,
) -> Result<(), String> {
    let (tx, rx) = translations::channel(translations::QUEUE_CAPACITY);
    let recognize = async {
        let mut history = crate::providers::ContextWindow::new(request.subtitle_context_mode);
        while let Some(segment) = receiver.recv().await {
            if segment.created.elapsed() > Duration::from_secs(20) {
                skipped.fetch_add(1, Ordering::Relaxed);
                continue;
            }
            let audio = segment.audio;
            let recognized = crate::asr::recognize_with_language(
                &request.asr_profile,
                &audio.wav,
                &request.source_language,
                key,
                token,
            )
            .await?;
            if token.is_cancelled() {
                return Ok(());
            }
            if recognized.text.trim().is_empty() {
                continue;
            }
            let sentence = Sentence {
                id: audio.sequence,
                revision: 1,
                text: recognized.text,
                final_text: true,
                start_ms: audio.start_ms,
                speaker_id: None,
            };
            emit(ListeningEvent::Transcript {
                session_id: request.session_id.clone(),
                generation: request.generation,
                segment_id: segment_id(&request.session_id, request.generation, sentence.id),
                revision: sentence.revision,
                text: sentence.text.clone(),
                r#final: true,
                correction: false,
                start_ms: request.offset_ms.saturating_add(sentence.start_ms),
                speaker_id: None,
            })?;
            let context = history.before(sentence.id, sentence.start_ms);
            history.record(sentence.id, sentence.start_ms, &sentence.text);
            // A missed translation is not a dropped audio segment. Keep accepting speech.
            translations::enqueue_caption(
                &tx,
                translations::QueuedCaption::new(sentence, context).prepare(request, translation),
                |sentence| emit(translations::translation_error(request, &sentence)),
            )?;
        }
        drop(tx);
        Ok(())
    };
    let translate = translations::run(request, token, translation, rx, &emit);
    tokio::select! { biased;
        _ = token.cancelled() => Ok(()),
        _ = translation.token.cancelled() => Ok(()),
        result = async { tokio::try_join!(recognize, translate) } => result.map(|_| ()),
    }
}

pub(super) async fn run(
    request: &ListeningRequest,
    on_event: &tauri::ipc::Channel<ListeningEvent>,
    token: &CancellationToken,
    asr_token: &CancellationToken,
    translation: &crate::providers::TranslationSession<'_>,
    key: &str,
) -> Result<(), String> {
    let skipped = Arc::new(AtomicU64::new(0));
    let (sender, receiver) = mpsc::channel(AUDIO_CAPACITY);
    send(
        on_event,
        ListeningEvent::Progress {
            session_id: request.session_id.clone(),
            generation: request.generation,
            phase: "starting",
            sample_rate: 0,
            frames: 0,
            rms: 0.0,
            audio_quality: None,
            dropped_frames: 0,
            dropped_segments: 0,
            discontinuities: 0,
        },
    )?;
    let channel = on_event.clone();
    let worker_token = token.clone();
    let id = request.session_id.clone();
    let capture_skipped = skipped.clone();
    let source = request.source.clone();
    let generation = request.generation;
    let worker = tauri::async_runtime::spawn_blocking(move || {
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            capture_segments(
                source,
                id,
                worker_token.clone(),
                sender,
                |event| send(&channel, event),
                capture_skipped,
                generation,
            )
        }))
        .unwrap_or_else(|_| Err("监听采集任务异常退出。".into()));
        worker_token.cancel();
        result
    });
    let processed = tokio::select! { biased;
        _ = asr_token.cancelled() => Ok(()),
        result = process_segments(request, key, translation, token, receiver, &skipped, |event| send(on_event, event)) => result,
    };
    token.cancel();
    let captured = worker
        .await
        .map_err(|_| "监听采集任务异常退出。".to_string())
        .and_then(|result| result);
    captured.and(processed)
}
