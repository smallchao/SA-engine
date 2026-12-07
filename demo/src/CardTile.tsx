import { useEffect, useState } from 'react';
import { t } from './i18n';
import { cardTone, formatCounter, formatKeyword, scryfallArtUrl } from './labels';
import type { CardView, Lang } from './types';

interface CardTileProps {
  card: CardView;
  variant?: 'battlefield' | 'land' | 'hand' | 'stack' | 'modal';
  playable?: boolean;
  actionCount?: number;
  selected?: boolean;
  onClick?: () => void;
  onHover?: (card: CardView | null) => void;
  style?: React.CSSProperties;
}

export function CardTile({
  card,
  variant = 'battlefield',
  playable = false,
  actionCount = 0,
  selected = false,
  onClick,
  onHover,
  style,
}: CardTileProps) {
  const displayName = card.faceDown ? (card.realName ?? 'Face-down') : card.name;
  const tone = cardTone(displayName);
  const [artState, setArtState] = useState<'loading' | 'loaded' | 'failed'>(card.faceDown ? 'failed' : 'loading');

  useEffect(() => {
    setArtState(card.faceDown ? 'failed' : 'loading');
  }, [displayName, card.faceDown]);

  const cls = [
    'card-tile',
    `card-${variant}`,
    `tone-${tone}`,
    card.tapped ? 'is-tapped' : '',
    playable ? 'is-playable' : '',
    selected ? 'is-selected' : '',
    artState === 'loaded' ? 'has-art' : '',
  ]
    .filter(Boolean)
    .join(' ');

  const kwList = (card.keywords ?? []).slice(0, 2).map(formatKeyword);
  const counters = (card.counters ?? []).filter(([, n]) => n > 0);

  return (
    <div
      className={cls}
      style={style}
      onClick={onClick}
      onMouseEnter={() => onHover?.(card)}
      onMouseLeave={() => onHover?.(null)}
      role={playable ? 'button' : undefined}
      tabIndex={playable ? 0 : undefined}
      onKeyDown={
        playable && onClick
          ? (e) => {
              if (e.key === 'Enter' || e.key === ' ') {
                e.preventDefault();
                onClick();
              }
            }
          : undefined
      }
      aria-label={displayName}
    >
      <div className="card-frame">
        {!card.faceDown && artState !== 'failed' && (
          <img
            className={`card-art ${artState === 'loaded' ? 'is-visible' : ''}`}
            src={scryfallArtUrl(displayName)}
            alt={displayName}
            loading="lazy"
            decoding="async"
            onLoad={() => setArtState('loaded')}
            onError={() => setArtState('failed')}
          />
        )}

        <div className="card-fallback">
          <div className="card-header">
            <span className="card-name">{displayName}</span>
          </div>
          <div className="card-artbox">
            <span className={`card-crest pip-${tone}`}>{tone === 'gold' ? '✦' : tone}</span>
          </div>
          {kwList.length > 0 && (
            <div className="card-kw-row">
              {kwList.map((k, i) => (
                <span key={i} className="kw-pill">{k}</span>
              ))}
            </div>
          )}
        </div>

        {/* Always-legible name strip when art is shown on compact land/stack tiles */}
        {artState === 'loaded' && variant === 'land' && (
          <div className="card-art-caption">{displayName}</div>
        )}

        {actionCount > 1 && <span className="card-actions-badge">{actionCount}</span>}

        {counters.length > 0 && (
          <div className="card-counters">
            {counters.map(([k, n], i) => (
              <span key={i} className="counter-badge">{formatCounter(k, n)}</span>
            ))}
          </div>
        )}

        {card.power !== null && card.toughness !== null && (
          <div className={`card-pt ${card.damage > 0 ? 'has-damage' : ''}`}>
            <span>{card.power}/{card.toughness}</span>
            {card.damage > 0 && <span className="pt-dmg">−{card.damage}</span>}
          </div>
        )}
      </div>
    </div>
  );
}

export function CardZoomPreview({ card, lang, human }: { card: CardView | null; lang: Lang; human: number }) {
  const displayName = card ? (card.faceDown ? (card.realName ?? 'Face-down') : card.name) : '';
  const [artState, setArtState] = useState<'loading' | 'loaded' | 'failed'>('loading');

  useEffect(() => {
    if (!card || card.faceDown) {
      setArtState('failed');
    } else {
      setArtState('loading');
    }
  }, [displayName, card?.faceDown]);

  if (!card) return null;
  const tone = cardTone(displayName);
  const keywords = (card.keywords ?? []).map(formatKeyword);
  const counters = (card.counters ?? []).filter(([, n]) => n > 0);

  return (
    <div className="zoom-preview" aria-hidden="true">
      <div className={`zoom-card tone-${tone} ${artState === 'loaded' ? 'has-art' : ''}`}>
        {!card.faceDown && artState !== 'failed' && (
          <img
            className={`zoom-art ${artState === 'loaded' ? 'is-visible' : ''}`}
            src={scryfallArtUrl(displayName)}
            alt={displayName}
            onLoad={() => setArtState('loaded')}
            onError={() => setArtState('failed')}
          />
        )}
        <div className="zoom-fallback">
          <div className="zoom-fallback-head">
            <span>{displayName}</span>
            <span className={`mana-pip pip-${tone}`}>{tone === 'gold' ? '✦' : tone}</span>
          </div>
          <div className="zoom-fallback-art">
            <span className={`zoom-crest pip-${tone}`}>{tone === 'gold' ? '✦' : tone}</span>
          </div>
          {card.power !== null && card.toughness !== null && (
            <div className="zoom-fallback-pt">
              {card.power}/{card.toughness}
            </div>
          )}
        </div>
      </div>

      <div className="zoom-meta">
        <div className="zoom-title">{displayName}</div>
        <div className="zoom-tags">
          {card.power !== null && card.toughness !== null && (
            <span className="zoom-tag tag-gold">
              {card.power}/{card.toughness}
              {card.damage > 0 ? ` (−${card.damage} ${t(lang, 'damage')})` : ''}
            </span>
          )}
          {card.tapped && <span className="zoom-tag">{t(lang, 'tapped')}</span>}
          {card.token && <span className="zoom-tag">{t(lang, 'token')}</span>}
          <span className="zoom-tag">
            {t(lang, 'controller')}: {card.controller === human ? t(lang, 'you') : t(lang, 'opponent')}
          </span>
        </div>
        {keywords.length > 0 && (
          <div className="zoom-tags">
            {keywords.map((k, i) => (
              <span key={i} className="zoom-tag tag-kw">{k}</span>
            ))}
          </div>
        )}
        {counters.length > 0 && (
          <div className="zoom-tags">
            {counters.map(([k, n], i) => (
              <span key={i} className="zoom-tag tag-counter">{formatCounter(k, n)}</span>
            ))}
          </div>
        )}
      </div>
    </div>
  );
}
