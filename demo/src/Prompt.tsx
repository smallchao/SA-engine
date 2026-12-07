import { useEffect, useState } from 'react';
import { t } from './i18n';
import { describe, targetName } from './labels';
import type { Action, GameView, Lang, Target } from './types';

interface PromptProps {
  view: GameView;
  names: Map<number, string>;
  lang: Lang;
  human: number;
  disabledShortcuts?: boolean;
  act(a: Action): void;
  auto(): void;
}

export function Prompt({ view, names, lang, human, disabledShortcuts = false, act, auto }: PromptProps) {
  const d = view.pending;
  const n = (id: number) => names.get(id) ?? `#${id}`;
  const [sel, setSel] = useState<number[]>([]);
  const [blocks, setBlocks] = useState<Record<number, number>>({});

  const toggle = (i: number, max: number) =>
    setSel((s) => (s.includes(i) ? s.filter((x) => x !== i) : s.length < max ? [...s, i] : s));

  // Space shortcut for primary Pass / Confirm action
  useEffect(() => {
    if (disabledShortcuts) return;
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.code !== 'Space' || e.repeat) return;
      const tag = (e.target as HTMLElement | null)?.tagName;
      if (tag === 'INPUT' || tag === 'TEXTAREA' || tag === 'SELECT' || tag === 'BUTTON') return;

      if (d.kind === 'priority') {
        const pass = view.legalActions.find((a) => a.kind === 'pass');
        if (pass) {
          e.preventDefault();
          act(pass);
        }
      } else if (d.kind === 'mulligan') {
        const bottom = d.bottom ?? 0;
        if (sel.length === bottom) {
          e.preventDefault();
          act({ kind: 'mulligan', keep: true, bottom: sel });
        }
      } else if (d.kind === 'declareAttackers') {
        const target = d.defenders?.[0] as Target;
        if (target) {
          e.preventDefault();
          act({ kind: 'declareAttackers', attackers: sel.map((id) => [id, target]) });
        }
      } else if (d.kind === 'declareBlockers') {
        e.preventDefault();
        act({
          kind: 'declareBlockers',
          blocks: Object.entries(blocks)
            .filter(([, a]) => a)
            .map(([b, a]) => [Number(b), a]),
        });
      } else if (d.kind === 'pickCards' || d.kind === 'pickTargets' || d.kind === 'pickOptions') {
        const min = d.min ?? 0;
        const opts = (d.options ?? []) as unknown[];
        if (sel.length >= min) {
          e.preventDefault();
          const chosen = sel.map((i) => opts[i]);
          if (d.kind === 'pickCards') act({ kind: 'pickCards', cards: chosen });
          else if (d.kind === 'pickTargets') act({ kind: 'pickTargets', targets: chosen });
          else act({ kind: 'pickOptions', picks: sel });
        }
      } else if (d.kind === 'pickNumber') {
        e.preventDefault();
        act({ kind: 'pickNumber', n: sel[0] ?? d.min ?? 0 });
      }
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [disabledShortcuts, d, view.legalActions, sel, blocks, act]);

  switch (d.kind) {
    case 'priority': {
      const rest = view.legalActions.filter((a) => a.kind === 'pass' || !(a.card ?? a.source));
      return (
        <div className="prompt">
          <span className="prompt-msg">{t(lang, 'priorityHint')}</span>
          <div className="prompt-actions">
            {rest.map((a, i) => (
              <button key={i} className={a.kind === 'pass' ? 'btn-gold' : 'btn-surface'} onClick={() => act(a)}>
                {describe(a, names, lang, human)}
                {a.kind === 'pass' && <kbd className="kbd">{t(lang, 'spaceHint')}</kbd>}
              </button>
            ))}
          </div>
        </div>
      );
    }

    case 'mulligan': {
      const bottom = d.bottom ?? 0;
      return (
        <div className="prompt">
          <span className="prompt-msg">
            {bottom > 0 ? t(lang, 'keepBottom', { n: bottom }) : t(lang, 'keepPrompt')}
          </span>
          {bottom > 0 && (
            <div className="prompt-chips">
              {(d.hand ?? []).map((id) => (
                <button
                  key={id}
                  className={`chip-btn ${sel.includes(id) ? 'is-on' : ''}`}
                  onClick={() => toggle(id, bottom)}
                >
                  {n(id)}
                </button>
              ))}
            </div>
          )}
          <div className="prompt-actions">
            <button
              className="btn-gold"
              disabled={sel.length !== bottom}
              onClick={() => act({ kind: 'mulligan', keep: true, bottom: sel })}
            >
              {t(lang, 'keep')}
              {sel.length === bottom && <kbd className="kbd">{t(lang, 'spaceHint')}</kbd>}
            </button>
            <button className="btn-surface" onClick={() => act({ kind: 'mulligan', keep: false, bottom: [] })}>
              {t(lang, 'mulligan')}
            </button>
          </div>
        </div>
      );
    }

    case 'declareAttackers': {
      const target = d.defenders?.[0] as Target;
      const candidates = d.candidates ?? [];
      return (
        <div className="prompt">
          <span className="prompt-msg">{t(lang, 'chooseAttackers')}</span>
          <div className="prompt-chips">
            {candidates.map((id) => (
              <button
                key={id}
                className={`chip-btn ${sel.includes(id) ? 'is-on' : ''}`}
                onClick={() => toggle(id, candidates.length)}
              >
                {n(id)}
              </button>
            ))}
          </div>
          <div className="prompt-actions">
            {candidates.length > 0 && sel.length < candidates.length && (
              <button className="btn-surface" onClick={() => setSel([...candidates])}>
                {t(lang, 'attackAll')}
              </button>
            )}
            {sel.length > 0 && (
              <button className="btn-ghost" onClick={() => setSel([])}>
                {t(lang, 'clear')}
              </button>
            )}
            <button
              className="btn-gold"
              onClick={() => act({ kind: 'declareAttackers', attackers: sel.map((id) => [id, target]) })}
            >
              {sel.length ? t(lang, 'attackWith', { n: sel.length }) : t(lang, 'noAttack')}
              <kbd className="kbd">{t(lang, 'spaceHint')}</kbd>
            </button>
          </div>
        </div>
      );
    }

    case 'declareBlockers': {
      const candidates = d.candidates ?? [];
      const attackers = d.attackers ?? [];
      return (
        <div className="prompt">
          <span className="prompt-msg">{t(lang, 'chooseBlockers')}</span>
          <div className="prompt-chips">
            {candidates.map((id) => (
              <label key={id} className="blocker-row">
                <span className="blocker-name">{n(id)}</span>
                <span className="blocker-verb">{t(lang, 'blocks')}</span>
                <select
                  value={blocks[id] ?? ''}
                  onChange={(e) => setBlocks({ ...blocks, [id]: Number(e.target.value) })}
                >
                  <option value="">{t(lang, 'nothing')}</option>
                  {attackers.map((a) => (
                    <option key={a} value={a}>
                      {n(a)}
                    </option>
                  ))}
                </select>
              </label>
            ))}
          </div>
          <div className="prompt-actions">
            <button
              className="btn-gold"
              onClick={() =>
                act({
                  kind: 'declareBlockers',
                  blocks: Object.entries(blocks)
                    .filter(([, a]) => a)
                    .map(([b, a]) => [Number(b), a]),
                })
              }
            >
              {t(lang, 'confirmBlocks')}
              <kbd className="kbd">{t(lang, 'spaceHint')}</kbd>
            </button>
          </div>
        </div>
      );
    }

    case 'pickCards':
    case 'pickTargets':
    case 'pickOptions': {
      const opts = (d.options ?? []) as unknown[];
      const label = (o: unknown): string => {
        if (d.kind === 'pickCards') return n(o as number);
        if (d.kind === 'pickTargets') return targetName(o as Target, names, lang, human);
        const op = o as { kind: string; value?: unknown };
        return op.value === undefined ? op.kind : `${op.kind} ${JSON.stringify(op.value)}`;
      };
      const [min, max] = [d.min ?? 0, d.max ?? 1];
      const range = min === max ? String(min) : `${min}–${max}`;
      const answer = (): Action => {
        const chosen = sel.map((i) => opts[i]);
        if (d.kind === 'pickCards') return { kind: 'pickCards', cards: chosen };
        if (d.kind === 'pickTargets') return { kind: 'pickTargets', targets: chosen };
        return { kind: 'pickOptions', picks: sel };
      };
      return (
        <div className="prompt">
          <span className="prompt-msg">
            {d.purpose ?? d.kind} — {t(lang, 'pickCount', { range })}:
          </span>
          <div className="prompt-chips">
            {opts.map((o, i) => (
              <button key={i} className={`chip-btn ${sel.includes(i) ? 'is-on' : ''}`} onClick={() => toggle(i, max)}>
                {label(o)}
              </button>
            ))}
          </div>
          <div className="prompt-actions">
            <button className="btn-gold" disabled={sel.length < min} onClick={() => act(answer())}>
              {t(lang, 'confirm')}
              {sel.length >= min && <kbd className="kbd">{t(lang, 'spaceHint')}</kbd>}
            </button>
          </div>
        </div>
      );
    }

    case 'pickNumber': {
      const num = sel[0] ?? d.min ?? 0;
      const setNum = (v: number) => setSel([v]);
      return (
        <div className="prompt">
          <span className="prompt-msg">
            {d.purpose ?? t(lang, 'chooseNumber')} ({d.min}–{d.max}):
          </span>
          <input
            type="number"
            className="num-input"
            min={d.min}
            max={d.max}
            value={num}
            onChange={(e) => setNum(Number(e.target.value))}
          />
          <div className="prompt-actions">
            <button className="btn-gold" onClick={() => act({ kind: 'pickNumber', n: num })}>
              {t(lang, 'confirm')}
              <kbd className="kbd">{t(lang, 'spaceHint')}</kbd>
            </button>
          </div>
        </div>
      );
    }

    default:
      return (
        <div className="prompt">
          <span className="prompt-msg">{t(lang, 'unsupportedPrompt', { kind: d.kind })}</span>
          <div className="prompt-actions">
            <button className="btn-gold" onClick={auto}>
              {t(lang, 'autoDecide')}
            </button>
          </div>
        </div>
      );
  }
}
