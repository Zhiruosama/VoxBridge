import { useRef, useState } from 'react';
import { ChevronLeft, ChevronRight, Pencil, Plus, Search, Trash2, X } from 'lucide-react';
import { t } from '../i18n';
import {
  nicknameLimit,
  validNickname,
  validRecognitionNickname,
  type Nickname,
} from '../core/nicknames';

const pageSize = 8;

export default function NicknameEditor({
  nicknames,
  onChange,
}: {
  nicknames: Nickname[];
  onChange: (nicknames: Nickname[]) => void;
}) {
  const dialog = useRef<HTMLDialogElement>(null);
  const manage = useRef<HTMLButtonElement>(null);
  const search = useRef<HTMLInputElement>(null);
  const [query, setQuery] = useState('');
  const [page, setPage] = useState(0);
  const [edit, setEdit] = useState<(Nickname & { index: number }) | null>(null);
  const needle = query.trim().toLowerCase();
  const matches = nicknames
    .map((item, index) => ({ ...item, index }))
    .filter((item) => item.name.toLowerCase().includes(needle));
  const pageCount = Math.max(1, Math.ceil(matches.length / pageSize));
  const currentPage = Math.min(page, pageCount - 1);
  const first = currentPage * pageSize;
  const visible = matches.slice(first, first + pageSize);
  const name = edit?.name.trim() ?? '';
  const duplicate = nicknames.some(
    (item, index) => index !== edit?.index && item.name.toLowerCase() === name.toLowerCase(),
  );
  const canUseHotword = validRecognitionNickname(name);

  function begin(index: number) {
    const entry = nicknames.at(index) ?? { name: '', recognition: false };
    setEdit({ ...entry, index });
  }

  return (
    <section className="preference-section" aria-labelledby="nicknames-heading">
      <h2 id="nicknames-heading">{t('昵称表管理')}</h2>
      <div className="preference-card">
        <div className="preference-row">
          <div className="preference-copy">
            <h3>{t('昵称')}</h3>
            <p>
              {t(
                '{0} 个昵称，{1} 个用于语音识别',
                nicknames.length,
                nicknames.filter((item) => item.recognition).length,
              )}
            </p>
          </div>
          <div className="preference-control">
            <button
              ref={manage}
              type="button"
              aria-haspopup="dialog"
              aria-label={t('管理昵称表')}
              onClick={() => {
                dialog.current?.showModal();
                search.current?.focus();
              }}
            >
              {t('管理')}
            </button>
          </div>
        </div>
      </div>

      <dialog
        ref={dialog}
        className="nickname-dialog"
        aria-labelledby="nickname-dialog-title"
        onCancel={(event) => {
          if (!edit) return;
          event.preventDefault();
          setEdit(null);
        }}
        onClose={() => {
          setEdit(null);
          setQuery('');
          setPage(0);
          manage.current?.focus();
        }}
      >
        <div className="nickname-dialog-inner">
          <header className="nickname-dialog-heading">
            <h2 id="nickname-dialog-title">
              {t(edit ? (edit.index === nicknames.length ? '添加昵称' : '编辑昵称') : '昵称表管理')}
            </h2>
            <button
              type="button"
              className="icon-button"
              aria-label={t(edit ? '取消' : '关闭昵称表')}
              onClick={() => (edit ? setEdit(null) : dialog.current?.close())}
            >
              <X size={18} />
            </button>
          </header>

          {edit ? (
            <form
              className="nickname-form"
              onSubmit={(event) => {
                event.preventDefault();
                if (!validNickname(name) || duplicate) return;
                const next = nicknames.slice();
                next[edit.index] = { name, recognition: edit.recognition && canUseHotword };
                onChange(next);
                if (edit.index === nicknames.length) {
                  setQuery('');
                  setPage(Math.floor(edit.index / pageSize));
                }
                setEdit(null);
              }}
            >
              <label className="nickname-field">
                <span>{t('昵称')}</span>
                <input
                  autoFocus
                  spellCheck={false}
                  value={edit.name}
                  onChange={(event) => setEdit({ ...edit, name: event.target.value })}
                />
              </label>
              <div className="nickname-hotword-option">
                <label>
                  <input
                    type="checkbox"
                    checked={edit.recognition && canUseHotword}
                    disabled={!canUseHotword}
                    onChange={(event) => setEdit({ ...edit, recognition: event.target.checked })}
                  />
                  {t('用作识别热词')}
                </label>
                <p>
                  {t(
                    canUseHotword
                      ? '千问实时识别会在下次开始监听或录音时参考该拼写。'
                      : '识别热词最多 7 个英文词，包含非 ASCII 字符时最多 15 个字符。',
                  )}
                </p>
              </div>
              {duplicate && (
                <p className="nickname-error" role="alert">
                  {t('这个昵称已经添加了。')}
                </p>
              )}
              {name && !validNickname(name) && (
                <p className="nickname-error" role="alert">
                  {t('昵称须为一行，最多 64 个字符。')}
                </p>
              )}
              <footer className="nickname-dialog-footer nickname-form-actions">
                <button type="button" className="subtle" onClick={() => setEdit(null)}>
                  {t('取消')}
                </button>
                <button
                  className="primary"
                  type="submit"
                  disabled={!validNickname(name) || duplicate}
                >
                  {t('完成')}
                </button>
              </footer>
            </form>
          ) : (
            <>
              <p className="nickname-dialog-note">
                {t('填写语音里实际叫的名字。翻译时会参考当前原文中匹配的昵称。')}
              </p>
              <div className="nickname-toolbar">
                <label className="settings-search nickname-search">
                  <Search size={15} aria-hidden="true" />
                  <input
                    ref={search}
                    autoFocus
                    type="search"
                    aria-label={t('搜索昵称')}
                    placeholder={t('搜索昵称')}
                    value={query}
                    onChange={(event) => {
                      setQuery(event.target.value);
                      setPage(0);
                    }}
                  />
                </label>
                <button
                  type="button"
                  title={
                    nicknames.length >= nicknameLimit
                      ? t('最多可添加 {0} 个昵称', nicknameLimit)
                      : undefined
                  }
                  disabled={nicknames.length >= nicknameLimit}
                  onClick={() => begin(nicknames.length)}
                >
                  <Plus size={15} />
                  {t('添加昵称')}
                </button>
              </div>
              <ul className="nickname-list" aria-label={t('昵称列表')} role="list">
                {visible.map((item) => (
                  <li className="nickname-row" key={item.name}>
                    <strong title={item.name}>{item.name}</strong>
                    {item.recognition && <span className="nickname-status">{t('识别热词')}</span>}
                    <button
                      type="button"
                      className="icon-button"
                      aria-label={t('编辑昵称 {0}', item.name)}
                      onClick={() => begin(item.index)}
                    >
                      <Pencil size={15} />
                    </button>
                    <button
                      type="button"
                      className="icon-button"
                      aria-label={t('删除昵称 {0}', item.name)}
                      onClick={() => {
                        onChange(nicknames.filter((_, index) => index !== item.index));
                        setPage(
                          Math.min(
                            currentPage,
                            Math.max(0, Math.ceil((matches.length - 1) / pageSize) - 1),
                          ),
                        );
                      }}
                    >
                      <Trash2 size={15} />
                    </button>
                  </li>
                ))}
              </ul>
              {!visible.length && (
                <p className="nickname-empty">{t(needle ? '没有匹配的昵称' : '还没有添加昵称')}</p>
              )}
              {matches.length > 0 && (
                <footer className="nickname-dialog-footer">
                  <span role="status">
                    {t(
                      '第 {0}–{1} 条，共 {2} 条',
                      first + 1,
                      first + visible.length,
                      matches.length,
                    )}
                  </span>
                  {pageCount > 1 && (
                    <div className="nickname-pagination">
                      <button
                        type="button"
                        className="icon-button"
                        aria-label={t('上一页')}
                        disabled={currentPage === 0}
                        onClick={() => setPage(currentPage - 1)}
                      >
                        <ChevronLeft size={17} />
                      </button>
                      <button
                        type="button"
                        className="icon-button"
                        aria-label={t('下一页')}
                        disabled={currentPage + 1 >= pageCount}
                        onClick={() => setPage(currentPage + 1)}
                      >
                        <ChevronRight size={17} />
                      </button>
                    </div>
                  )}
                </footer>
              )}
              <p className="nickname-dialog-note">
                {t('关闭后，点击设置页的「保存更改」应用昵称表。')}
              </p>
            </>
          )}
        </div>
      </dialog>
    </section>
  );
}
