import { recoveryHint } from '../core/operation-feedback';
import { t } from '../i18n';
import { useEffect, useRef, useState } from 'react';
import { createPortal } from 'react-dom';
import { AlertCircle } from 'lucide-react';
import {
  sendQueueLimit,
  type QueueAction,
  type QueueView,
  type SendQueue,
} from '../core/send-queue';
import { speechTranslationTooLong } from '../core/composer';
import FailedTranslation, { type TranslationRecovery } from './FailedTranslation';
export default function SendQueueControls({
  view,
  onAction,
  recovery,
  prepareClearFailed,
}: {
  view: QueueView;
  onAction: (action: QueueAction) => void;
  recovery?: TranslationRecovery;
  prepareClearFailed?: SendQueue['prepareClearFailed'];
}) {
  const [open, setOpen] = useState(false),
    [editing, setEditing] = useState(''),
    [text, setText] = useState('');
  const [position, setPosition] = useState({ top: 0, left: 0 });
  const [failedOnly, setFailedOnly] = useState(false);
  const [removal, setRemoval] = useState<ReturnType<SendQueue['prepareClearFailed']> | null>(null);
  const trigger = useRef<HTMLButtonElement>(null);
  const panel = useRef<HTMLElement>(null);
  const failures = view.items.filter((item) => item.status === 'failed');
  const hasFailure = failures.length > 0;
  useEffect(() => {
    if (!hasFailure) {
      setRemoval(null);
      setFailedOnly(false);
    }
  }, [hasFailure]);
  useEffect(() => {
    if (!view.items.length) setOpen(false);
  }, [view.items.length]);
  useEffect(() => {
    if (!open) {
      setRemoval(null);
      return;
    }
    const dismiss = (event: PointerEvent) => {
      if (
        event.target instanceof Node &&
        !trigger.current?.contains(event.target) &&
        !panel.current?.contains(event.target)
      )
        setOpen(false);
    };
    const escape = (event: KeyboardEvent) => {
      if (event.key === 'Escape') {
        setOpen(false);
        trigger.current?.focus();
      }
    };
    document.addEventListener('pointerdown', dismiss);
    document.addEventListener('keydown', escape);
    return () => {
      document.removeEventListener('pointerdown', dismiss);
      document.removeEventListener('keydown', escape);
    };
  }, [open]);
  if (!view.items.length) return null;
  const fullWithFailures = hasFailure && view.items.length >= sendQueueLimit;
  const labels: Record<string, string> = {
    checking: '正在检查…',
    queued: '待处理',
    preparing: '准备中',
    detecting: '识别语言',
    translating: '翻译中',
    synthesizing: '合成中',
    ready: '等待播放',
    playing: '播放中',
    playbackPaused: '已暂停',
    waitingDevice: '等待设备',
    decoding: '准备播放',
    failed: '失败',
    stopping: '停止中',
  };
  return (
    <>
      <button
        ref={trigger}
        className={`queue-trigger${hasFailure ? ' has-failure' : ''}`}
        aria-label={t(
          fullWithFailures ? '查看失败项' : hasFailure ? '查看发送队列，有失败项' : '查看发送队列',
        )}
        aria-expanded={open}
        onClick={() => {
          const r = trigger.current!.getBoundingClientRect();
          setPosition({
            left: Math.max(12, Math.min(r.right - 340, window.innerWidth - 352)),
            top: Math.max(12, r.top - Math.min(330, window.innerHeight - 80) - 8),
          });
          setFailedOnly(fullWithFailures);
          setOpen(!open);
        }}
      >
        {hasFailure && <AlertCircle size={13} aria-hidden="true" />}
        {t(fullWithFailures ? '查看失败项' : '队列')}
      </button>
      {open &&
        createPortal(
          <section
            ref={panel}
            className="send-queue-panel"
            style={position}
            aria-label={t('发送队列')}
          >
            <header>
              <strong>
                {t('发送队列')} · {view.items.length}
              </strong>
              <button
                onClick={() => onAction({ action: view.paused ? 'queueResume' : 'queuePause' })}
              >
                {t(view.paused ? '继续队列' : '暂停队列')}
              </button>
              <button aria-label={t('关闭发送队列')} onClick={() => setOpen(false)}>
                ×
              </button>
            </header>
            {hasFailure &&
              (removal ? (
                <>
                  <p className="queue-error" role="alert">
                    {t('移除这 {0} 条失败项的原文和译文？清理后无法恢复。', removal.count)}
                  </p>
                  <div className="queue-item-actions">
                    <button onClick={() => setRemoval(null)}>{t('返回')}</button>
                    <button
                      onClick={() => {
                        removal.confirm();
                        setRemoval(null);
                      }}
                    >
                      {t('确认清理')}
                    </button>
                  </div>
                </>
              ) : (
                <>
                  <p className="queue-error" role="status">
                    {t(
                      fullWithFailures
                        ? '队列已满，请移除或重试失败项。'
                        : '失败项不会阻塞后续发送，可单独重试或取消。',
                    )}
                  </p>
                  <div className="queue-item-actions">
                    <button onClick={() => setFailedOnly(!failedOnly)}>
                      {t(failedOnly ? '查看全部' : '查看失败项')}
                    </button>
                    {prepareClearFailed && (
                      <button onClick={() => setRemoval(prepareClearFailed())}>
                        {t('清理失败项')}
                      </button>
                    )}
                  </div>
                </>
              ))}
            <div className="send-queue-items">
              {(failedOnly && hasFailure ? failures : view.items).map((item) => (
                <article key={item.id}>
                  <div className="queue-item-heading">
                    <span>
                      {t(labels[item.status] || '准备中')}
                      {item.targetLanguage ? ` · ${t(item.targetLanguage)}` : ''}
                    </span>
                    <button onClick={() => onAction({ action: 'queueCancel', id: item.id })}>
                      {t(item.status === 'failed' ? '移除' : '取消')}
                    </button>
                  </div>
                  {editing === item.id ? (
                    <>
                      <textarea
                        aria-label={t('编辑待发送内容')}
                        maxLength={2000}
                        value={text}
                        onChange={(e) => setText(e.target.value)}
                      />
                      <button
                        disabled={!text.trim()}
                        onClick={() => {
                          onAction({ action: 'queueEdit', id: item.id, text });
                          setEditing('');
                        }}
                      >
                        {t(item.status === 'failed' ? '保存并重试' : '保存')}
                      </button>
                      <button onClick={() => setEditing('')}>{t('返回')}</button>
                    </>
                  ) : (
                    <>
                      {recovery && item.status === 'failed' ? (
                        <FailedTranslation id={item.id} original={item.text} recovery={recovery} />
                      ) : (
                        <p>{item.text}</p>
                      )}
                      {item.error && (
                        <>
                          <p className="queue-error">
                            {item.error === speechTranslationTooLong
                              ? t('请在主窗口的队列中复制译文，或缩短至 2000 字以内再合成。')
                              : t(recoveryHint(item.error))}
                          </p>
                          <details>
                            <summary>{t('错误详情')}</summary>
                            <p className="queue-error">{t(item.error)}</p>
                          </details>
                        </>
                      )}
                      <div className="queue-item-actions">
                        {!item.active && item.status !== 'checking' && (
                          <button
                            aria-description={t('已合成的内容修改后需要重新合成，可能计费')}
                            onClick={() => {
                              setEditing(item.id);
                              setText(item.text);
                            }}
                          >
                            {t(recovery?.read(item.id) ? '编辑原文' : '编辑')}
                          </button>
                        )}
                        {item.status === 'failed' && (
                          <button
                            aria-description={t('重新请求翻译和语音服务，可能计费')}
                            onClick={() => onAction({ action: 'queueRetry', id: item.id })}
                          >
                            {t(recovery?.read(item.id) ? '重新翻译并重试' : '重试')}
                          </button>
                        )}
                      </div>
                    </>
                  )}
                </article>
              ))}
            </div>
          </section>,
          document.body,
        )}
    </>
  );
}
