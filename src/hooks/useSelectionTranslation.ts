import { invoke } from '@tauri-apps/api/core';
import { useEffect, useMemo, useRef, useState } from 'react';
import { desktop } from '../bridge';
import { translationRequestProfile } from '../core/settings';
import { textTranslationLanguages } from '../core/text-translation';
import type { Settings } from '../core/types';
import { translatedMessage } from '../i18n';

export function useSelectionTranslation(settings: Settings, target: string) {
  const windows = desktop && navigator.platform.startsWith('Win');
  const available = windows || (desktop && /Mac/.test(navigator.platform));
  const [enabled, setEnabled] = useState(false);
  const [trusted, setTrusted] = useState<boolean | null>(null);
  const [error, setError] = useState('');
  const requests = useRef(Promise.resolve());

  const configuration = useMemo(() => {
    const locale = settings.uiLanguage;
    const label = (key: string) => (locale === 'zh-CN' ? key : translatedMessage(key, locale));
    const languages = textTranslationLanguages.map((value) => ({ value, label: label(value) }));
    const defaultLanguage = languages.find(
      (language) => language.value === target || language.label === label(target),
    );
    if (!defaultLanguage) languages.push({ value: target, label: label(target) });
    return {
      profile: translationRequestProfile(settings),
      target: defaultLanguage?.value ?? target,
      theme: settings.theme,
      opacity: settings.textTranslationOpacity,
      languages,
      labels: {
        translate: label('翻译'),
        translating: label('正在翻译…'),
        failed: label('翻译失败，请检查翻译服务后重试。'),
        selectionFailed: label('无法确认所选文字。请重新选择，或手动复制后翻译。'),
        retry: label('重试'),
        copy: label('复制'),
        targetLanguage: label('目标语言'),
        close: label('关闭窗口'),
        result: label('译文'),
        copyResult: label('复制译文'),
        copied: label('已复制'),
        copyFailed: label('复制失败，请手动选择译文复制。'),
      },
    };
  }, [settings, target]);

  useEffect(() => {
    if (!available || !enabled || windows) return;
    let disposed = false;
    let timer: ReturnType<typeof setTimeout>;
    async function check() {
      try {
        const access = await invoke<boolean>('selection_translation_access', {
          openSettings: false,
        });
        if (!disposed) setTrusted(access);
      } catch {
        if (!disposed) setTrusted(false);
      }
      if (!disposed) timer = setTimeout(check, 1500);
    }
    void check();
    return () => {
      disposed = true;
      clearTimeout(timer);
    };
  }, [available, enabled, windows]);

  const activeConfiguration = enabled && trusted ? configuration : null;
  useEffect(() => {
    if (!available) return;
    let disposed = false;
    // Apply changes in order even if language/settings change while an IPC call is pending.
    requests.current = requests.current.then(async () => {
      if (disposed) return;
      try {
        await invoke('configure_selection_translation', { configuration: activeConfiguration });
      } catch {
        if (!disposed) {
          setEnabled(false);
          setError('无法启动划词监听。');
        }
      }
    });
    return () => {
      disposed = true;
    };
  }, [available, activeConfiguration]);

  function changeEnabled(value: boolean) {
    // UI Automation has no macOS-style permission prompt.
    setTrusted(windows && value ? true : null);
    setEnabled(value);
    setError('');
  }

  async function openSettings() {
    try {
      const result = await invoke<boolean>('selection_translation_access', { openSettings: true });
      if (result) setTrusted(true);
      setError('');
    } catch {
      setError('无法打开辅助功能设置。');
    }
  }

  return { available, enabled, trusted, error, changeEnabled, openSettings };
}
