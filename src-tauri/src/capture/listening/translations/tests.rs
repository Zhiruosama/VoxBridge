use super::*;
use std::sync::Mutex;

fn insert(tx: &CaptionSender, caption: QueuedCaption) {
    enqueue_caption(tx, caption, |_| panic!("unexpected overflow")).unwrap();
}

#[tokio::test(start_paused = true)]
async fn local_replies_bypass_stalls_and_duplicate_waiters_do_not_fill_slots() {
    let token = CancellationToken::new();
    let (tx, rx) = channel(8);
    for id in 1..=5 {
        let mut job = QueuedCaption::from(caption(id));
        if id <= 3 {
            job.sentence.text = "Thanks.".into();
            job.shareable = true;
        }
        insert(&tx, job);
    }
    let started = Mutex::new(Vec::new());
    let begin = Instant::now();
    let worker = translate_chunks(
        &token,
        rx,
        CHAT_BUDGET,
        |s, _| {
            started.lock().unwrap().push(s.id);
            async { std::future::pending().await }
        },
        |s, result| {
            assert_eq!(s.id, 6);
            assert_eq!(result.unwrap(), "嗯。");
            assert_eq!(begin.elapsed(), Duration::from_millis(100));
            token.cancel();
            Ok(())
        },
        |_| Ok(()),
    );
    let feed = async {
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(*started.lock().unwrap(), [1, 4, 5]);
        let mut local = QueuedCaption::from(caption(6));
        local.ready = Some("嗯。".into());
        insert(&tx, local);
        drop(tx);
    };
    let (result, ()) = tokio::join!(worker, feed);
    result.unwrap();
    assert!(token.is_cancelled());
}

#[tokio::test(start_paused = true)]
async fn a_corrected_negative_question_prevents_a_stale_local_reply() {
    let (tx, mut rx) = channel(4);
    let mut history = crate::providers::ContextWindow::default();
    history.record(1, 0, "You called?");
    let mut job = QueuedCaption::new(caption(2), history.before(2, 1000));
    job.sentence.text = "Yeah.".into();
    job.ready = Some("嗯。".into());
    insert(&tx, job);
    history.record(1, 0, "You didn't call?");
    drop(tx);

    let job = rx.recv(true, CHAT_BUDGET).await.unwrap();
    assert_eq!(job.ready, None);
    assert_eq!(job.context.resolve().sources(), ["You didn't call?"]);
}

#[tokio::test(start_paused = true)]
async fn repeated_phrase_is_delivered_even_if_newer_requests_occupy_all_slots() {
    let (tx, rx) = channel(8);
    for id in 1..=5 {
        let mut job = QueuedCaption::from(caption(id));
        if id <= 2 {
            job.sentence.text = "Thanks.".into();
            job.shareable = true;
        }
        insert(&tx, job);
    }
    drop(tx);
    let start = Instant::now();
    let mut delivered = Vec::new();
    translate_chunks(
        &CancellationToken::new(),
        rx,
        CHAT_BUDGET,
        |s, _| async move {
            assert_ne!(s.id, 2, "duplicate HTTP request");
            if s.id != 1 {
                std::future::pending::<()>().await;
            }
            tokio::time::sleep(Duration::from_secs(2)).await;
            Ok("谢谢。".into())
        },
        |s, result| {
            if s.id <= 2 {
                assert_eq!(result.unwrap(), "谢谢。");
                assert_eq!(start.elapsed(), Duration::from_secs(2));
                delivered.push(s.id);
            }
            Ok(())
        },
        |_| Ok(()),
    )
    .await
    .unwrap();
    assert_eq!(delivered, [1, 2]);
}

#[tokio::test(start_paused = true)]
async fn regression_expires_old_jobs_while_all_slots_are_busy_with_newer_turns() {
    let token = CancellationToken::new();
    let (tx, rx) = channel(8);
    for id in 1..=3 {
        insert(&tx, caption(id).into());
    }
    let start = Instant::now();
    let worker = translate_chunks(
        &token,
        rx,
        CHAT_BUDGET,
        |s, _| {
            assert_ne!(s.id, 4, "stale request started");
            async { std::future::pending().await }
        },
        |s, result| {
            assert!(result.is_err());
            if s.id == 4 {
                assert_eq!(start.elapsed(), CHAT_BUDGET + Duration::from_secs(1));
                token.cancel();
            }
            Ok(())
        },
        |_| Ok(()),
    );
    let feed = async {
        tokio::time::sleep(Duration::from_secs(1)).await;
        insert(&tx, caption(4).into());
        tokio::time::sleep(Duration::from_secs(6)).await;
        for id in 5..=7 {
            insert(&tx, caption(id).into());
        }
        drop(tx);
    };
    let (result, ()) = tokio::join!(worker, feed);
    result.unwrap();
    assert!(token.is_cancelled());
}

#[tokio::test(start_paused = true)]
async fn backlog_prefers_current_speech_and_bounds_wait_including_retries() {
    let token = CancellationToken::new();
    let (tx, rx) = channel(8);
    for id in 1..=5 {
        insert(&tx, caption(id).into());
    }
    let requested = Mutex::new(Vec::new());
    let emitted = Mutex::new(Vec::new());
    let worker = translate_chunks(
        &token,
        rx,
        CHAT_BUDGET,
        |s, _| {
            requested.lock().unwrap().push(s.id);
            async move {
                if s.id <= 3 {
                    std::future::pending::<()>().await;
                }
                Ok("完成".into())
            }
        },
        |s, result| {
            emitted.lock().unwrap().push((s.id, result.is_ok()));
            Ok(())
        },
        |_| Ok(()),
    );
    let feed = async {
        tokio::time::sleep(Duration::from_secs(6)).await;
        insert(&tx, caption(6).into());
        drop(tx);
    };
    let start = Instant::now();
    let (result, ()) = tokio::join!(worker, feed);
    result.unwrap();
    assert_eq!(start.elapsed(), CHAT_BUDGET);
    assert_eq!(requested.into_inner().unwrap(), [1, 2, 3, 6]);
    let mut emitted = emitted.into_inner().unwrap();
    emitted.sort();
    assert_eq!(
        emitted,
        [
            (1, false),
            (2, false),
            (3, false),
            (4, false),
            (5, false),
            (6, true)
        ]
    );
}

#[tokio::test(start_paused = true)]
async fn recent_caption_overtakes_backlog_before_expiry() {
    let (tx, mut rx) = channel(4);
    insert(&tx, caption(1).into());
    tokio::time::advance(PRIORITIZE_AFTER).await;
    insert(&tx, caption(2).into());
    drop(tx);
    assert_eq!(rx.recv(true, CHAT_BUDGET).await.unwrap().sentence.id, 2);
    assert_eq!(rx.recv(true, CHAT_BUDGET).await.unwrap().sentence.id, 1);
    assert!(rx.recv(true, CHAT_BUDGET).await.is_none());
}

fn caption(id: u64) -> Sentence {
    Sentence {
        id,
        revision: 1,
        text: format!("Short sentence {id}."),
        final_text: true,
        start_ms: 0,
        speaker_id: None,
    }
}

#[tokio::test(start_paused = true)]
async fn slow_caption_does_not_block_following_captions_or_get_cancelled_by_them() {
    let token = CancellationToken::new();
    let (tx, rx) = channel(32);
    for id in 1..=6 {
        insert(&tx, caption(id).into());
    }
    drop(tx);
    let observed = Mutex::new(Vec::new());
    translate_chunks(
        &token,
        rx,
        CHAT_BUDGET,
        |s, _| async move {
            tokio::time::sleep(Duration::from_millis(if s.id == 1 { 4000 } else { 200 })).await;
            Ok(format!("译文 {}", s.id))
        },
        |s, text| {
            assert_eq!(text.unwrap(), format!("译文 {}", s.id));
            observed.lock().unwrap().push(s.id);
            Ok(())
        },
        |_| Ok(()),
    )
    .await
    .unwrap();
    let results = observed.into_inner().unwrap();
    assert_eq!(results.len(), 6);
    assert_ne!(results[0], 1);
    assert_eq!(results.last(), Some(&1));
}

#[tokio::test(start_paused = true)]
async fn concurrency_is_bounded_and_stop_suppresses_all_pending_results() {
    let token = CancellationToken::new();
    let (tx, rx) = channel(32);
    for id in 1..=12 {
        insert(&tx, caption(id).into());
    }
    drop(tx);
    let requests = AtomicU64::new(0);
    let worker = translate_chunks(
        &token,
        rx,
        CHAT_BUDGET,
        |_, _| {
            requests.fetch_add(1, Ordering::Relaxed);
            async {
                tokio::time::sleep(Duration::from_secs(10)).await;
                Ok("结果".into())
            }
        },
        |_, _| panic!("no results after stop"),
        |_| Ok(()),
    );
    let drive = async {
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(requests.load(Ordering::Relaxed), 3);
        token.cancel();
    };
    let (result, ()) = tokio::join!(worker, drive);
    result.unwrap();
    assert_eq!(requests.load(Ordering::Relaxed), 3);
}

#[tokio::test]
async fn invalid_model_reply_is_isolated_to_its_caption_and_later_captions_continue() {
    let token = CancellationToken::new();
    let (tx, rx) = channel(32);
    insert(&tx, caption(1).into());
    insert(&tx, caption(2).into());
    drop(tx);
    let events = Mutex::new(Vec::new());
    translate_chunks(
        &token,
        rx,
        CHAT_BUDGET,
        |s, _| async move {
            if s.id == 1 {
                Err(format!(
                    "{} 目标：简体中文；返回语言识别：不确定",
                    crate::providers::INVALID_TRANSLATION
                ))
            } else {
                Ok("正常译文".into())
            }
        },
        |s, result| {
            events.lock().unwrap().push((s.id, result.is_ok()));
            Ok(())
        },
        |_| Ok(()),
    )
    .await
    .unwrap();
    let events = events.into_inner().unwrap();
    assert!(events.contains(&(1, false)) && events.contains(&(2, true)));
}

#[test]
fn latency_percentiles_use_bounded_recent_samples() {
    let mut measurements = Measurements::default();
    for value in 1..=200 {
        measurements.record(value, value * 2, value != 200);
    }
    let metrics = measurements.report(5, 3);
    assert_eq!(metrics.sample_count, 128);
    assert_eq!(metrics.completed, 200);
    assert_eq!(metrics.failed, 1);
    assert_eq!(metrics.queue_p50_ms, 136);
    assert_eq!(metrics.queue_p95_ms, 194);
    assert_eq!(metrics.total_p95_ms, 582);
    assert_eq!((metrics.queued, metrics.inflight), (5, 3));
}

#[tokio::test]
async fn service_errors_mark_only_their_caption_and_later_translations_recover() {
    for error in [
        "无法连接翻译服务。",
        "翻译请求超时。",
        "服务暂时不可用。",
        "API 密钥无效。",
        "服务限流或额度不足。",
    ] {
        let token = CancellationToken::new();
        let (tx, rx) = channel(4);
        for id in 1..=4 {
            insert(&tx, caption(id).into());
        }
        drop(tx);
        let events = Mutex::new(Vec::new());
        let reports = Mutex::new(Vec::new());
        translate_chunks(
            &token,
            rx,
            CHAT_BUDGET,
            |s, _| async move {
                if s.id <= 2 {
                    Err(error.into())
                } else {
                    Ok("恢复后的译文".into())
                }
            },
            |s, result| {
                events.lock().unwrap().push((s.id, result));
                Ok(())
            },
            |report| {
                reports.lock().unwrap().push(report);
                Ok(())
            },
        )
        .await
        .unwrap();
        assert!(!token.is_cancelled());
        let events = events.into_inner().unwrap();
        assert_eq!(events.len(), 4);
        for (id, result) in events {
            assert_eq!(result.is_ok(), id > 2);
        }
        let reports = reports.into_inner().unwrap();
        let report = reports.last().unwrap();
        assert_eq!((report.completed, report.failed), (4, 2));
    }
}

#[tokio::test]
async fn full_translation_queue_marks_the_skipped_caption_and_admits_later_work() {
    let (tx, mut rx) = channel(1);
    enqueue_caption(&tx, caption(1).into(), |_| panic!("queue has room")).unwrap();
    let mut skipped = Vec::new();
    enqueue_caption(&tx, caption(2).into(), |s| {
        skipped.push(s.id);
        Ok(())
    })
    .unwrap();
    assert_eq!(skipped, vec![1]);
    assert_eq!(rx.recv(true, CHAT_BUDGET).await.unwrap().sentence.id, 2);
    enqueue_caption(&tx, caption(3).into(), |_| panic!("queue has recovered")).unwrap();
    assert_eq!(rx.recv(true, CHAT_BUDGET).await.unwrap().sentence.id, 3);
    drop(rx);
    assert!(enqueue_caption(&tx, caption(4).into(), |_| panic!(
        "closed worker must propagate"
    ))
    .is_err());
}

#[tokio::test]
async fn delivery_failures_still_propagate_to_close_the_session() {
    let token = CancellationToken::new();
    let (tx, rx) = channel(1);
    insert(&tx, caption(1).into());
    drop(tx);
    let result = translate_chunks(
        &token,
        rx,
        CHAT_BUDGET,
        |_, _| async { Err("service unavailable".into()) },
        |_, _| Err("字幕界面已关闭。".into()),
        |_| Ok(()),
    )
    .await;
    assert_eq!(result.unwrap_err(), "字幕界面已关闭。");
}

#[tokio::test(start_paused = true)]
async fn measurements_distinguish_queue_wait_from_request_work() {
    let token = CancellationToken::new();
    let (tx, rx) = channel(32);
    for id in 1..=4 {
        insert(&tx, caption(id).into());
    }
    drop(tx);
    tokio::time::sleep(Duration::from_millis(100)).await;
    let reports = Mutex::new(Vec::new());
    translate_chunks(
        &token,
        rx,
        CHAT_BUDGET,
        |_, _| async {
            tokio::time::sleep(Duration::from_millis(200)).await;
            Ok("译文".into())
        },
        |_, _| Ok(()),
        |metrics| {
            reports.lock().unwrap().push(metrics);
            Ok(())
        },
    )
    .await
    .unwrap();
    let reports = reports.into_inner().unwrap();
    let last = reports.last().unwrap();
    assert_eq!(last.request_p50_ms, 200);
    assert_eq!(last.queue_p50_ms, 100);
    assert_eq!(last.queue_p95_ms, 300);
    assert_eq!(last.total_p95_ms, 500);
    assert_eq!((last.queued, last.inflight), (0, 0));
}

#[tokio::test(start_paused = true)]
async fn enqueued_context_is_fixed_before_concurrent_results_complete() {
    let token = CancellationToken::new();
    let (tx, rx) = channel(32);
    let mut context = crate::providers::ContextWindow::default();
    for id in 1..=16 {
        let sentence = caption(id);
        let snapshot = context.before(sentence.id, sentence.start_ms);
        context.record(sentence.id, sentence.start_ms, &sentence.text);
        insert(&tx, QueuedCaption::new(sentence, snapshot));
    }
    drop(tx);
    let observed = Mutex::new(Vec::new());
    translate_chunks(
        &token,
        rx,
        CHAT_BUDGET,
        |sentence, context| async move {
            let expected: Vec<String> = ((sentence
                .id
                .saturating_sub(crate::providers::SUBTITLE_CONTEXT_CAPTIONS as u64)
                .max(1))..sentence.id)
                .map(|id| format!("Short sentence {id}."))
                .collect();
            assert_eq!(context.sources(), expected);
            tokio::time::sleep(Duration::from_millis(if sentence.id == 1 {
                2000
            } else {
                100
            }))
            .await;
            Ok("定稿".into())
        },
        |sentence, result| {
            result.unwrap();
            observed.lock().unwrap().push(sentence.id);
            Ok(())
        },
        |_| Ok(()),
    )
    .await
    .unwrap();
    let observed = observed.into_inner().unwrap();
    assert_eq!(observed.len(), 16);
    assert_ne!(observed[0], 1);
}

#[tokio::test(start_paused = true)]
async fn superseded_inflight_errors_do_not_stop_the_corrected_translation() {
    let token = CancellationToken::new();
    let (tx, rx) = channel(32);
    let version = Arc::new(std::sync::atomic::AtomicU32::new(1));
    insert(
        &tx,
        QueuedCaption::from(caption(1)).with_version(version.clone()),
    );
    let events = Mutex::new(Vec::new());
    let worker = translate_chunks(
        &token,
        rx,
        CHAT_BUDGET,
        |s, _| async move {
            tokio::time::sleep(Duration::from_millis(200)).await;
            if s.revision == 1 {
                Err("stale network failure".into())
            } else {
                Ok("五十美元".into())
            }
        },
        |s, result| {
            events.lock().unwrap().push((s.revision, result.unwrap()));
            Ok(())
        },
        |_| Ok(()),
    );
    let correct = async {
        tokio::time::sleep(Duration::from_millis(50)).await;
        version.store(2, Ordering::Relaxed);
        let mut updated = caption(1);
        updated.revision = 2;
        insert(&tx, QueuedCaption::from(updated).with_version(version));
        drop(tx);
    };
    let (result, ()) = tokio::join!(worker, correct);
    result.unwrap();
    assert_eq!(events.into_inner().unwrap(), vec![(2, "五十美元".into())]);
}

#[tokio::test]
async fn superseded_queued_work_never_starts_an_unnecessary_request() {
    let token = CancellationToken::new();
    let (tx, rx) = channel(32);
    let version = Arc::new(std::sync::atomic::AtomicU32::new(2));
    insert(
        &tx,
        QueuedCaption::from(caption(1)).with_version(version.clone()),
    );
    let mut updated = caption(1);
    updated.revision = 2;
    insert(&tx, QueuedCaption::from(updated).with_version(version));
    drop(tx);
    let requested = Mutex::new(Vec::new());
    let observed = Mutex::new(Vec::new());
    translate_chunks(
        &token,
        rx,
        CHAT_BUDGET,
        |sentence, _| {
            requested.lock().unwrap().push(sentence.revision);
            async { Ok("corrected".into()) }
        },
        |sentence, _| {
            observed.lock().unwrap().push(sentence.revision);
            Ok(())
        },
        |_| Ok(()),
    )
    .await
    .unwrap();
    assert_eq!(requested.into_inner().unwrap(), vec![2]);
    assert_eq!(observed.into_inner().unwrap(), vec![2]);
}

#[tokio::test(start_paused = true)]
async fn queued_translation_reads_the_corrected_predecessor_when_a_slot_opens() {
    let token = CancellationToken::new();
    let (tx, rx) = channel(4);
    let mut history = crate::providers::ContextWindow::default();
    for id in 1..=4 {
        let sentence = caption(id);
        let pending = history.before(id, sentence.start_ms);
        history.record(id, sentence.start_ms, &sentence.text);
        insert(&tx, QueuedCaption::new(sentence, pending));
    }
    drop(tx);
    let started = Mutex::new(Vec::new());
    let worker = translate_chunks(
        &token,
        rx,
        CHAT_BUDGET,
        |sentence, context| {
            started.lock().unwrap().push(sentence.id);
            async move {
                tokio::time::sleep(Duration::from_millis(100)).await;
                if sentence.id == 2 {
                    assert_eq!(context.sources(), ["Short sentence 1."]);
                } else if sentence.id == 4 {
                    assert_eq!(
                        context.sources(),
                        ["Corrected first sentence.", "Short sentence 2."]
                    );
                }
                Ok("译文".into())
            }
        },
        |_, _| Ok(()),
        |_| Ok(()),
    );
    let correct = async {
        tokio::time::sleep(Duration::from_millis(20)).await;
        assert_eq!(*started.lock().unwrap(), [1, 2, 3]);
        history.record(1, caption(1).start_ms, "Corrected first sentence.");
        history.record(3, caption(3).start_ms, "");
    };
    let (result, ()) = tokio::join!(worker, correct);
    result.unwrap();
    assert_eq!(started.into_inner().unwrap(), [1, 2, 3, 4]);
}
