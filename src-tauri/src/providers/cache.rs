use super::SubtitleContextMode;
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{sync::OnceCell, time::Instant};

// Only fixed greetings and call controls may be reused across different turns.
// Never cache pronouns, fragments or arbitrary short text by length alone.
pub(super) fn is_fixed_phrase(text: &str, source: &str, target: &str) -> bool {
    if text.len() > 64 {
        return false;
    }
    let text = text.trim();
    let stem = text.strip_suffix(['.', '!', '。', '！']).unwrap_or(text);
    match (source, target) {
        ("英语" | "自动识别", "简体中文") => {
            matches!(
                stem.to_ascii_lowercase().as_str(),
                "thanks"
                    | "thank you"
                    | "thank you so much"
                    | "good morning"
                    | "good night"
                    | "good game"
                    | "see you later"
                    | "be right back"
                    | "my mic is muted"
                    | "you're muted"
            ) || text.eq_ignore_ascii_case("can you hear me?")
        }
        ("简体中文" | "自动识别", "英语") => {
            matches!(
                stem,
                "谢谢"
                    | "谢谢你"
                    | "早上好"
                    | "晚安"
                    | "回头见"
                    | "我马上回来"
                    | "你的麦克风静音了"
            ) || text == "能听到我吗？"
        }
        _ => false,
    }
}

const LIMIT: usize = 32;
const LIFETIME: Duration = Duration::from_secs(90);
const JOIN_WINDOW: Duration = Duration::from_millis(1500);
type Reply = Arc<OnceCell<String>>;

struct Entry {
    created: Instant,
    text: String,
    source: String,
    target: String,
    mode: SubtitleContextMode,
    value: Reply,
}

// Owned by one listening session, so provider, model and prompt are fixed.
// OnceCell shares simultaneous requests but never stores an error or cancellation.
#[derive(Default)]
pub(super) struct ReplyCache(Mutex<VecDeque<Entry>>);

impl ReplyCache {
    pub(super) fn ready(
        &self,
        text: &str,
        source: &str,
        target: &str,
        mode: SubtitleContextMode,
    ) -> Option<String> {
        self.0
            .lock()
            .unwrap()
            .iter()
            .find(|entry| {
                entry.text == text
                    && entry.source == source
                    && entry.target == target
                    && entry.mode == mode
                    && entry.created.elapsed() < LIFETIME
            })?
            .value
            .get()
            .cloned()
    }

    pub(super) fn slot(
        &self,
        text: &str,
        source: &str,
        target: &str,
        mode: SubtitleContextMode,
    ) -> Reply {
        let mut entries = self.0.lock().unwrap();
        // A delayed request should not block a later repetition. Callers already
        // awaiting it still own their Arc when it is removed from this deque.
        entries.retain(|entry| entry.created.elapsed() < LIFETIME);
        if let Some(index) = entries.iter().position(|entry| {
            entry.text == text
                && entry.source == source
                && entry.target == target
                && entry.mode == mode
        }) {
            let entry = &entries[index];
            if entry.value.initialized() || entry.created.elapsed() < JOIN_WINDOW {
                return entry.value.clone();
            }
            entries.remove(index);
        }
        if entries.len() >= LIMIT {
            entries.pop_front();
        }
        let value = Reply::default();
        entries.push_back(Entry {
            created: Instant::now(),
            text: text.into(),
            source: source.into(),
            target: target.into(),
            mode,
            value: value.clone(),
        });
        value
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn unrelated_lookup_does_not_evict_an_unfinished_translation() {
        let cache = ReplyCache::default();
        let slot =
            |text: &str| cache.slot(text, "英语", "简体中文", SubtitleContextMode::Conversation);
        let first = slot("Thanks.");
        tokio::time::advance(JOIN_WINDOW).await;
        let _other = slot("Good game.");
        first.set("谢谢。".into()).unwrap();
        assert_eq!(slot("Thanks.").get().map(String::as_str), Some("谢谢。"));
    }

    #[tokio::test(start_paused = true)]
    async fn bounded_slots_separate_languages_and_modes_and_expire() {
        let cache = ReplyCache::default();
        let slot = |s: &str| cache.slot(s, "英语", "简体中文", SubtitleContextMode::Standard);
        let first = slot("Thanks.");
        assert!(Arc::ptr_eq(&first, &slot("Thanks.")));
        first.set("谢谢。".into()).unwrap();
        let pending = slot("Good night.");
        tokio::time::advance(JOIN_WINDOW).await;
        assert!(!Arc::ptr_eq(&pending, &slot("Good night.")));
        assert!(Arc::ptr_eq(&first, &slot("Thanks.")));
        assert!(!Arc::ptr_eq(&first, &slot("Thanks!")));
        assert!(!Arc::ptr_eq(
            &first,
            &cache.slot("Thanks.", "英语", "日语", SubtitleContextMode::Standard)
        ));
        assert!(!Arc::ptr_eq(
            &first,
            &cache.slot(
                "Thanks.",
                "英语",
                "简体中文",
                SubtitleContextMode::Conversation
            )
        ));
        tokio::time::advance(LIFETIME).await;
        assert!(!Arc::ptr_eq(&first, &slot("Thanks.")));
        for i in 0..LIMIT + 1 {
            slot(&i.to_string());
        }
        assert_eq!(cache.0.lock().unwrap().len(), LIMIT);
        for line in [
            "Right.",
            "Thanks?",
            "Thanks, Alex.",
            "Not now.",
            "I'm down.",
        ] {
            assert!(!is_fixed_phrase(line, "英语", "简体中文"));
        }
    }
}
