import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { Check, Copy, Languages, LoaderCircle, RotateCw, X } from 'lucide-react';
import { useEffect, useLayoutEffect, useRef, useState, type CSSProperties } from 'react';
import Select from './Select';
import './SelectionPanel.css';

export interface SelectionView {
  id: string;
  theme: 'light' | 'dark' | 'system';
  opacity: number;
  content:
    | { phase: 'offer' }
    | { phase: 'checking' }
    | { phase: 'selectionFailed' }
    | { phase: 'loading' }
    | { phase: 'failed' }
    | { phase: 'result'; result: string };
  target: string;
  languages: { value: string; label: string }[];
  labels: Record<
    | 'translate'
    | 'translating'
    | 'failed'
    | 'selectionFailed'
    | 'retry'
    | 'result'
    | 'copyResult'
    | 'copied'
    | 'copyFailed'
    | 'targetLanguage'
    | 'close',
    string
  >;
}

type Action =
  | { type: 'ready' }
  | { type: 'rendered'; id: string; width: number; height: number }
  | { type: 'translate' | 'close'; id: string }
  | { type: 'target'; id: string; target: string }
  | { type: 'copy'; id: string; text?: string };

function send(action: Action) {
  void invoke('selection_panel_action', { action }).catch(() => {
    // The main window may have disabled the panel while a click was in flight.
  });
}

interface CopyFeedback {
  id: string;
  ok: boolean;
}

export default function SelectionPanel() {
  const [view, setView] = useState<SelectionView | null>(null);
  const [feedback, setFeedback] = useState<CopyFeedback | null>(null);
  const shell = useRef<HTMLDivElement>(null);
  useEffect(() => {
    let disposed = false;
    const subscription = listen<SelectionView | null>('selection-view', ({ payload }) => {
      if (!disposed) {
        setView(payload);
        setFeedback(null);
      }
    });
    const copy = listen<CopyFeedback>('selection-copy', ({ payload }) => {
      if (!disposed) setFeedback(payload);
    });
    void subscription.then(() => {
      if (!disposed) send({ type: 'ready' });
    });
    return () => {
      disposed = true;
      void subscription.then((remove) => remove());
      void copy.then((remove) => remove());
    };
  }, []);
  useEffect(() => {
    if (!feedback) return;
    const timeout = setTimeout(() => setFeedback(null), feedback.ok ? 1800 : 4000);
    return () => clearTimeout(timeout);
  }, [feedback]);
  useLayoutEffect(() => {
    const element = shell.current;
    if (!view || !element) return;
    const media = matchMedia('(prefers-color-scheme: light)');
    const apply = () => {
      document.documentElement.dataset.theme =
        view.theme === 'system' ? (media.matches ? 'light' : 'dark') : view.theme;
    };
    apply();
    media.addEventListener('change', apply);
    // The hidden WebView may not receive animation frames until it is shown.
    // Measure synchronously first, then track font loading and menu expansion.
    let last = '';
    const measure = () => {
      const width = element.offsetWidth;
      const height = element.offsetHeight;
      const size = width + 'x' + height;
      if (size === last) return;
      last = size;
      send({ type: 'rendered', id: view.id, width, height });
    };
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(element);
    return () => {
      observer.disconnect();
      media.removeEventListener('change', apply);
    };
  }, [view]);
  return (
    view && (
      <div
        className="selection-shell"
        ref={shell}
        onMouseDown={(event) => {
          if (event.target === event.currentTarget) send({ type: 'close', id: view.id });
        }}
      >
        <SelectionCard view={view} copied={feedback?.id === view.id ? feedback.ok : undefined} />
      </div>
    )
  );
}

export function SelectionCard({ view, copied }: { view: SelectionView; copied?: boolean }) {
  const { labels, content, id } = view;
  const [expand, setExpand] = useState(false);
  const [menuOpen, setMenuOpen] = useState(false);
  const card = useRef<HTMLElement>(null);
  useEffect(() => {
    if (content.phase !== 'selectionFailed') return;
    const timeout = setTimeout(() => send({ type: 'close', id }), 6000);
    return () => clearTimeout(timeout);
  }, [content.phase, id]);
  // Radix closes its menu on window resize. Reserve space in the native
  // window before mounting the portal, including for a one-line result.
  useLayoutEffect(() => {
    if (!expand) {
      setMenuOpen(false);
      return;
    }
    const shell = card.current?.parentElement;
    const ready = () => {
      if (shell && window.innerHeight >= shell.offsetHeight - 1) setMenuOpen(true);
    };
    window.addEventListener('resize', ready);
    ready();
    return () => window.removeEventListener('resize', ready);
  }, [expand]);
  if (content.phase === 'offer' || content.phase === 'checking') {
    const checking = content.phase === 'checking';
    return (
      <button
        className="selection-offer"
        disabled={checking}
        aria-busy={checking}
        onClick={() => send({ type: 'translate', id })}
      >
        {checking ? <LoaderCircle size={16} className="status-spinner" /> : <Languages size={16} />}
        {labels.translate}
      </button>
    );
  }
  if (content.phase === 'selectionFailed') {
    return (
      <section className="text-translation-panel selection-card">
        <div className="selection-failure" role="alert">
          {labels.selectionFailed}
          <button
            className="icon-button"
            aria-label={labels.close}
            onClick={() => send({ type: 'close', id })}
          >
            <X size={16} />
          </button>
        </div>
      </section>
    );
  }
  const copyLabel = copied ? labels.copied : labels.copyResult;
  return (
    <section
      ref={card}
      data-menu-expanded={expand}
      className="text-translation-panel selection-card"
      style={{ '--text-panel-opacity': view.opacity + '%' } as CSSProperties}
      onKeyDown={(event) => {
        if (event.key === 'Escape' && !event.defaultPrevented) send({ type: 'close', id });
      }}
    >
      <header className="text-translation-result-heading">
        <span className="selection-heading">
          <Languages size={16} />
          {labels.result}
        </span>
        <Select
          compact
          open={menuOpen}
          onOpenChange={setExpand}
          label={labels.targetLanguage}
          value={view.target}
          options={view.languages.map((language) => ({ ...language, translate: false }))}
          onChange={(target) => send({ type: 'target', id, target })}
        />
        <button
          className="icon-button"
          title={copyLabel}
          aria-label={copyLabel}
          disabled={content.phase !== 'result'}
          onClick={() => send({ type: 'copy', id })}
        >
          {copied ? <Check size={16} className="selection-copied" /> : <Copy size={16} />}
        </button>
        <button
          className="icon-button"
          aria-label={labels.close}
          title={labels.close}
          onClick={() => send({ type: 'close', id })}
        >
          <X size={16} />
        </button>
      </header>
      {content.phase === 'loading' ? (
        <div className="text-translation-progress selection-progress" role="status">
          <LoaderCircle size={14} className="status-spinner" />
          {labels.translating}
        </div>
      ) : content.phase === 'failed' ? (
        <div className="selection-failure" role="alert">
          {labels.failed}
          <button onClick={() => send({ type: 'translate', id })}>
            <RotateCw size={14} />
            {labels.retry}
          </button>
        </div>
      ) : (
        <div
          key={id}
          role="status"
          className="text-translation-result selection-message"
          dir="auto"
          onCopy={(event) => {
            event.preventDefault();
            const text = window.getSelection()?.toString();
            if (text) send({ type: 'copy', id, text });
          }}
        >
          {content.result}
        </div>
      )}
      {copied === false && (
        <div className="selection-failure" role="alert">
          {labels.copyFailed}
        </div>
      )}
    </section>
  );
}
