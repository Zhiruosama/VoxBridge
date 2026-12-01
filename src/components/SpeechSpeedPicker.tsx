import { t } from '../i18n';
import SpeechSliderPicker from './SpeechSliderPicker';
import SpeechSpeed from './SpeechSpeed';

export default function SpeechSpeedPicker({
  value = 1,
  onChange,
  disabled = false,
}: {
  value?: number;
  onChange: (speed: number) => void;
  disabled?: boolean;
}) {
  return (
    <SpeechSliderPicker
      label={t('调整语速')}
      heading={t('语速')}
      description={t('语速 {0} 倍 · 下一次生成生效', value.toFixed(2))}
      triggerContent={`${value.toFixed(2)}×`}
      disabled={disabled}
    >
      <SpeechSpeed value={value} onChange={onChange} />
    </SpeechSliderPicker>
  );
}
