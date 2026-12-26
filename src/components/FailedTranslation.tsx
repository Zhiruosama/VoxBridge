import { useState } from 'react';
import { t } from '../i18n';
import type { SendQueue } from '../core/send-queue';

export type TranslationRecovery = {
  read: SendQueue['failedTranslation'];
  copy: (text: string) => Promise<void>;
  speak: (id: string, translation: string) => void;
};

export default function FailedTranslation({
  id,
  original,
  recovery,
}: {
  id: string;
  original: string;
  recovery: TranslationRecovery;
}) {
  const translation = recovery.read(id);
  const [draft, setDraft] = useState(translation?.text ?? '');
  const [copied, setCopied] = useState('');
  const [failed, setFailed] = useState(false);
  if (!translation) return <p>{original}</p>;
  const length = [...draft].length;
  return (
    <div className="queue-translation">
      <details>
        <summary>{t('原文')}</summary>
        <p>{original}</p>
      </details>
      <label>
        {t('编辑译文')} · {length}/2000
        <textarea rows={3} value={draft} onChange={(event) => setDraft(event.target.value)} />
      </label>
      <p>{t('直接合成可能计费，无需重新翻译。')}</p>
      <div className="queue-item-actions">
        <button
          disabled={!draft}
          onClick={async () => {
            setFailed(false);
            try {
              await recovery.copy(draft);
              setCopied(draft);
            } catch {
              setCopied('');
              setFailed(true);
            }
          }}
        >
          {t(copied && copied === draft ? '已复制' : '复制译文')}
        </button>
        <button disabled={!draft.trim() || length > 2000} onClick={() => recovery.speak(id, draft)}>
          {t(translation.route === 'preview' ? '合成并试听' : '合成并发送')}
        </button>
      </div>
      {failed && <p role="alert">{t('复制失败，请手动选择译文复制。')}</p>}
    </div>
  );
}
