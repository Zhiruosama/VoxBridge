import { invoke } from '@tauri-apps/api/core';
import App from './App';
import { bootstrapPrivatePreset } from './core/private-preset';

export async function mainWindow(desktop: boolean) {
  let bootstrapError = '';
  if (desktop) {
    try {
      await bootstrapPrivatePreset((install) => invoke('private_preset', { install }));
    } catch {
      bootstrapError = '体验配置导入失败，原有设置与密钥未覆盖，请重启重试。';
    }
  }
  return <App bootstrapError={bootstrapError} />;
}
