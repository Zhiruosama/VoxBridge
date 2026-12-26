import { exportDiagnostics, openDiagnosticsFolder } from '../diagnostics';
import { t } from '../i18n';
import { useEffect, useRef, useState } from 'react';
import { ChevronDown, RefreshCw, Save, Square, Volume2 } from 'lucide-react';
import { desktop, listOutputs, stopTone, testTone } from '../bridge';
import type { OutputDevice, RuntimeInfo, Settings } from '../core/types';
import { previewDeviceOptions, systemDefaultOutputId } from '../core/audio-routing';
import Select from './Select';
import SettingRow from './SettingRow';
import CaptureDiagnostic from './CaptureDiagnostic';
import AsrDiagnostic from './AsrDiagnostic';

export default function Diagnostics({
  listening,
  runtime,
  notify,
  settings,
  onSave,
}: {
  listening: boolean;
  runtime: RuntimeInfo | null;
  notify: (message: string) => void;
  settings: Settings;
  onSave: (settings: Settings) => void;
}) {
  const [logBusy, setLogBusy] = useState(false);
  async function logs(exportFile: boolean) {
    if (logBusy) return;
    setLogBusy(true);
    try {
      await (exportFile ? exportDiagnostics() : openDiagnosticsFolder());
      if (exportFile) notify(t('已导出诊断日志，文件夹已打开。'));
    } catch (error) {
      notify(t(String(error)));
    } finally {
      setLogBusy(false);
    }
  }
  const [devices, setDevices] = useState<OutputDevice[]>([]);
  const [deviceId, setDeviceId] = useState(settings.audio.previewDeviceId);
  const [busy, setBusy] = useState(false);
  const [stopping, setStopping] = useState(false);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState('');
  const playingRef = useRef(false);
  const stoppedRef = useRef(false);
  async function refresh() {
    setLoading(true);
    setError('');
    try {
      const next = await listOutputs();
      setDevices(next);
    } catch (error) {
      setError(String(error));
    } finally {
      setLoading(false);
    }
  }
  useEffect(() => {
    void refresh();
    return () => {
      stoppedRef.current = true;
      void stopTone();
    };
  }, []);
  useEffect(() => {
    setDeviceId(settings.audio.previewDeviceId);
  }, [settings.audio.previewDeviceId]);
  const available =
    deviceId === systemDefaultOutputId || devices.some((device) => device.id === deviceId);
  const dirty = deviceId !== settings.audio.previewDeviceId;
  const deviceOptions = previewDeviceOptions(devices, deviceId);
  async function play() {
    if (playingRef.current) return;
    playingRef.current = true;
    stoppedRef.current = false;
    setBusy(true);
    setError('');
    try {
      await testTone(deviceId);
      if (!stoppedRef.current) notify('测试音播放结束，请确认所选设备的声音。');
    } catch (error) {
      setError(String(error));
    } finally {
      playingRef.current = false;
      setBusy(false);
      setStopping(false);
    }
  }
  async function stop() {
    stoppedRef.current = true;
    setStopping(true);
    try {
      await stopTone();
    } catch (error) {
      setError(String(error));
      setStopping(false);
    }
  }
  const platform = runtime
    ? ({ windows: 'Windows', macos: 'macOS', linux: 'Linux', browser: '网页预览' }[
        runtime.platform
      ] ?? runtime.platform)
    : '读取中…';
  return (
    <div className="preferences-page diagnostics-page">
      <header className="preferences-heading">
        <h1>{t('音频与诊断')}</h1>
        <div className="preferences-save">
          {dirty && <span role="status">{t('未保存')}</span>}
          <button
            disabled={!desktop || loading || busy || !dirty || !available}
            onClick={() =>
              onSave({ ...settings, audio: { ...settings.audio, previewDeviceId: deviceId } })
            }
          >
            <Save size={14} />
            {t('保存更改')}
          </button>
        </div>
      </header>
      <section className="preference-section" aria-labelledby="output-test-heading">
        <div className="preference-section-title">
          <h2 id="output-test-heading">{t('声音输出')}</h2>
          <button
            className="subtle"
            onClick={() => void refresh()}
            disabled={!desktop || loading || busy}
          >
            <RefreshCw size={14} />
            {t(loading ? '刷新中…' : '刷新设备')}
          </button>
        </div>
        <div className="preference-card">
          <SettingRow title={t('试听输出设备')}>
            <Select
              label={t('测试输出设备')}
              value={deviceId}
              onChange={setDeviceId}
              disabled={!desktop || loading || busy}
              placeholder={t(loading ? '正在读取设备…' : '选择输出设备')}
              options={deviceOptions}
            />
          </SettingRow>
          <SettingRow title={t('测试音')}>
            <div className="diagnostic-actions">
              {busy ? (
                <button onClick={() => void stop()} disabled={stopping}>
                  <Square size={14} />
                  {t(stopping ? '正在停止…' : '停止播放')}
                </button>
              ) : (
                <button
                  onClick={() => void play()}
                  disabled={!desktop || !available || loading}
                  aria-description={t('播放约 1 秒的低音量 440 Hz 测试音')}
                >
                  <Volume2 size={15} />
                  {t('播放测试音')}
                </button>
              )}
            </div>
          </SettingRow>
        </div>
        {error ? (
          <p role="alert" className="diagnostic-feedback error-text">
            {t(error)}
          </p>
        ) : (
          <p className="diagnostic-feedback" role="status">
            {t(
              !desktop
                ? '请在桌面应用中测试音频。'
                : stopping
                  ? '正在停止测试音…'
                  : busy
                    ? '测试音正在播放到所选设备。'
                    : !loading && !devices.length
                      ? '未发现输出设备，请连接设备后刷新。'
                      : '测试音约 1 秒；选择虚拟音频设备时，声音可能进入通话。',
            )}
          </p>
        )}
      </section>
      {listening ? (
        <p className="diagnostic-feedback" role="status">
          {t('如需测试应用声音采集，请先停止字幕监听。')}
        </p>
      ) : (
        <CaptureDiagnostic enabled={desktop && runtime?.nativeCapture === true} />
      )}
      <AsrDiagnostic settings={settings} />
      <section className="preference-section" aria-labelledby="diagnostic-logs-heading">
        <h2 id="diagnostic-logs-heading">{t('本机诊断日志')}</h2>
        <div className="preference-card">
          <SettingRow title={t('问题排查')}>
            <div className="diagnostic-actions diagnostic-log-actions">
              <button disabled={!desktop || logBusy} onClick={() => void logs(false)}>
                {t('打开日志文件夹')}
              </button>
              <button disabled={!desktop || logBusy} onClick={() => void logs(true)}>
                {t('导出日志')}
              </button>
            </div>
          </SettingRow>
        </div>
        <p className="diagnostic-feedback">
          {t('仅保存在本机，不记录密钥、音频或正文。导出后可自行发送给开发者排查。')}
        </p>
      </section>
      <section className="preference-section" aria-labelledby="runtime-heading">
        <h2 id="runtime-heading">{t('运行状态')}</h2>
        <div className="preference-card">
          <SettingRow title={t('当前系统')}>
            <span className="preference-value">{t(platform)}</span>
          </SettingRow>
          <details className="diagnostic-details">
            <summary>
              {t('功能状态')}
              <ChevronDown size={15} />
            </summary>
            <div className="diagnostic-status-list">
              <SettingRow title={t('文字翻译')}>
                <span className="preference-value">{t(desktop ? '待服务验证' : '需桌面应用')}</span>
              </SettingRow>
              <SettingRow title={t('语音合成')}>
                <span className="preference-value">{t(desktop ? '待服务验证' : '需桌面应用')}</span>
              </SettingRow>
              <SettingRow title={t('应用声音采集')}>
                <span className="preference-value">
                  {t(
                    !runtime
                      ? '读取中…'
                      : runtime.nativeCapture
                        ? '采集诊断已接入，实时 ASR 待接入'
                        : '尚未接入',
                  )}
                </span>
              </SettingRow>
            </div>
          </details>
        </div>
      </section>
    </div>
  );
}
