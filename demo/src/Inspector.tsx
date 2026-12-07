import { useState } from 'react';
import { t } from './i18n';
import type { GameView, Lang } from './types';

interface InspectorProps {
  view: GameView;
  log: string[];
  lang: Lang;
  onClose: () => void;
}

type TabId = 'decision' | 'events' | 'seat';

export function Inspector({ view, log, lang, onClose }: InspectorProps) {
  const [tab, setTab] = useState<TabId>('decision');

  return (
    <aside className="inspector" aria-label={t(lang, 'inspector')}>
      <div className="inspector-head">
        <div className="inspector-tabs" role="tablist">
          <button
            role="tab"
            aria-selected={tab === 'decision'}
            className={`insp-tab ${tab === 'decision' ? 'is-active' : ''}`}
            onClick={() => setTab('decision')}
          >
            {t(lang, 'tabDecision')}
            <span className="insp-badge">{view.legalActions.length}</span>
          </button>
          <button
            role="tab"
            aria-selected={tab === 'events'}
            className={`insp-tab ${tab === 'events' ? 'is-active' : ''}`}
            onClick={() => setTab('events')}
          >
            {t(lang, 'tabEvents')}
            <span className="insp-badge">{log.length}</span>
          </button>
          <button
            role="tab"
            aria-selected={tab === 'seat'}
            className={`insp-tab ${tab === 'seat' ? 'is-active' : ''}`}
            onClick={() => setTab('seat')}
          >
            {t(lang, 'tabSeatView')}
          </button>
        </div>
        <button className="icon-btn" onClick={onClose} title={`${t(lang, 'close')} (I)`}>
          ✕
        </button>
      </div>

      <div className="inspector-subbar">
        <span className="mono-chip">pending: {view.pending.kind}</span>
        <span className="mono-chip">viewer: seat {view.viewer}</span>
      </div>

      <div className="inspector-body">
        {tab === 'decision' && (
          <pre className="json-pre">
            {JSON.stringify({ pending: view.pending, legalActions: view.legalActions }, null, 2)}
          </pre>
        )}

        {tab === 'events' && (
          <div className="events-list">
            {log.length === 0 ? (
              <div className="events-empty">{t(lang, 'noEvents')}</div>
            ) : (
              log
                .map((entry, idx) => ({ idx: idx + 1, entry }))
                .reverse()
                .map(({ idx, entry }) => (
                  <div key={idx} className="event-row">
                    <span className="event-idx">#{idx}</span>
                    <span className="event-text">{entry}</span>
                  </div>
                ))
            )}
          </div>
        )}

        {tab === 'seat' && (
          <pre className="json-pre">{JSON.stringify(view, null, 2)}</pre>
        )}
      </div>

      <div className="inspector-foot">{t(lang, 'inspectorNote')}</div>
    </aside>
  );
}
