import { parseSettings, writeSettingsWithRollback } from './settings';
import type { Settings } from './types';

/** Validate and write reversible preferences before changing the native credential store. */
export async function commitSettings(
  previous: Settings,
  draft: Settings,
  configureShortcut: (shortcut: string) => Promise<void>,
  changeCredential?: () => Promise<void>,
) {
  const next = parseSettings(draft);
  const before = previous.composer.playbackShortcut ?? '';
  const after = next.composer.playbackShortcut ?? '';
  if (before !== after) await configureShortcut(after);
  let undo: (() => void) | undefined;
  try {
    undo = writeSettingsWithRollback(next);
    if (changeCredential) await changeCredential();
    return next;
  } catch (error) {
    let rollbackFailed = false;
    try {
      undo?.();
    } catch {
      rollbackFailed = true;
    }
    if (before !== after) {
      await configureShortcut(before).catch(() => {
        rollbackFailed = true;
      });
    }
    if (rollbackFailed) throw new Error('未能还原全部设置，请重新打开应用并检查配置和快捷键。');
    throw error;
  }
}
