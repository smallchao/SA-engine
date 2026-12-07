import { useCallback, useEffect, useMemo, useState } from 'react';
import { CardTile, CardZoomPreview } from './CardTile';
import rawDecks from './decks.json';
import { engine, initEngine } from './engine';
import { PHASE_RAIL, stepLabel, t } from './i18n';
import { Inspector } from './Inspector';
import { describe, nameMap, targetName } from './labels';
import { Prompt } from './Prompt';
import type { Action, CardView, DeckDef, Lang, ManaColor, SeatView, State } from './types';

const DECKS = rawDecks as DeckDef[];
const MANA_ORDER: ManaColor[] = ['W', 'U', 'B', 'R', 'G', 'C'];

const expandDeck = (d: DeckDef) => d.cards.flatMap(([n, k]) => Array<string>(k).fill(n));
const deckSize = (d: DeckDef) => d.cards.reduce((sum, [, k]) => sum + k, 0);
const randomSeed = () => Math.floor(Math.random() * 1_000_000_000);

function aggregateDecklist(cards: [string, number][]): [string, number][] {
  const counts = new Map<string, number>();
  for (const [name, qty] of cards) {
    counts.set(name, (counts.get(name) ?? 0) + qty);
  }
  return [...counts.entries()];
}

export function App() {
  const [ready, setReady] = useState<string>('loading');
  const [lang, setLang] = useState<Lang>('en');
  const [mine, setMine] = useState('red');
  const [theirs, setTheirs] = useState('green');
  const [seed, setSeed] = useState<number>(() => randomSeed());
  const [activeSeed, setActiveSeed] = useState<number>(seed);
  const [state, setState] = useState<State | null>(null);
  const [error, setError] = useState('');

  useEffect(() => {
    (async () => {
      try {
        const base = import.meta.env.BASE_URL;
        await initEngine(base);
        const pack = await (await fetch(`${base}cards.txt`)).text();
        const r = engine.load(pack);
        if (!r.ok) throw new Error(r.error);
        setReady('ok');
      } catch (e) {
        setReady(`Could not load the engine: ${String(e)}`);
      }
    })();
  }, []);

  const apply = useCallback((r: ReturnType<typeof engine.state>) => {
    if (r.ok) {
      setState(r.state);
      setError('');
    } else {
      setError(r.error);
    }
  }, []);

  const launch = useCallback(
    (useSeed: number) => {
      const findDeck = (id: string) => expandDeck(DECKS.find((x) => x.id === id) ?? DECKS[0]);
      setActiveSeed(useSeed);
      apply(engine.newGame([findDeck(mine), findDeck(theirs)], useSeed));
    },
    [mine, theirs, apply],
  );

  if (ready !== 'ok') {
    return (
      <div className="loading-screen">
        <div className="loading-wordmark">SA-engine</div>
        <div className="loading-sub">{ready === 'loading' ? t(lang, 'loading') : ready}</div>
      </div>
    );
  }

  if (!state?.view) {
    return (
      <Lobby
        lang={lang}
        setLang={setLang}
        mine={mine}
        theirs={theirs}
        setMine={setMine}
        setTheirs={setTheirs}
        seed={seed}
        setSeed={setSeed}
        onLaunch={() => launch(seed)}
        error={error}
      />
    );
  }

  return (
    <GameTable
      state={state}
      lang={lang}
      setLang={setLang}
      seed={activeSeed}
      act={(a) => apply(engine.act(a))}
      auto={() => apply(engine.auto())}
      rematchSameSeed={() => launch(activeSeed)}
      rematchNewSeed={() => {
        const next = randomSeed();
        setSeed(next);
        launch(next);
      }}
      back={() => setState(null)}
      error={error}
    />
  );
}

/* ─────────────────────────── Match Setup Lobby ─────────────────────────── */

interface LobbyProps {
  lang: Lang;
  setLang(v: Lang): void;
  mine: string;
  theirs: string;
  setMine(v: string): void;
  setTheirs(v: string): void;
  seed: number;
  setSeed(v: number): void;
  onLaunch(): void;
  error: string;
}

function Lobby(p: LobbyProps) {
  const [expanded, setExpanded] = useState<Record<string, boolean>>({});
  const toggleList = (key: string) => setExpanded((prev) => ({ ...prev, [key]: !prev[key] }));

  const renderDeckGrid = (prefix: string, current: string, onSelect: (id: string) => void) => (
    <div className="deck-grid">
      {DECKS.map((d) => {
        const key = `${prefix}-${d.id}`;
        const isSelected = current === d.id;
        const isOpen = !!expanded[key];
        const total = deckSize(d);
        const list = aggregateDecklist(d.cards);

        return (
          <div
            key={d.id}
            className={`deck-card ${isSelected ? 'is-selected' : ''}`}
            onClick={() => onSelect(d.id)}
            role="button"
            tabIndex={0}
            onKeyDown={(e) => {
              if (e.key === 'Enter' || e.key === ' ') {
                e.preventDefault();
                onSelect(d.id);
              }
            }}
          >
            <div className="deck-top">
              <div className="deck-pips">
                {d.colors.map((c) => (
                  <span key={c} className={`mana-pip pip-${c}`}>
                    {c}
                  </span>
                ))}
              </div>
              <span className="deck-count">
                {total} {t(p.lang, 'cardsCount')}
              </span>
            </div>

            <div className="deck-title">{p.lang === 'zh' ? d.nameZh : d.name}</div>
            <div className="deck-blurb">{p.lang === 'zh' ? d.blurbZh : d.blurb}</div>

            <div className="deck-footer">
              <button
                type="button"
                className="deck-list-toggle"
                onClick={(e) => {
                  e.stopPropagation();
                  toggleList(key);
                }}
              >
                {isOpen ? `▴ ${t(p.lang, 'hideDecklist')}` : `▾ ${t(p.lang, 'showDecklist')}`}
              </button>
            </div>

            {isOpen && (
              <div className="deck-list" onClick={(e) => e.stopPropagation()}>
                {list.map(([name, qty]) => (
                  <div key={name} className="deck-list-row">
                    <span className="deck-list-qty">{qty}×</span>
                    <span className="deck-list-name">{name}</span>
                  </div>
                ))}
              </div>
            )}
          </div>
        );
      })}
    </div>
  );

  return (
    <div className="lobby-shell">
      <div className="lobby">
        <header className="lobby-header">
          <div className="lobby-brand">
            <h1 className="wordmark">SA-engine</h1>
            <div className="engine-pill">
              <span className="pill-dot" />
              {t(p.lang, 'enginePill')}
            </div>
          </div>

          <div className="lang-toggle" role="group" aria-label="Language">
            <button className={p.lang === 'en' ? 'is-on' : ''} onClick={() => p.setLang('en')}>
              EN
            </button>
            <button className={p.lang === 'zh' ? 'is-on' : ''} onClick={() => p.setLang('zh')}>
              中文
            </button>
          </div>
        </header>

        <p className="lobby-subtitle">{t(p.lang, 'lobbySubtitle')}</p>

        <section className="lobby-section">
          <h2 className="section-label">{t(p.lang, 'yourDeck')}</h2>
          {renderDeckGrid('mine', p.mine, p.setMine)}
        </section>

        <section className="lobby-section">
          <h2 className="section-label">{t(p.lang, 'oppDeck')}</h2>
          {renderDeckGrid('foe', p.theirs, p.setTheirs)}
        </section>

        <section className="lobby-launch-bar">
          <div className="seed-box">
            <label className="seed-label" htmlFor="seed-input">
              {t(p.lang, 'seedLabel')}
            </label>
            <div className="seed-controls">
              <input
                id="seed-input"
                type="number"
                className="seed-input"
                value={p.seed}
                onChange={(e) => {
                  const v = parseInt(e.target.value, 10);
                  p.setSeed(Number.isNaN(v) ? 0 : Math.max(0, v));
                }}
              />
              <button type="button" className="btn-surface" onClick={() => p.setSeed(randomSeed())}>
                🎲 {t(p.lang, 'randomize')}
              </button>
            </div>
          </div>

          <button type="button" className="btn-gold btn-launch" onClick={p.onLaunch}>
            {t(p.lang, 'launchMatch')} →
          </button>
        </section>

        {p.error && <p className="err-banner">{p.error}</p>}
        <p className="lobby-disclaimer">{t(p.lang, 'disclaimer')}</p>
      </div>
    </div>
  );
}

/* ─────────────────────────── Arena Game Table ─────────────────────────── */

interface GameTableProps {
  state: State;
  lang: Lang;
  setLang(v: Lang): void;
  seed: number;
  act(a: Action): void;
  auto(): void;
  rematchSameSeed(): void;
  rematchNewSeed(): void;
  back(): void;
  error: string;
}

interface ZoneModalState {
  title: string;
  cards: CardView[];
}

function GameTable(p: GameTableProps) {
  const { view, over, log, human } = p.state;
  const me = view.seats[human];
  const foe = view.seats[1 - human];
  const names = useMemo(() => nameMap(view), [view]);

  const [inspectorOpen, setInspectorOpen] = useState(true);
  const [chooserId, setChooserId] = useState<number | null>(null);
  const [hoveredCard, setHoveredCard] = useState<CardView | null>(null);
  const [zoneModal, setZoneModal] = useState<ZoneModalState | null>(null);

  useEffect(() => {
    setChooserId(null);
  }, [view]);

  // Keyboard shortcuts: 'I' toggles Inspector, 'Escape' closes modal/popover
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        if (zoneModal) setZoneModal(null);
        else if (chooserId !== null) setChooserId(null);
        return;
      }
      const tag = (e.target as HTMLElement | null)?.tagName;
      if (tag === 'INPUT' || tag === 'TEXTAREA' || tag === 'SELECT') return;
      if ((e.key === 'i' || e.key === 'I') && !e.metaKey && !e.ctrlKey && !e.altKey) {
        e.preventDefault();
        setInspectorOpen((v) => !v);
      }
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [zoneModal, chooserId]);

  const mineField = view.battlefield.filter((c) => c.controller === me.id);
  const foeField = view.battlefield.filter((c) => c.controller === foe.id);
  const splitField = (cards: CardView[]) => ({
    creatures: cards.filter((c) => c.power !== null),
    lands: cards.filter((c) => c.power === null),
  });
  const foeSplit = splitField(foeField);
  const meSplit = splitField(mineField);

  const actsFor = (id: number) => view.legalActions.filter((a) => (a.card ?? a.source) === id && a.kind !== 'pass');

  const handleCardClick = (c: CardView) => {
    const acts = actsFor(c.id);
    if (acts.length === 1) {
      p.act(acts[0]);
    } else if (acts.length > 1) {
      setChooserId((prev) => (prev === c.id ? null : c.id));
    }
  };

  const renderManaPool = (pool: number[]) => {
    const active = MANA_ORDER.map((color, idx) => ({ color, count: pool[idx] ?? 0 })).filter((x) => x.count > 0);
    if (active.length === 0) return null;
    return (
      <div className="mana-pool">
        {active.map(({ color, count }) => (
          <span key={color} className={`mana-orb pip-${color}`} title={`${color}: ${count}`}>
            <span className="mana-orb-sym">{color}</span>
            <span className="mana-orb-cnt">{count}</span>
          </span>
        ))}
      </div>
    );
  };

  const renderSeatHud = (seat: SeatView, isMe: boolean) => {
    const isActiveTurn = view.active === seat.id;
    const ownerLabel = isMe ? t(p.lang, 'you') : t(p.lang, 'opponent');
    return (
      <div className={`seat-hud ${isMe ? 'hud-me' : 'hud-foe'} ${isActiveTurn ? 'is-active-turn' : ''}`}>
        <div className="hud-left">
          <div className={`life-badge ${seat.life <= 5 ? 'is-low' : ''}`}>
            <span className="life-icon">♥</span>
            <span className="life-val">{seat.life}</span>
          </div>
          <div className="hud-identity">
            <span className="hud-name">{ownerLabel}</span>
            {isActiveTurn && <span className="active-dot" title={isMe ? t(p.lang, 'yourTurn') : t(p.lang, 'oppTurn')} />}
          </div>
          {renderManaPool(seat.manaPool)}
        </div>

        <div className="hud-zones">
          {!isMe && (
            <div className="zone-pill zone-static" title={t(p.lang, 'hand')}>
              <span className="zone-lbl">{t(p.lang, 'hand')}</span>
              <span className="zone-num">{seat.handCount}</span>
            </div>
          )}
          <div className="zone-pill zone-static" title={t(p.lang, 'library')}>
            <span className="zone-lbl">{t(p.lang, 'library')}</span>
            <span className="zone-num">{seat.libraryCount}</span>
          </div>
          <button
            type="button"
            className="zone-pill zone-clickable"
            onClick={() =>
              setZoneModal({
                title: `${ownerLabel} — ${t(p.lang, 'graveyard')} (${seat.graveyard.length})`,
                cards: seat.graveyard,
              })
            }
          >
            <span className="zone-lbl">{t(p.lang, 'graveyard')}</span>
            <span className="zone-num">{seat.graveyard.length}</span>
          </button>
          <button
            type="button"
            className="zone-pill zone-clickable"
            onClick={() =>
              setZoneModal({
                title: `${ownerLabel} — ${t(p.lang, 'exile')} (${seat.exile.length})`,
                cards: seat.exile,
              })
            }
          >
            <span className="zone-lbl">{t(p.lang, 'exile')}</span>
            <span className="zone-num">{seat.exile.length}</span>
          </button>
        </div>
      </div>
    );
  };

  const myHand = me.hand ?? [];
  const chooserActions = chooserId !== null ? actsFor(chooserId) : [];
  const chooserName = chooserId !== null ? names.get(chooserId) ?? `#${chooserId}` : '';
  const isCombatSubstep =
    view.step === 'beginCombat' ||
    view.step === 'declareAttackers' ||
    view.step === 'declareBlockers' ||
    view.step === 'firstStrikeDamage' ||
    view.step === 'combatDamage' ||
    view.step === 'endCombat';

  return (
    <div className={`game-shell ${inspectorOpen ? 'has-inspector' : ''}`}>
      <div className="table-column">
        {/* Top Bar */}
        <header className="topbar">
          <div className="topbar-left">
            <button type="button" className="btn-ghost btn-sm" onClick={p.back}>
              ← {t(p.lang, 'lobby')}
            </button>
            <div className="turn-pill">
              <span className="turn-num">
                {t(p.lang, 'turn')} {view.turn}
              </span>
              <span className={`turn-who ${view.active === me.id ? 'is-me' : 'is-foe'}`}>
                {view.active === me.id ? t(p.lang, 'yourTurn') : t(p.lang, 'oppTurn')}
              </span>
            </div>
          </div>

          <div className="phase-rail" aria-label="Turn Phases">
            {PHASE_RAIL.map((phase) => {
              const active = phase.steps.includes(view.step);
              return (
                <div key={phase.id} className={`phase-node ${active ? 'is-active' : ''}`}>
                  <span>{p.lang === 'zh' ? phase.zh : phase.en}</span>
                  {active && isCombatSubstep && (
                    <span className="phase-substep">{stepLabel(view.step, p.lang)}</span>
                  )}
                </div>
              );
            })}
          </div>

          <div className="topbar-right">
            <span className="seed-badge" title={`${t(p.lang, 'seed')}: ${p.seed}`}>
              #{p.seed}
            </span>
            <div className="lang-toggle lang-sm">
              <button className={p.lang === 'en' ? 'is-on' : ''} onClick={() => p.setLang('en')}>
                EN
              </button>
              <button className={p.lang === 'zh' ? 'is-on' : ''} onClick={() => p.setLang('zh')}>
                中
              </button>
            </div>
            <button
              type="button"
              className={`btn-surface btn-sm ${inspectorOpen ? 'is-active' : ''}`}
              onClick={() => setInspectorOpen((v) => !v)}
              title={`${t(p.lang, 'inspector')} (I)`}
            >
              {t(p.lang, 'inspector')} <kbd className="kbd">I</kbd>
            </button>
          </div>
        </header>

        {/* Arena Surface */}
        <main className="arena">
          {/* Opponent HUD + Battlefield */}
          <section className="arena-half arena-foe">
            {renderSeatHud(foe, false)}
            <div className="bf-rows">
              <div className="bf-row bf-lands">
                {foeSplit.lands.map((c) => {
                  const acts = actsFor(c.id);
                  return (
                    <CardTile
                      key={c.id}
                      card={c}
                      variant="land"
                      playable={acts.length > 0}
                      actionCount={acts.length}
                      selected={chooserId === c.id}
                      onClick={() => handleCardClick(c)}
                      onHover={setHoveredCard}
                    />
                  );
                })}
              </div>
              <div className="bf-row bf-creatures">
                {foeSplit.creatures.map((c) => {
                  const acts = actsFor(c.id);
                  return (
                    <CardTile
                      key={c.id}
                      card={c}
                      variant="battlefield"
                      playable={acts.length > 0}
                      actionCount={acts.length}
                      selected={chooserId === c.id}
                      onClick={() => handleCardClick(c)}
                      onHover={setHoveredCard}
                    />
                  );
                })}
              </div>
            </div>
          </section>

          {/* Center Horizon Line */}
          <div className="arena-divider">
            <span className="divider-step">{stepLabel(view.step, p.lang)}</span>
          </div>

          {/* Player Battlefield + HUD */}
          <section className="arena-half arena-me">
            <div className="bf-rows">
              <div className="bf-row bf-creatures">
                {meSplit.creatures.map((c) => {
                  const acts = actsFor(c.id);
                  return (
                    <CardTile
                      key={c.id}
                      card={c}
                      variant="battlefield"
                      playable={acts.length > 0}
                      actionCount={acts.length}
                      selected={chooserId === c.id}
                      onClick={() => handleCardClick(c)}
                      onHover={setHoveredCard}
                    />
                  );
                })}
              </div>
              <div className="bf-row bf-lands">
                {meSplit.lands.map((c) => {
                  const acts = actsFor(c.id);
                  return (
                    <CardTile
                      key={c.id}
                      card={c}
                      variant="land"
                      playable={acts.length > 0}
                      actionCount={acts.length}
                      selected={chooserId === c.id}
                      onClick={() => handleCardClick(c)}
                      onHover={setHoveredCard}
                    />
                  );
                })}
              </div>
            </div>

            {renderSeatHud(me, true)}

            {/* Fanned Interactive Hand */}
            <div className="hand-tray">
              {myHand.map((c, idx) => {
                const acts = actsFor(c.id);
                const mid = (myHand.length - 1) / 2;
                const offset = idx - mid;
                const angle = Math.max(-14, Math.min(14, offset * 2.6));
                const lift = Math.abs(offset) * 3.5;
                return (
                  <CardTile
                    key={c.id}
                    card={c}
                    variant="hand"
                    playable={acts.length > 0}
                    actionCount={acts.length}
                    selected={chooserId === c.id}
                    onClick={() => handleCardClick(c)}
                    onHover={setHoveredCard}
                    style={
                      {
                        '--fan-rot': `${angle}deg`,
                        '--fan-y': `${lift}px`,
                        zIndex: idx + 1,
                      } as React.CSSProperties
                    }
                  />
                );
              })}
            </div>
          </section>

          {/* Floating Live Stack Overlay */}
          {view.stack.length > 0 && (
            <div className="stack-overlay" aria-label={t(p.lang, 'stack')}>
              <div className="stack-header">
                <span>{t(p.lang, 'stack')}</span>
                <span className="stack-count">{view.stack.length}</span>
              </div>
              <div className="stack-items">
                {[...view.stack].reverse().map((item, idx) => {
                  const flatTargets = item.targets.flat();
                  return (
                    <div key={idx} className={`stack-card-row ${idx === 0 ? 'is-top' : ''}`}>
                      <CardTile card={item.source} variant="stack" onHover={setHoveredCard} />
                      <div className="stack-card-info">
                        <div className="stack-card-kind">
                          {item.isSpell ? t(p.lang, 'spell') : t(p.lang, 'ability')} ·{' '}
                          {item.controller === me.id ? t(p.lang, 'you') : t(p.lang, 'opponent')}
                        </div>
                        <div className="stack-card-name">{item.source.name}</div>
                        {flatTargets.length > 0 && (
                          <div className="stack-card-targets">
                            → {flatTargets.map((tg) => targetName(tg, names, p.lang, human)).join(', ')}
                          </div>
                        )}
                      </div>
                    </div>
                  );
                })}
              </div>
            </div>
          )}

          {/* Multi-Action Popover */}
          {chooserId !== null && chooserActions.length > 1 && (
            <div className="action-popover-backdrop" onClick={() => setChooserId(null)}>
              <div className="action-popover" onClick={(e) => e.stopPropagation()}>
                <div className="popover-head">
                  <span>
                    {t(p.lang, 'chooseAction')} · <strong>{chooserName}</strong>
                  </span>
                  <button type="button" className="icon-btn" onClick={() => setChooserId(null)}>
                    ✕
                  </button>
                </div>
                <div className="popover-list">
                  {chooserActions.map((a, i) => (
                    <button
                      key={i}
                      type="button"
                      className="popover-item"
                      onClick={() => {
                        setChooserId(null);
                        p.act(a);
                      }}
                    >
                      {describe(a, names, p.lang, human)}
                    </button>
                  ))}
                </div>
              </div>
            </div>
          )}

          {/* Card Zoom Preview */}
          <CardZoomPreview card={hoveredCard} lang={p.lang} human={human} />
        </main>

        {/* Bottom Action Bar */}
        <footer className="prompt-bar">
          {over ? (
            <div className="game-over-bar">
              <div className={`over-title ${over.includes(me.id) ? 'is-win' : 'is-loss'}`}>
                {over.includes(me.id) ? `✦ ${t(p.lang, 'victory')}` : t(p.lang, 'defeat')}
              </div>
              <div className="over-actions">
                <button type="button" className="btn-gold" onClick={p.rematchSameSeed}>
                  {t(p.lang, 'rematch')}
                </button>
                <button type="button" className="btn-surface" onClick={p.rematchNewSeed}>
                  {t(p.lang, 'newSeedRematch')}
                </button>
                <button type="button" className="btn-ghost" onClick={p.back}>
                  {t(p.lang, 'backToLobby')}
                </button>
              </div>
            </div>
          ) : (
            <Prompt
              key={JSON.stringify(view.pending) + view.turn + view.step}
              view={view}
              names={names}
              lang={p.lang}
              human={human}
              disabledShortcuts={zoneModal !== null || chooserId !== null}
              act={p.act}
              auto={p.auto}
            />
          )}
          {p.error && <div className="err-inline">{p.error}</div>}
        </footer>
      </div>

      {/* Collapsible Live Engine Inspector Drawer */}
      {inspectorOpen && (
        <Inspector view={view} log={log} lang={p.lang} onClose={() => setInspectorOpen(false)} />
      )}

      {/* Graveyard / Exile Zone Modal */}
      {zoneModal && (
        <div className="modal-backdrop" onClick={() => setZoneModal(null)}>
          <div className="zone-modal" onClick={(e) => e.stopPropagation()}>
            <div className="modal-head">
              <h3>{zoneModal.title}</h3>
              <button type="button" className="icon-btn" onClick={() => setZoneModal(null)}>
                ✕
              </button>
            </div>
            <div className="modal-body">
              {zoneModal.cards.length === 0 ? (
                <div className="modal-empty">{t(p.lang, 'emptyZone')}</div>
              ) : (
                <div className="modal-grid">
                  {zoneModal.cards.map((c) => (
                    <CardTile key={c.id} card={c} variant="modal" onHover={setHoveredCard} />
                  ))}
                </div>
              )}
            </div>
          </div>
        </div>
      )}
    </div>
  );
}
