use super::*;
use crate::asr::realtime::Sentence;
use crate::providers::{PendingTranslationContext, TranslationContext};
use futures_util::{stream::FuturesUnordered, StreamExt};
use std::{collections::VecDeque, future::Future};
use tokio::{sync::mpsc, time::Instant};
use tokio_util::sync::CancellationToken;

pub(super) const QUEUE_CAPACITY: usize = 32;

pub(super) fn translation_error(request: &ListeningRequest, sentence: &Sentence) -> ListeningEvent {
    ListeningEvent::TranslationError {
        session_id: request.session_id.clone(),
        generation: request.generation,
        segment_id: segment_id(&request.session_id, request.generation, sentence.id),
        revision: sentence.revision,
    }
}

/// Both ASR transports publish originals first and share the same translation budget.
pub(super) async fn run(
    request: &ListeningRequest,
    token: &CancellationToken,
    translation: &crate::providers::TranslationSession<'_>,
    queue: CaptionReceiver,
    emit: impl Fn(ListeningEvent) -> Result<(), String>,
) -> Result<(), String> {
    translate_chunks(
        token,
        queue,
        match request.subtitle_context_mode {
            SubtitleContextMode::Conversation => CHAT_BUDGET,
            SubtitleContextMode::Standard => Duration::from_secs(15),
        },
        |sentence, context| async move {
            translation
                .translate_with_context(
                    &sentence.text,
                    &request.source_language,
                    &request.target_language,
                    token,
                    &context,
                )
                .await
        },
        |sentence, result| {
            emit(match result {
                Ok(text) => ListeningEvent::Translation {
                    session_id: request.session_id.clone(),
                    generation: request.generation,
                    segment_id: segment_id(&request.session_id, request.generation, sentence.id),
                    revision: sentence.revision,
                    text,
                    source_text: None,
                },
                Err(_) => translation_error(request, &sentence),
            })
        },
        |metrics| {
            emit(ListeningEvent::TranslationMetrics {
                session_id: request.session_id.clone(),
                generation: request.generation,
                metrics,
            })
        },
    )
    .await
}

pub(super) struct QueuedCaption {
    ready: Option<String>,
    shareable: bool,
    sentence: Sentence,
    queued: Instant,
    context: PendingTranslationContext,
    version: Option<Arc<std::sync::atomic::AtomicU32>>,
}
impl From<Sentence> for QueuedCaption {
    fn from(sentence: Sentence) -> Self {
        Self::new(sentence, PendingTranslationContext::default())
    }
}

impl QueuedCaption {
    pub(super) fn prepare(
        mut self,
        request: &ListeningRequest,
        translation: &crate::providers::TranslationSession<'_>,
    ) -> Self {
        (self.ready, self.shareable) = translation.quick_reply(
            &self.sentence.text,
            &request.source_language,
            &request.target_language,
            &self.context,
        );
        self
    }
    pub(super) fn with_version(mut self, version: Arc<std::sync::atomic::AtomicU32>) -> Self {
        self.version = Some(version);
        self
    }
    pub(super) fn new(sentence: Sentence, context: PendingTranslationContext) -> Self {
        Self {
            sentence,
            queued: Instant::now(),
            ready: None,
            shareable: false,
            context,
            version: None,
        }
    }
}

// A bounded deque allows eviction at the old end. A single wakeup is
// sufficient because the consumer always checks the deque before sleeping.
const CHAT_BUDGET: Duration = Duration::from_secs(8);
const PRIORITIZE_AFTER: Duration = Duration::from_millis(1500);
type Backlog = Arc<std::sync::Mutex<VecDeque<QueuedCaption>>>;

pub(super) struct CaptionSender {
    backlog: Backlog,
    capacity: usize,
    wake: mpsc::Sender<()>,
}
pub(super) struct CaptionReceiver {
    // This queue belongs to one session with fixed language, prompt and model.
    fetching: std::collections::HashSet<String>,
    backlog: Backlog,
    wake: mpsc::Receiver<()>,
}
pub(super) fn channel(capacity: usize) -> (CaptionSender, CaptionReceiver) {
    assert!(capacity > 0);
    let backlog = Backlog::default();
    let (tx, rx) = mpsc::channel(1);
    (
        CaptionSender {
            backlog: backlog.clone(),
            capacity,
            wake: tx,
        },
        CaptionReceiver {
            backlog,
            wake: rx,
            fetching: Default::default(),
        },
    )
}
impl CaptionReceiver {
    fn len(&self) -> usize {
        self.backlog.lock().unwrap().len()
    }

    fn finish_phrase(&mut self, phrase: &str, result: &Result<String, String>) {
        if !self.fetching.remove(phrase) {
            return;
        }
        // A newer turn may take the free HTTP slot immediately. Deliver existing
        // waiters through the ready path, keeping their own revision and deadline.
        if let Ok(reply) = result {
            for job in self.backlog.lock().unwrap().iter_mut() {
                if job.shareable && job.sentence.text == phrase {
                    job.ready = Some(reply.clone());
                }
            }
        }
    }

    async fn recv(&mut self, can_start: bool, budget: Duration) -> Option<QueuedCaption> {
        loop {
            let expiry = {
                let mut jobs = self.backlog.lock().unwrap();
                if let Some(oldest) = jobs.front().map(|job| job.queued) {
                    let deadline = oldest + budget;
                    if deadline <= Instant::now() {
                        return jobs.pop_front();
                    }
                    // Local and cached replies do not require an HTTP slot.
                    if let Some(i) = jobs.iter_mut().position(|job| {
                        // A correction may have turned the preceding line into a
                        // negative question since we prepared the local reply.
                        if job.ready.is_some()
                            && !job.shareable
                            && !job.context.clone().resolve().allows_local_reply()
                        {
                            job.ready = None;
                        }
                        job.ready.is_some()
                    }) {
                        return jobs.remove(i);
                    }
                    if can_start {
                        // Keep duplicate waiters out of the three network slots.
                        // A failure releases them to retry independently.
                        let eligible = |job: &QueuedCaption| {
                            !job.shareable || !self.fetching.contains(&job.sentence.text)
                        };
                        let index = if oldest.elapsed() >= PRIORITIZE_AFTER {
                            jobs.iter().rposition(eligible)
                        } else {
                            jobs.iter().position(eligible)
                        };
                        if let Some(i) = index {
                            return jobs.remove(i);
                        }
                    }
                    Some(deadline)
                } else {
                    None
                }
            };
            // A full set of newer requests must not strand an old caption.
            // The caller polls us again whenever a translation slot opens.
            if let Some(deadline) = expiry {
                tokio::select! {
                    _ = tokio::time::sleep_until(deadline) => {},
                    _ = self.wake.recv(), if !self.wake.is_closed() || !self.wake.is_empty() => {},
                }
            } else {
                self.wake.recv().await?;
            }
        }
    }
}

pub(super) fn enqueue_caption(
    queue: &CaptionSender,
    caption: QueuedCaption,
    overflow: impl FnOnce(Sentence) -> Result<(), String>,
) -> Result<(), String> {
    let evicted = {
        let mut jobs = queue.backlog.lock().unwrap();
        let evicted = if jobs.len() >= queue.capacity {
            jobs.pop_front()
        } else {
            None
        };
        jobs.push_back(caption);
        evicted
    };
    if let Err(mpsc::error::TrySendError::Closed(_)) = queue.wake.try_send(()) {
        return Err("字幕翻译任务已结束。".into());
    }
    if let Some(old) = evicted {
        if old
            .version
            .as_ref()
            .is_none_or(|v| v.load(Ordering::Relaxed) == old.sentence.revision)
        {
            overflow(old.sentence)?;
        }
    }
    Ok(())
}

#[derive(Default)]
struct Measurements {
    samples: VecDeque<[u64; 3]>,
    completed: u64,
    failed: u64,
}
impl Measurements {
    fn record(&mut self, queue_ms: u64, request_ms: u64, success: bool) {
        self.completed += 1;
        self.failed += u64::from(!success);
        self.samples
            .push_back([queue_ms, request_ms, queue_ms.saturating_add(request_ms)]);
        if self.samples.len() > 128 {
            self.samples.pop_front();
        }
    }
    fn report(&self, queued: usize, inflight: usize) -> TranslationMetrics {
        let percentile = |column, percent: usize| {
            let mut values: Vec<u64> = self.samples.iter().map(|sample| sample[column]).collect();
            values.sort_unstable();
            if values.is_empty() {
                0
            } else {
                values[(values.len() * percent).div_ceil(100) - 1]
            }
        };
        TranslationMetrics {
            completed: self.completed,
            failed: self.failed,
            sample_count: self.samples.len(),
            queued,
            inflight,
            queue_p50_ms: percentile(0, 50),
            queue_p95_ms: percentile(0, 95),
            request_p50_ms: percentile(1, 50),
            request_p95_ms: percentile(1, 95),
            total_p50_ms: percentile(2, 50),
            total_p95_ms: percentile(2, 95),
        }
    }
}

async fn translate_chunks<F, Fut, E, M>(
    token: &CancellationToken,
    mut queue: CaptionReceiver,
    budget: Duration,
    mut translate: F,
    mut emit: E,
    mut metrics: M,
) -> Result<(), String>
where
    F: FnMut(Sentence, TranslationContext) -> Fut,
    Fut: Future<Output = Result<String, String>>,
    E: FnMut(Sentence, Result<String, String>) -> Result<(), String>,
    M: FnMut(TranslationMetrics) -> Result<(), String>,
{
    let mut pending = FuturesUnordered::new();
    let mut closed = false;
    let mut measurements = Measurements::default();
    loop {
        if closed && pending.is_empty() {
            return Ok(());
        }
        let can_start = pending.len() < 3;
        tokio::select! { biased;
            _ = token.cancelled() => return Ok(()),
            result = pending.next(), if !pending.is_empty() => {
                let (sentence, text, queue_ms, request_ms, version): (Sentence, Result<String, String>, u64, u64, Option<Arc<std::sync::atomic::AtomicU32>>) = result.unwrap();
                queue.finish_phrase(&sentence.text, &text);
                measurements.record(queue_ms, request_ms, text.is_ok());
                if !token.is_cancelled() { metrics(measurements.report(queue.len(), pending.len()))?; }
                // A provider final can supersede a request already in flight. Even a stale
                // failure must not stop the corrected caption or the listening session.
                if version.is_some_and(|v| v.load(Ordering::Relaxed) != sentence.revision) { continue; }
                // Translation failures belong to this caption. Network, quota and
                // authentication errors must not tear down the ASR connection.
                if !token.is_cancelled() { emit(sentence, text)?; }
            },
            next = queue.recv(can_start, budget), if !closed => {
                if let Some(queued) = next {
                    let queue_ms = queued.queued.elapsed().as_millis() as u64;
                    let sentence = queued.sentence;
                    let version = queued.version;
                    if version.as_ref().is_some_and(|v| v.load(Ordering::Relaxed) != sentence.revision) { continue; }
                    let deadline = queued.queued + budget;
                    if deadline <= Instant::now() {
                        measurements.record(queue_ms, 0, false);
                        metrics(measurements.report(queue.len(), pending.len()))?;
                        emit(sentence, Err("字幕翻译超时。".into()))?;
                        continue;
                    }
                    if let Some(reply) = queued.ready {
                        measurements.record(queue_ms, 0, true);
                        metrics(measurements.report(queue.len(), pending.len()))?;
                        emit(sentence, Ok(reply))?;
                        continue;
                    }
                    if queued.shareable {
                        queue.fetching.insert(sentence.text.clone());
                    }
                    let request = translate(sentence.clone(), queued.context.resolve());
                    pending.push(async move {
                        let started = Instant::now();
                        let text = tokio::time::timeout_at(deadline, request).await
                            .unwrap_or_else(|_| Err("字幕翻译超时。".into()));
                        (sentence, text, queue_ms, started.elapsed().as_millis() as u64, version)
                    });
                    metrics(measurements.report(queue.len(), pending.len()))?;
                } else { closed = true; }
            },
        }
    }
}

#[cfg(test)]
mod tests;
