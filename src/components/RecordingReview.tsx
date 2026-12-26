import { useEffect, useRef, useState } from 'react';
import type { RecordingChoice } from '../core/voice-input';
import { t } from '../i18n';

export default function RecordingReview({
  draft,
  transcript,
  onCancel,
  onSend,
}: {
  draft: string;
  transcript: string;
  onCancel: () => void;
  onSend: (choice: RecordingChoice, failed: (message: string) => void) => void;
}) {
  const dialog = useRef<HTMLDialogElement>(null);
  const [pending, setPending] = useState(false);
  const [error, setError] = useState('');
  useEffect(() => {
    const element = dialog.current!;
    element.showModal();
    return () => element.close();
  }, []);

  function send(choice: RecordingChoice) {
    setPending(true);
    setError('');
    onSend(choice, (message) => {
      setPending(false);
      setError(message);
    });
  }

  return (
    <dialog
      ref={dialog}
      className="recording-review"
      aria-labelledby="recording-review-heading"
      onCancel={(event) => {
        event.preventDefault();
        if (!pending) onCancel();
      }}
    >
      <h2 id="recording-review-heading">{t('有未发送的草稿，请确认发送内容')}</h2>
      <label>
        {t('原有草稿')}
        <textarea readOnly value={draft} rows={2} />
      </label>
      <label>
        {t('本次录音')}
        <textarea readOnly value={transcript} rows={3} />
      </label>
      {error && <p role="alert">{t(error)}</p>}
      <footer>
        <button disabled={pending} onClick={onCancel}>
          {t('取消')}
        </button>
        <button disabled={pending} className="primary" onClick={() => send('recording')}>
          {t('只发送本次录音')}
        </button>
        <button disabled={pending} onClick={() => send('combined')}>
          {t('合并后发送')}
        </button>
      </footer>
    </dialog>
  );
}
