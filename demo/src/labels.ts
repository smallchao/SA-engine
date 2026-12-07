import type { Action, GameView, Lang, Target } from './types';

export function nameMap(v: GameView): Map<number, string> {
  const m = new Map<number, string>();
  const add = (cs: { id: number; name: string }[] | null | undefined) => cs?.forEach((c) => m.set(c.id, c.name));
  v.seats.forEach((s) => {
    add(s.hand);
    add(s.graveyard);
    add(s.exile);
  });
  add(v.battlefield);
  v.stack.forEach((s) => m.set(s.source.id, s.source.name));
  return m;
}

export function targetName(t: Target, names: Map<number, string>, lang: Lang = 'en', human = 0): string {
  if ('player' in t) {
    if (lang === 'zh') return t.player === human ? '你' : '对手';
    return t.player === human ? 'You' : 'Opponent';
  }
  return names.get(t.object) ?? `#${t.object}`;
}

export function describe(a: Action, names: Map<number, string>, lang: Lang = 'en', human = 0): string {
  const n = (id: unknown) => names.get(id as number) ?? `#${String(id)}`;
  const targets = ((a.choices as { targets?: Target[][] } | undefined)?.targets ?? []).flat();
  const to = targets.length ? ` → ${targets.map((t) => targetName(t, names, lang, human)).join(', ')}` : '';
  if (lang === 'zh') {
    switch (a.kind) {
      case 'pass': return '让过';
      case 'playLand': return `下地 ${n(a.card)}`;
      case 'cast': return `施放 ${n(a.card)}${to}`;
      case 'activate': return `启动 ${n(a.source)}（异能 ${(a.index as number) + 1}）${to}`;
      case 'activateMana': return `横置 ${n(a.source)} 产费`;
      default: return a.kind;
    }
  }
  switch (a.kind) {
    case 'pass': return 'Pass';
    case 'playLand': return `Play ${n(a.card)}`;
    case 'cast': return `Cast ${n(a.card)}${to}`;
    case 'activate': return `Activate ${n(a.source)} (ability ${(a.index as number) + 1})${to}`;
    case 'activateMana': return `Tap ${n(a.source)} for mana`;
    default: return a.kind;
  }
}

export function scryfallArtUrl(name: string): string {
  return `https://api.scryfall.com/cards/named?exact=${encodeURIComponent(name)}&format=image&version=normal`;
}

export type CardTone = 'W' | 'U' | 'B' | 'R' | 'G' | 'gold';

const CARD_TONE_MAP: Record<string, CardTone> = {
  Plains: 'W',
  'Savannah Lions': 'W',
  'Serra Angel': 'W',
  Island: 'U',
  'Air Elemental': 'U',
  Counterspell: 'U',
  Cancel: 'U',
  Divination: 'U',
  Swamp: 'B',
  'Doom Blade': 'B',
  'Vampire Nighthawk': 'B',
  'Walking Corpse': 'B',
  Mountain: 'R',
  'Lightning Bolt': 'R',
  'Goblin Guide': 'R',
  'Raging Goblin': 'R',
  'Gray Ogre': 'R',
  'Hill Giant': 'R',
  Forest: 'G',
  'Llanowar Elves': 'G',
  'Elvish Mystic': 'G',
  'Grizzly Bears': 'G',
  'Giant Growth': 'G',
  'Centaur Courser': 'G',
  'Craw Wurm': 'G',
};

export function cardTone(name: string): CardTone {
  return CARD_TONE_MAP[name] ?? 'gold';
}

export function formatKeyword(kw: unknown): string {
  if (typeof kw === 'string') {
    return kw.replace(/([a-z])([A-Z])/g, '$1 $2');
  }
  if (kw && typeof kw === 'object') {
    const entries = Object.entries(kw as Record<string, unknown>);
    if (entries.length === 1) {
      const [k, v] = entries[0];
      const cleanK = k.replace(/([a-z])([A-Z])/g, '$1 $2');
      return typeof v === 'string' || typeof v === 'number' ? `${cleanK} ${v}` : cleanK;
    }
  }
  return String(kw);
}

export function formatCounter(kind: unknown, count: number): string {
  if (typeof kind === 'string') {
    if (kind === 'p1p1' || kind === 'P1P1') return `+1/+1 ×${count}`;
    if (kind === 'm1m1' || kind === 'M1M1') return `-1/-1 ×${count}`;
    return `${kind} ×${count}`;
  }
  if (kind && typeof kind === 'object') {
    const obj = kind as Record<string, unknown>;
    if ('named' in obj) return `${String(obj.named)} ×${count}`;
    const entries = Object.entries(obj);
    if (entries.length === 1) return `${entries[0][0]} ×${count}`;
  }
  return `● ×${count}`;
}
