import { parseSettings } from './settings';
import type { ProviderProfile, Settings } from './types';

export interface OriginChange {
  id: string;
  name: string;
  stage: ProviderProfile['stage'];
  before: string;
  after: string;
}

export type ConfirmOrigins = (changes: OriginChange[]) => Promise<boolean>;

/** Compare validated endpoints by protocol, hostname and effective port. Never show URL paths. */
export function changedOrigin(saved: Settings, profile: ProviderProfile): OriginChange | null {
  const previous = saved.profiles.find((entry) => entry.id === profile.id);
  if (!profile.baseUrl.trim() || profile.baseUrl === previous?.baseUrl) return null;
  const before = previous?.baseUrl.trim() ? new URL(previous.baseUrl).origin : '';
  const after = new URL(profile.baseUrl).origin;
  if (before === after) return null;
  return { id: profile.id, stage: profile.stage, name: profile.name, before, after };
}

/** One save can include edits on other tabs. Only a key actually being replaced is exempt. */
export async function approveSettingsSave(
  saved: Settings,
  draft: Settings,
  replacingKeyFor: string | undefined,
  credentialStatus: (id: string) => Promise<boolean>,
  confirmOrigins: ConfirmOrigins,
): Promise<Settings | null> {
  const snapshot = parseSettings(draft);
  const changes: OriginChange[] = [];
  for (const profile of snapshot.profiles) {
    if (profile.id === replacingKeyFor) continue;
    const change = changedOrigin(saved, profile);
    if (change && (await credentialStatus(profile.id))) changes.push(change);
  }
  if (changes.length && !(await confirmOrigins(changes))) return null;
  return snapshot;
}
