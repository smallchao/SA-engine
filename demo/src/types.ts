// Engine JSON view types (see crates/mtg-engine/src/view.rs & decision.rs).
export type Lang = 'en' | 'zh';
export type ManaColor = 'W' | 'U' | 'B' | 'R' | 'G' | 'C';

export type Target = { player: number } | { object: number };

export interface CardView {
  id: number;
  name: string;
  owner: number;
  controller: number;
  tapped: boolean;
  damage: number;
  power: number | null;
  toughness: number | null;
  keywords: unknown[];
  counters: [unknown, number][];
  attachedTo?: number | null;
  token: boolean;
  faceDown?: boolean;
  realName?: string;
  backFace?: boolean;
}

export interface SeatView {
  id: number;
  life: number;
  lost: boolean;
  handCount: number;
  libraryCount: number;
  hand: CardView[] | null;
  knownHand?: CardView[];
  graveyard: CardView[];
  exile: CardView[];
  manaPool: number[];
}

export interface StackView {
  source: CardView;
  isSpell: boolean;
  controller: number;
  targets: Target[][];
}

export interface Decision {
  kind: string;
  player?: number;
  options?: unknown[];
  candidates?: number[];
  defenders?: Target[];
  attackers?: number[];
  min?: number;
  max?: number;
  purpose?: string;
  bottom?: number;
  hand?: number[];
}

export type Action = { kind: string; [k: string]: unknown };

export interface GameView {
  viewer: number;
  turn: number;
  step: string;
  active: number;
  seats: SeatView[];
  battlefield: CardView[];
  stack: StackView[];
  pending: Decision;
  legalActions: Action[];
}

export interface State {
  ready: boolean;
  cards?: number;
  human: number;
  view: GameView;
  over: number[] | null;
  log: string[];
}

export interface DeckDef {
  id: string;
  name: string;
  nameZh: string;
  colors: ManaColor[];
  blurb: string;
  blurbZh: string;
  cards: [string, number][];
}
