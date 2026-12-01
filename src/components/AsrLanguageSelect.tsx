import { asrLanguages, asrLanguageHint } from '../core/asr-language';
import type { ProviderProfile } from '../core/types';
import { t } from '../i18n';
import Select from './Select';

export default function AsrLanguageSelect({
  value,
  onChange,
  profile,
  disabled,
  label = '识别语言',
}: {
  value: string;
  onChange: (value: string) => void;
  profile: ProviderProfile;
  disabled?: boolean;
  label?: string;
}) {
  const hint = asrLanguageHint(profile, value);
  return (
    <div className="asr-language-control" title={hint ? t(hint) : undefined}>
      <Select
        label={label}
        valuePrefix={label}
        value={value}
        onChange={onChange}
        disabled={disabled}
        options={asrLanguages.map((language) => ({ value: language, label: language }))}
        compact
      />
    </div>
  );
}
