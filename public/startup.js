// Runs before the main bundle and fonts, including when loading them fails.
(() => {
  const root = document.documentElement;
  if (['subtitle', 'text-overlay', 'selection'].includes(new URLSearchParams(location.search).get('window'))) {
    root.dataset.overlay = 'true';
    return;
  }
  let settings;
  try {
    settings = JSON.parse(localStorage.getItem('voxbridge.settings.v1') || '{}');
  } catch {
    // The application reports unreadable settings after mounting.
  }
  const theme = settings?.theme;
  root.dataset.theme =
    theme === 'light' || (theme === 'system' && matchMedia('(prefers-color-scheme: light)').matches)
      ? 'light'
      : 'dark';
  root.dataset.language = ['en', 'ru'].includes(settings?.uiLanguage)
    ? settings.uiLanguage
    : 'zh-CN';
  root.lang = root.dataset.language;
  const slowStartup = setTimeout(() => {
    const caption = document.getElementById('startup-caption');
    const retry = document.getElementById('startup-retry');
    if (!caption || !retry) return;
    caption.textContent =
      root.dataset.language === 'en'
        ? 'Startup is taking longer than expected. Try reloading.'
        : root.dataset.language === 'ru'
          ? 'Запуск занимает больше времени, чем обычно. Попробуйте перезагрузить.'
          : '启动时间较长，请尝试重新加载。';
    if (root.dataset.language === 'ru') retry.textContent = 'Перезагрузить';
    retry.hidden = false;
    retry.addEventListener('click', () => location.reload());
  }, 12000);

  // Keep the loading layer outside React's root. Once the UI has committed,
  // paint it underneath before fading the old surface away, without a hold delay.
  window.addEventListener(
    'voxbridge:ready',
    () => {
      clearTimeout(slowStartup);
      const splash = document.getElementById('startup-screen');
      if (!splash) return;
      const finish = () => splash.remove();
      splash.setAttribute('aria-hidden', 'true');
      splash.inert = true;
      if (matchMedia('(prefers-reduced-motion: reduce)').matches) {
        finish();
        return;
      }
      requestAnimationFrame(() =>
        requestAnimationFrame(() => {
          splash.addEventListener('animationend', (event) => {
            if (event.target === splash) finish();
          });
          splash.classList.add('startup-leaving');
          // Also clean up if the window becomes hidden or animations are disabled.
          setTimeout(finish, 600);
        }),
      );
    },
    { once: true },
  );
})();
