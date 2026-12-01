import { Volume2, VolumeX } from 'lucide-react';
import { useState, type CSSProperties } from 'react';
import { maxSendVolume } from '../core/audio-routing';
import { t } from '../i18n';
import SpeechSliderPicker from './SpeechSliderPicker';

export default function SendVolumePicker({
  value,
  onChange,
  disabled,
}: {
  value: number;
  onChange: (volume: number) => void;
  disabled: boolean;
}) {
  const Icon = value === 0 ? VolumeX : Volume2;
  return (
    <SpeechSliderPicker
      label={t('发送音量')}
      heading={t('发送音量')}
      description={t('发送与并行试听的音量 · {0}%', value)}
      className="send-volume-trigger"
      triggerContent={
        <>
          <Icon aria-hidden="true" size={16} />
          {value}%
        </>
      }
      disabled={disabled}
    >
      <SendVolumeSlider value={value} onChange={onChange} />
    </SpeechSliderPicker>
  );
}

function SendVolumeSlider({
  value,
  onChange,
}: {
  value: number;
  onChange: (volume: number) => void;
}) {
  // Keep the thumb responsive while the volume is applied through the main window.
  const [volume, setVolume] = useState(value);
  return (
    <div
      className="speech-speed-control"
      style={{ '--range-progress': `${(volume / maxSendVolume) * 100}%` } as CSSProperties}
    >
      <input
        type="range"
        aria-label={t('发送音量')}
        aria-valuetext={`${volume}%`}
        min={0}
        max={maxSendVolume}
        step={5}
        value={volume}
        onChange={(event) => {
          const next = event.currentTarget.valueAsNumber;
          setVolume(next);
          onChange(next);
        }}
      />
      <output>{volume}%</output>
    </div>
  );
}
