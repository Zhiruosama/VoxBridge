export interface Nickname {
  name: string;
  recognition: boolean;
}

export const nicknameLimit = 200;
export const nicknameLengthLimit = 64;

export function validNickname(name: string) {
  return !!name && [...name].length <= nicknameLengthLimit && !/\p{Cc}|[\u2028\u2029]/u.test(name);
}

export function validRecognitionNickname(name: string) {
  return /^[\x00-\x7f]*$/u.test(name) ? name.split(/ +/).length <= 7 : [...name].length <= 15;
}

export function parseNicknames(value: unknown): Nickname[] {
  if (!Array.isArray(value)) return [];
  const result: Nickname[] = [];
  const seen = new Set<string>();
  for (const item of value) {
    if (result.length === nicknameLimit) break;
    if (!item || typeof item.name !== 'string') continue;
    const name = item.name.trim();
    const key = name.toLowerCase();
    if (!validNickname(name) || seen.has(key)) continue;
    seen.add(key);
    result.push({ name, recognition: item.recognition === true && validRecognitionNickname(name) });
  }
  return result;
}

export function recognitionNicknames(nicknames: Nickname[]) {
  return nicknames.filter((entry) => entry.recognition).map((entry) => entry.name);
}
