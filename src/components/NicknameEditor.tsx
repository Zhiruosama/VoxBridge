import { useState } from 'react';
import { Pencil, Plus, Trash2 } from 'lucide-react';
import { t } from '../i18n';
import {
  nicknameLimit,
  validNickname,
  validRecognitionNickname,
  type Nickname,
} from '../core/nicknames';

export default function NicknameEditor({
  nicknames,
  onChange,
}: {
  nicknames: Nickname[];
  onChange: (nicknames: Nickname[]) => void;
}) {
  const [edit, setEdit] = useState<(Nickname & { index: number }) | null>(null);
  function begin(index: number) {
    const entry = nicknames.at(index) ?? { name: '', recognition: false };
    setEdit({ ...entry, index });
  }
  const name = edit?.name.trim() ?? '';
  const duplicate = nicknames.some(
    (item, index) => index !== edit?.index && item.name.toLowerCase() === name.toLowerCase(),
  );
  const canUseHotword = validRecognitionNickname(name);
  return (
    <section className="preference-section preset-editor" aria-labelledby="nicknames-heading">
      <div className="preference-section-title preset-editor-heading">
        <h2 id="nicknames-heading">{t('昵称表管理')}</h2>
        <button
          type="button"
          className="subtle"
          disabled={edit !== null || nicknames.length >= nicknameLimit}
          onClick={() => begin(nicknames.length)}
        >
          <Plus size={13} />
          {t('添加昵称')}
        </button>
      </div>
      <div className="preference-card preset-editor-card">
        <p className="preset-editor-empty">
          {t('填写语音里实际叫的名字。昵称随翻译请求发送，帮助区分人名和普通词。')}
        </p>
        <p className="preset-editor-empty">
          {t('开启识别热词后，千问 3.0 / 3.1 实时识别会在下次开始监听或录音时优先参考该拼写。')}
        </p>
        {nicknames.map((item, index) => (
          <div className="preset-editor-row" key={item.name}>
            <div>
              <strong>{item.name}</strong>
              {item.recognition && <span>{t('识别热词')}</span>}
            </div>
            <button
              type="button"
              className="icon-button"
              aria-label={t('编辑昵称 {0}', item.name)}
              disabled={edit !== null}
              onClick={() => begin(index)}
            >
              <Pencil size={13} />
            </button>
            <button
              type="button"
              className="icon-button"
              aria-label={t('删除昵称 {0}', item.name)}
              disabled={edit !== null}
              onClick={() => onChange(nicknames.filter((_, i) => i !== index))}
            >
              <Trash2 size={13} />
            </button>
          </div>
        ))}
        {edit && (
          <form
            className="preset-editor-form"
            aria-label={t('编辑昵称')}
            onSubmit={(event) => {
              event.preventDefault();
              if (!validNickname(name) || duplicate) return;
              const next = nicknames.slice();
              next[edit.index] = { name, recognition: edit.recognition && canUseHotword };
              onChange(next);
              setEdit(null);
            }}
          >
            <label>
              <span>{t('昵称')}</span>
              <input
                autoFocus
                spellCheck={false}
                placeholder="murane"
                value={edit.name}
                onChange={(event) => setEdit({ ...edit, name: event.target.value })}
              />
            </label>
            <label className="nickname-hotword">
              <input
                type="checkbox"
                checked={edit.recognition && canUseHotword}
                disabled={!canUseHotword}
                onChange={(event) => setEdit({ ...edit, recognition: event.target.checked })}
              />
              <span>{t('用作识别热词')}</span>
            </label>
            {duplicate && <p role="alert">{t('这个昵称已经添加了。')}</p>}
            {name && !validNickname(name) && (
              <p role="alert">{t('昵称须为一行，最多 64 个字符。')}</p>
            )}
            {!canUseHotword && (
              <p>{t('识别热词最多 7 个英文词，包含非 ASCII 字符时最多 15 个字符。')}</p>
            )}
            <div className="preset-editor-actions">
              <span>{t('完成后点击右上角保存更改')}</span>
              <button type="button" className="subtle" onClick={() => setEdit(null)}>
                {t('取消')}
              </button>
              <button type="submit" disabled={!validNickname(name) || duplicate}>
                {t('完成')}
              </button>
            </div>
          </form>
        )}
      </div>
    </section>
  );
}
