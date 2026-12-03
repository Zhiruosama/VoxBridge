import type { ProviderProfile, SubtitleContextMode } from './types';
import { speechOptions, supportsEmotion } from './speech-options';

const outgoingHistoryWindowMs = 60_000;
const standardOutgoingTurns = 3;
const casualHistoryWindowMs = 45_000;
const casualMinTurns = 6;
const casualMaxTurns = 18;
const casualTargetCharacters = 360;
const outgoingMaxCharacters = 1200;

export type ConversationTurn = { role: 'self' | 'remote'; text: string };
export type SpeechPlan = {
  translation: string;
  speech?: { emotion?: string; speed_multiplier?: number };
};

/** Session-only, receipt-time history. Corrections replace hypotheses, never duplicate them. */
export class SpeechConversation {
  private turns: (ConversationTurn & { id: string; at: number })[] = [];
  clear() {
    this.turns = [];
  }
  remember(id: string, role: ConversationTurn['role'], text: string, now = Date.now()) {
    this.turns = this.turns.filter((turn) => now - turn.at <= outgoingHistoryWindowMs);
    const source = Array.from(text.trim()).slice(-outgoingMaxCharacters).join('');
    const previous = this.turns.findIndex((turn) => turn.id === id);
    if (previous >= 0) {
      if (source) this.turns[previous] = { ...this.turns[previous], text: source };
      else this.turns.splice(previous, 1);
      return;
    }
    if (!source) return;
    this.turns.push({ id, role, text: source, at: now });
    // Keep each side's recent turns when one side produces most of the captions.
    const sameRole = this.turns.filter((turn) => turn.role === role);
    if (sameRole.length > casualMaxTurns) this.turns.splice(this.turns.indexOf(sameRole[0]), 1);
  }

  snapshot(now = Date.now()): ConversationTurn[] {
    const selected: ConversationTurn[] = [];
    let characters = 0;
    for (const turn of this.turns.slice().reverse()) {
      if (now - turn.at > 60_000) continue;
      if (selected.length === 12 || characters + turn.text.length > 4000) break;
      selected.unshift({ role: turn.role, text: turn.text });
      characters += turn.text.length;
    }
    return selected;
  }

  outgoingSnapshot(mode: SubtitleContextMode | null, now = Date.now()): ConversationTurn[] {
    const casual = mode === 'conversation';
    const ageLimit = casual ? casualHistoryWindowMs : outgoingHistoryWindowMs;
    const turnLimit = casual ? casualMaxTurns : standardOutgoingTurns;
    const recent = this.turns
      .filter((turn) => now - turn.at <= ageLimit && (casual || turn.role === 'self'))
      .reverse();
    const bothSides =
      recent.some((turn) => turn.role === 'self') && recent.some((turn) => turn.role === 'remote');
    const selected: ConversationTurn[] = [];
    const includedRoles = new Set<ConversationTurn['role']>();
    let characters = 0;
    for (const { role, text } of recent) {
      if (selected.length === turnLimit) break;

      const enoughContext =
        selected.length >= casualMinTurns && characters >= casualTargetCharacters;
      const lastSlotForOtherSide =
        bothSides && includedRoles.size === 1 && selected.length === turnLimit - 1;
      if (casual && includedRoles.has(role) && (enoughContext || lastSlotForOtherSide)) continue;

      const length = Array.from(text).length;
      if (characters + length > outgoingMaxCharacters) continue;
      selected.unshift({ role, text });
      includedRoles.add(role);
      characters += length;
    }
    return selected;
  }
}

/** Per-request copy: automatic prosody never overwrites saved voice settings. */
export function plannedSpeech(profile: ProviderProfile, plan?: SpeechPlan): ProviderProfile {
  const baseline = speechOptions(profile);
  if (!plan?.speech || profile.adapter !== 'minimax_tts_ws' || baseline.emotion !== 'auto')
    return profile;
  const common = ['calm', 'happy', 'sad', 'angry', 'fearful', 'disgusted', 'surprised'];
  const emotion =
    common.includes(plan.speech.emotion ?? '') &&
    supportsEmotion(profile.modelId, plan.speech.emotion!)
      ? (plan.speech.emotion as typeof baseline.emotion)
      : 'auto';
  const multiplier = plan.speech.speed_multiplier;
  const factor =
    typeof multiplier === 'number' &&
    Number.isFinite(multiplier) &&
    multiplier >= 0.9 &&
    multiplier <= 1.1
      ? multiplier
      : 1;
  return {
    ...profile,
    speed: Math.min(2, Math.max(0.5, (profile.speed ?? 1) * factor)),
    speechOptions: { ...baseline, emotion },
  };
}
