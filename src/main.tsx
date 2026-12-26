import React from 'react';
import ReactDOM from 'react-dom/client';
import { getCurrentWebviewWindow } from '@tauri-apps/api/webviewWindow';
import { isTauri } from '@tauri-apps/api/core';
import '@fontsource-variable/noto-sans-sc';
import './styles.css';

const desktop = isTauri();
const label = desktop ? getCurrentWebviewWindow().label : 'main';
const overlayWindow = ['subtitle', 'text-overlay', 'selection'].includes(label);
if (overlayWindow) document.documentElement.dataset.overlay = 'true';

function StartupReady() {
  React.useLayoutEffect(() => {
    window.dispatchEvent(new Event('voxbridge:ready'));
  }, []);
  return null;
}

async function loadWindow() {
  switch (label) {
    case 'subtitle':
      return React.createElement((await import('./components/SubtitleOverlay')).default);
    case 'text-overlay':
      return React.createElement((await import('./components/TextTranslationOverlay')).default);
    case 'selection':
      return React.createElement((await import('./components/SelectionPanel')).default);
    case 'setup': {
      const mode = new URLSearchParams(location.search).get('mode');
      if (mode === 'uninstall')
        return React.createElement((await import('./components/Uninstall')).default);
      if (mode === 'update')
        return React.createElement((await import('./components/UpdateSetup')).default);
      return React.createElement((await import('./components/Setup')).default);
    }
    default:
      return (await import('./main-window')).mainWindow(desktop);
  }
}

async function start() {
  // Keep the splash until the actual window commits, including its styles and preset.
  const content = await loadWindow();
  ReactDOM.createRoot(document.getElementById('root')!).render(
    <React.StrictMode>
      {content}
      {!overlayWindow && <StartupReady />}
    </React.StrictMode>,
  );
}
void start();
