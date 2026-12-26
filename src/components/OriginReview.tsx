import { useEffect, useRef, useState } from 'react';
import type { ConfirmOrigins, OriginChange } from '../core/service-origin';
import { t } from '../i18n';

type Purpose = 'save' | 'test';
const titles = { translation: '文字翻译', asr: '语音识别', tts: '语音合成' };

export function OriginReview({
  changes,
  purpose,
  decide,
}: {
  changes: OriginChange[];
  purpose: Purpose;
  decide: (approved: boolean) => void;
}) {
  const dialog = useRef<HTMLDialogElement>(null);
  useEffect(() => {
    const element = dialog.current!;
    element.showModal();
    return () => element.close();
  }, []);
  const testing = purpose === 'test';
  return (
    <dialog
      ref={dialog}
      className="origin-review"
      aria-labelledby="origin-review-title"
      onCancel={(event) => {
        event.preventDefault();
        decide(false);
      }}
    >
      <h2 id="origin-review-title">{t('在新地址使用已保存的密钥？')}</h2>
      <p>
        {t(
          testing
            ? '本次测试会将已保存的密钥发送至以下地址，不会保存设置。'
            : '保存后，以下服务会将各自已保存的密钥发送至新地址。',
        )}
      </p>
      <ul>
        {changes.map(({ id, stage, name, before, after }) => (
          <li key={id}>
            <span>
              {t(titles[stage])} · <bdi>{name}</bdi>
            </span>
            {before && (
              <span className="origin-previous">
                {t('原地址')} <bdi dir="ltr">{before}</bdi>
              </span>
            )}
            <strong>
              {t('新地址')} <bdi dir="ltr">{after}</bdi>
            </strong>
          </li>
        ))}
      </ul>
      <p>{t('请核对地址。若新服务需要其他密钥，请取消并输入新密钥。')}</p>
      <footer>
        <button autoFocus onClick={() => decide(false)}>
          {t('取消')}
        </button>
        <button onClick={() => decide(true)}>
          {t(testing ? '仅本次测试使用' : '确认使用并保存')}
        </button>
      </footer>
    </dialog>
  );
}

/** The decision belongs only to the pending snapshot. Never cache approval across requests. */
export function useOriginReview(purpose: Purpose) {
  const pending = useRef<((approved: boolean) => void) | null>(null);
  const [changes, setChanges] = useState<OriginChange[]>([]);
  const mounted = useRef(false);
  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
      pending.current?.(false);
      pending.current = null;
    };
  }, []);
  const confirmOrigins: ConfirmOrigins = (next) =>
    new Promise((resolve) => {
      if (!mounted.current || pending.current) return resolve(false);
      pending.current = resolve;
      setChanges(next);
    });
  function decide(approved: boolean) {
    if (!pending.current) return;
    pending.current(approved);
    pending.current = null;
    setChanges([]);
  }
  return {
    confirmOrigins,
    cancelReview: () => decide(false),
    dialog: changes.length > 0 && (
      <OriginReview purpose={purpose} changes={changes} decide={decide} />
    ),
  };
}
