use super::*;

impl TranslationSession<'_> {
    // Only listening captions use the shortcut. Probes, typed translations
    // and voice plans must still exercise the configured provider.
    fn plain_caption(&self, text: &str) -> bool {
        translation_style(self.translation_prompt.as_deref())
            .is_ok_and(|prompt| prompt.lines().eq(DEFAULT_TRANSLATION_PROMPT.trim().lines()))
            && matching_nicknames(&self.nicknames, text).is_empty()
    }

    pub(super) fn local_reply(
        &self,
        text: &str,
        source: &str,
        target: &str,
        context: &TranslationContext,
    ) -> Option<String> {
        let text = text.trim();
        if text.len() > 24 || !self.plain_caption(text) {
            return None;
        }
        // Agreement after a negative question can reverse polarity across languages.
        if context.sources().last().is_some_and(|line| {
            let line = line.trim_end().to_lowercase();
            line.ends_with(['?', '？'])
                && ["n't", "n’t", "not ", "no ", "不", "没"]
                    .iter()
                    .any(|s| line.contains(s))
        }) {
            return None;
        }
        let stem = text.strip_suffix(['.', '。', '!', '！']).unwrap_or(text);
        let excited = text.ends_with(['!', '！']);
        let (reply, end) = match (source, target) {
            ("英语" | "自动识别", "简体中文") => {
                let reply = match stem.to_ascii_lowercase().as_str() {
                    "yeah" | "yep" | "yup" => "嗯",
                    "yeah, yeah" | "uh-huh" | "mm-hmm" => "嗯嗯",
                    "okay" | "ok" => "好",
                    "nope" => "不",
                    _ => return None,
                };
                (reply, if excited { "！" } else { "。" })
            }
            ("简体中文" | "自动识别", "英语") => {
                let reply = match stem {
                    "嗯嗯" => "Mm-hmm",
                    "好的" | "好呀" | "好啊" => "Okay",
                    _ => return None,
                };
                (reply, if excited { "!" } else { "." })
            }
            _ => return None,
        };
        Some(format!("{reply}{end}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn listening_replies_are_local_but_cancellable_and_conservative() {
        let requests = Requests::default();
        let profile = serde_json::from_value(serde_json::json!({
            "id":"test", "stage":"translation","adapter":"openai_chat_completions",
            "baseUrl":"http://127.0.0.1:1/v1","modelId":"offline",
            "translationPrompt": DEFAULT_TRANSLATION_PROMPT.replace("\r\n", "\n")
        }))
        .unwrap();
        let mut session = requests
            .reserve_listening(profile, "local", "fixture".into())
            .unwrap();
        let token = CancellationToken::new();
        for (text, src, dst, want) in [
            ("Yeah.", "自动识别", "简体中文", "嗯。"),
            ("Uh-huh!", "英语", "简体中文", "嗯嗯！"),
            ("嗯嗯。", "简体中文", "英语", "Mm-hmm."),
            ("OK!", "英语", "简体中文", "好！"),
        ] {
            assert_eq!(
                session.translate(text, src, dst, &token).await.unwrap(),
                want
            );
        }
        let empty = TranslationContext::default();
        for text in [
            "Yeah?",
            "Yeah...",
            "Yeah, no.",
            "No.",
            "Wait!",
            "Okay 😂",
            "好啊？",
        ] {
            assert!(session
                .local_reply(text, "自动识别", "简体中文", &empty)
                .is_none());
        }
        assert!(session
            .local_reply("Yeah", "英语", "日语", &empty)
            .is_none());
        assert!(session
            .local_reply("Yeah", "德语", "简体中文", &empty)
            .is_none());
        let mut history = ContextWindow::default();
        history.record(1, 0, "Aren't you coming?");
        assert!(session
            .local_reply(
                "Yeah.",
                "英语",
                "简体中文",
                &history.before(2, 800).resolve()
            )
            .is_none());
        token.cancel();
        assert!(session
            .translate("Yeah", "英语", "简体中文", &token)
            .await
            .is_err());
        session.nicknames.push("Yeah".into());
        assert!(session
            .local_reply("Yeah.", "英语", "简体中文", &empty)
            .is_none());
        session.translation_prompt = Some("Custom style".into());
        assert!(session
            .local_reply("Okay.", "英语", "简体中文", &empty)
            .is_none());
    }
}
