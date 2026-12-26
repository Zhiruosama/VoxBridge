import type { Settings } from './types';

// Other windows can toggle these preferences while the settings panel is
// awaiting a key write. Queue only the changed fields, never the old profile.
export type PendingPreferences = {
  content?: Settings['subtitle']['content'];
  automaticUpdates?: boolean;
};

export function applyPreferences(settings: Settings, changes: PendingPreferences): Settings {
  return {
    ...settings,
    automaticUpdates: changes.automaticUpdates ?? settings.automaticUpdates,
    subtitle: changes.content
      ? { ...settings.subtitle, content: changes.content }
      : settings.subtitle,
  };
}

/** Only appearance is previewed. Clipboard, selection and manual requests use committed profiles. */
export function textToolSettings(saved: Settings, draft: Settings): Settings {
  return {
    ...saved,
    theme: draft.theme,
    uiLanguage: draft.uiLanguage,
    textOverlay: draft.textOverlay,
    textTranslationOpacity: draft.textTranslationOpacity,
  };
}

// Workspace controls update individual fields. Mirror those changes without overwriting
// unrelated edits, including an edit to a different field in the same voice profile.
function changed<T extends object>(current: T, saved: T, next: T): T {
  if (saved === next) return current;
  const result = { ...current };
  for (const key of Object.keys(next) as (keyof T)[]) {
    if (next[key] !== saved[key]) result[key] = next[key];
  }
  return result;
}

export function mergeQuickChanges(draft: Settings, saved: Settings, next: Settings): Settings {
  if (draft === saved) return next;
  return {
    ...changed(draft, saved, next),
    active: changed(draft.active, saved.active, next.active),
    audio: changed(draft.audio, saved.audio, next.audio),
    composer: changed(draft.composer, saved.composer, next.composer),
    listening: changed(draft.listening, saved.listening, next.listening),
    profiles: draft.profiles.map((profile) => {
      const before = saved.profiles.find((item) => item.id === profile.id);
      const after = next.profiles.find((item) => item.id === profile.id);
      return before && after ? changed(profile, before, after) : profile;
    }),
  };
}
