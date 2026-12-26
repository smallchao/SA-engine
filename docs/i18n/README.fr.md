<p align="center">
  <img src="../assets/banner.svg" alt="SA-engine" width="900" />
</p>

<p align="center">
  <strong>Un moteur autonome des Règles Complètes de Magic: The Gathering en Rust — livré avec plus de 34 700 scripts de cartes MIT en salle blanche. Uniquement les règles : ni IA, ni interface.</strong>
</p>

<p align="center">
  <img src="https://img.shields.io/badge/license-MIT-c99a3e?style=for-the-badge" alt="Licence : MIT" />
  <img src="https://img.shields.io/badge/rust-stable-1d2532?style=for-the-badge&logo=rust" alt="Rust stable" />
  <img src="https://img.shields.io/badge/cards-34%2C700%2B%20MIT-2e5a44?style=for-the-badge" alt="34 700+ cartes MIT" />
  <img src="https://img.shields.io/badge/pauper-98.2%25-3b6e52?style=for-the-badge" alt="Pauper 98,2 %" />
  <img src="https://img.shields.io/badge/games-deterministic-46536a?style=for-the-badge" alt="Déterministe" />
  <img src="https://img.shields.io/badge/wasm-ready-654ff0?style=for-the-badge&logo=webassembly&logoColor=white" alt="Prêt pour WebAssembly" />
</p>

<p align="center">
  <a href="../../README.md">English</a> ·
  <a href="../../README.zh-CN.md">简体中文</a> ·
  <a href="README.ja.md">日本語</a> ·
  <a href="README.ko.md">한국어</a> ·
  <a href="README.de.md">Deutsch</a> ·
  <strong>Français</strong> ·
  <a href="README.es.md">Español</a>
</p>

<p align="center">
  <a href="#démarrage-rapide">Démarrage rapide</a> ·
  <a href="#couverture-et-règles-complètes">Couverture et CR</a> ·
  <a href="#performances">Performances</a> ·
  <a href="#intégration-et-protocole">Intégration et protocole</a> ·
  <a href="#architecture">Architecture</a> ·
  <a href="#faq">FAQ</a>
</p>

---

**SA-engine** implémente les *Règles Complètes de Magic: The Gathering* sous la forme d'une machine à états pure et déterministe en Rust. Fournissez-lui des scripts de cartes et des actions de joueurs ; il fait progresser la partie et renvoie la prochaine `Decision` typée ainsi qu'un flux ordonné d'`Event`s. Il ne contient aucune IA, aucun moteur de rendu ni aucun code réseau — il peut donc alimenter tout aussi facilement une table navigateur React/WebAssembly, un client natif bureau/mobile, un serveur multijoueur faisant autorité, un banc de tests de règles ou une boucle d'apprentissage par renforcement / recherche MCTS.

Prêt à l'emploi, le dépôt inclut **34 778 scripts de cartes écrits en salle blanche et 916 scripts de jetons/donjons** dans `cards/`, sous licence **MIT** aux côtés du moteur lui-même. Clonez et lancez une partie complète en une seule commande.

## Pourquoi SA-engine

La plupart des moteurs Magic se sont développés en couplage étroit avec leur interface et leur IA. Le code des règles finit par bloquer sur des threads d'entrée, des états à moitié résolus fuient à l'écran, et « ce que ce joueur peut faire maintenant » se retrouve réimplémenté à trois endroits qui dérivent lentement. SA-engine prend le problème à l'envers :

- **Machine à états pure, jamais bloquante** : attendre un joueur est une valeur typée (`Decision`), jamais un thread suspendu.
- **Suspension reprenable en cours d'événement (`suspend.rs`)** : les effets de remplacement et déplacements groupés simultanés nécessitant des choix de joueurs en pleine résolution se mettent proprement en pause et reprennent de manière déterministe sans exposer d'état partiel.
- **Source unique des actions légales** : `legal_actions()` est la seule autorité ; les interfaces et les IA ne devinent jamais les règles.
- **Validation faisant autorité** : chaque `Action` soumise est validée par le moteur, jamais acceptée aveuglément de l'appelant.
- **Clonage en quelques microsecondes et rejeu exact** : l'état en copie sur écriture (`Arc`) clone une partie `Game` complète en **4.84 µs** pour la recherche arborescente, l'anticipation, l'annulation ou le jeu réseau en lockstep.
- **Modèle de connaissance par siège** : `view_for(seat)` masque strictement les mains adverses, les cartes non vues de la bibliothèque et les permanents face cachée.

## Couverture et Règles Complètes

### Couverture par format (bibliothèque de cartes MIT incluse)

Mesurée directement par rapport aux légalités de formats MTGJSON (`34,778 / 34,778` scripts inclus dans le périmètre compilent proprement avec **0 erreur**) :

| Format | Cartes MIT jouables | Pool légal | Couverture |
|---|---:|---:|---:|
| **Pauper** | 10,697 | 10,727 | **99.7%** |
| **Modern** | 22,194 | 22,262 | **99.7%** |
| **Legacy** | 31,229 | 31,463 | **99.3%** |
| **Vintage** | 31,298 | 31,532 | **99.3%** |
| **Commander** | 31,344 | 31,620 | **99.1%** |
| **Pioneer** | 14,591 | 14,628 | **99.7%** |
| **Standard** | 4,684 | 4,701 | **99.6%** |
| **Brawl** | 15,362 | 15,500 | **99.1%** |

### Matrice des Règles Complètes

| Domaine CR | Points forts de l'implémentation |
|---|---|
| **Structure du tour et priorité (500–514, 117)** | Toutes les étapes et phases, tours supplémentaires, étapes sautées, passage de priorité APNAP, limite de main en étape de nettoyage et boucles d'actions basées sur un état (SBA) |
| **Pile et lancement de sorts (601–608)** | Séquence 601.2 complète (modes, cibles, répartitions, variable X, réductions/augmentations de coût, convocation/fouille/improvisation, annulation propre en cas de retour arrière) |
| **Couches d'effets continus (613)** | Couches 1–7d, horodatages, résolution des dépendances, capacités définissant des caractéristiques (CDA) dans toutes les zones, interactions face cachée/copie/mutation |
| **Remplacement et prévention (614–616)** | Ordonnancement 616 par le joueur affecté, auto-remplacement, choix d'arrivée sur le champ de bataille (ETB) via suspension en cours d'événement (`suspend.rs`), redirection de blessures |
| **Capacités déclenchées et LKI (603, 608.2h)** | Clauses « intervening-if », déclencheurs différés et réflexifs, empilement APNAP, dernières informations connues (LKI) complètes à travers changements de zone et détachements |
| **Combat et blessures (506–511)** | Ordre de plusieurs bloqueurs, excès de blessures piétinement/contact mortel, initiative/double initiative, incitation, obligations d'attaquer/bloquer |
| **Actions basées sur un état (704)** | Règle des légendes, blessures mortelles, endurance 0, loyauté des planeswalkers, sacrifice des sagas, détachement d'auras/équipements, nettoyage des jetons |
| **Formats et sous-systèmes (901–906)** | 1v1, Multijoueur chacun pour soi (FFA), Troll à deux têtes, Commander (taxe, partenariat, blessures de commandant), Brawl, Donjons et Initiative, Monarque, Anneau, Jour/Nuit, Planechase, Vanguard |

## Performances

<p align="center">
  <img src="../assets/benchmarks.svg" alt="SA-engine Benchmarks" width="900" />
</p>

Reproductible localement avec `cargo run --release --example perf -- cards/cardsfolder` :

| Métrique | Mesuré (1 cœur CPU, release) | Notes |
|---|---|---|
| `Game::clone()` (134 objets) | **4.84 µs** (~206,000 /s) | Adapté au MCTS / recherche anticipée |
| Débit de décisions | **16,755 decisions/sec** | 1,022,274 étapes en 61.0 s (~59.7 µs/étape) |
| Parties légales aléatoires complètes | **33 games/sec** | 2,000 parties complètes, déterministes au bit près |
| Parties légales aléatoires complètes, 24 threads | **~400 games/sec** | decks simples, `examples/bench.rs` |
| Compilation du pool complet de cartes | **5.27 s** (~6,600 cards/sec) | 34,778 / 34,778 cartes MIT incluses validées (100.0%) |

### Comparaison avec d’autres moteurs

<p align="center">
  <img src="../assets/engine-comparison.svg" alt="Magic rules engines compared: cards, speed, formats" width="900" />
</p>

SA-engine joue environ **400 parties aléatoires complètes par seconde** sur un processeur à 24 threads, mesure faite par [`examples/bench.rs`](../../crates/mtg-engine/examples/bench.rs) avec des decks simples : chaque décision passe par l’API publique, aucune étape sautée. Les autres vitesses sont des mesures de tiers que nous n’avons pas refaites. Les machines, les decks et le nombre de threads diffèrent : le tableau est donné à titre indicatif. Sources : [`engines.json`](../benchmarks/engines.json).

Pour reproduire la mesure, y compris avec plusieurs threads :

```bash
cargo run --release --example bench -- --threads 1,8,24
```

## Démarrage rapide

### Natif (Rust)

Prérequis : [Rust](https://rustup.rs/) (stable) et git.

```bash
git clone https://github.com/smallchao/SA-engine.git
cd SA-engine

# Play a full game between two simple players using the bundled MIT card library (cards/)
cargo run --example quickstart
```

### Navigateur (table interactive WebAssembly)

[`demo/`](../../demo) est une table interactive complète en React + WebAssembly incluant les illustrations Scryfall à la demande, une barre de phases en direct, un panneau de pile, une loupe au survol des cartes, un sélecteur de graine déterministe et un **Live Engine Inspector** repliable affichant en temps réel le JSON brut de `Decision`, `legal_actions()`, du flux `Event` et de `view_for(seat)` :

```bash
cd demo
npm install
npm run cards       # packs demo decks from ../cards/cardsfolder
npm run wasm        # builds ../wasm (requires: rustup target add wasm32-unknown-unknown)
npm run dev
```

## Intégration et protocole

<p align="center">
  <img src="../assets/decision-loop.svg" alt="The decision loop" width="900" />
</p>

### Intégration Rust

```rust
use std::sync::Arc;
use mtg_engine::db::CardLibrary;
use mtg_engine::{CardDb, Decision, Game, PlayerId, Zone};

let mut db = CardDb::from_dir("cards/cardsfolder");
let bolt = db.get("Lightning Bolt")?;              // fails immediately if unsupported

let mut g = Game::new(2, 42);                       // 2 players, deterministic seed 42
g.set_card_library(Arc::new(CardLibrary::new(db)));
g.create_card(PlayerId(0), bolt, Zone::Library);
// ...populate both libraries
g.start(PlayerId(0), 7);

while g.game_over.is_none() {
    let d = g.pending();                            // typed Decision
    let who = d.player().unwrap();
    let action = match d {
        Decision::Priority { player } => g.legal_actions(player)[0].clone(),
        _ => mtg_engine::scenario::default_answer(&g).unwrap().1,
    };
    let events = g.submit(who, action)?;            // ordered Vec<Event>
}
```

### Protocole JSON typé (`Decision` → `Action` → `Event[]`)

Tout ce qui franchit la frontière du moteur se sérialise proprement en JSON (FFI natif, WebSocket ou WebAssembly) :

```json
// 1. Engine asks via pending() / view_for(seat):
{ "kind": "priority", "player": 0 }

// 2. Caller picks from legal_actions(0) and calls submit():
{ "kind": "cast", "card": 14, "choices": { "targets": [[{ "player": 1 }]] } }

// 3. Engine returns ordered Event[]:
[
  { "kind": "spellCast", "player": 0, "card": 14, "targets": [[{ "player": 1 }]] },
  { "kind": "damage", "source": 14, "target": { "player": 1 }, "amount": 3 },
  { "kind": "lifeChanged", "player": 1, "delta": -3, "life": 17 }
]
```

### Pont WebAssembly (~150 lignes, sans `wasm-bindgen`)

```ts
await initEngine('./');
engine.load(cardsText);
const { state } = engine.newGame([redDeck, greenDeck], 42);
const next = engine.act({ kind: 'pass' });
```

### Python

Liaison native pour les agents et la recherche. Décisions, actions et événements sont de simples dictionnaires, de la même forme que le protocole JSON ; des parties entières peuvent tourner sur des threads natifs, GIL libéré.

```bash
pip install ./python        # needs Rust
```

```python
import random, sa_engine

lib = sa_engine.CardLibrary("cards/cardsfolder")
red = ["Mountain"] * 17 + ["Lightning Bolt"] * 4 + ["Raging Goblin"] * 9 + ["Hill Giant"] * 10

game = sa_engine.Game(lib, [red, red], seed=42)
while not game.is_over:
    actions = game.legal_actions()
    game.submit(random.choice(actions) if actions else game.default_action())

branch = game.clone()                                            # a search node
results = sa_engine.random_games(lib, [red, red], 1000, threads=8)
```

API, exemples et tests : [`python/`](../../python/).

### Exemple de script de carte en salle blanche (`cards/cardsfolder/l/lightning_bolt.txt`)

```ini
Name:Lightning Bolt
ManaCost:R
Types:Instant
A:SP$ DealDamage | ValidTgts$ Any | NumDmg$ 3 | SpellDescription$ Lightning Bolt deals 3 damage to any target.
Oracle:Lightning Bolt deals 3 damage to any target.
```

### Les 12 types de Decision

| Decision | Réponse attendue |
|---|---|
| `Priority` | une action de `legal_actions()` : passer, jouer un terrain, lancer, activer |
| `DeclareAttackers` / `DeclareBlockers` | paires attaquant → défenseur / paires bloqueur → attaquant |
| `PickCards` / `PickTargets` / `PickOptions` | cartes / cibles / indices d'options choisis dans `min..=max` |
| `PickNumber` | un entier (X, points de vie à payer, …) |
| `Arrange` | cartes réparties en piles (regard, surveiller, ordre du dessus de la bibliothèque) |
| `Allocate` | quantités par cible (blessures de combat, blessures réparties, marqueurs) |
| `NameCard` | un nom de carte |
| `Mulligan` | garder (avec cartes à mettre en dessous) ou mulligan |
| `GameOver` | rien ; la partie est terminée |

Voir [`crates/mtg-engine/examples/quickstart.rs`](../../crates/mtg-engine/examples/quickstart.rs) pour un programme complet exécutable.

## Architecture

<p align="center">
  <img src="../assets/architecture.svg" alt="SA-engine architecture" width="900" />
</p>

### Crates du workspace

| Crate | Description |
|---|---|
| `mtg-engine` | Moteur de règles : compilateur de cartes, machine à états pure, modèle de connaissance, scénarios |
| `mtg-meter` | Cartes ordonnées déterministes et compteurs de travail pour la détection de régressions de performance |
| `sa-engine-wasm` | Pont C-ABI JSON minimal d'environ 150 lignes pour les cibles WebAssembly |

Flux de dépendances : `mtg-meter ← mtg-engine ← votre code / sa-engine-wasm`

### Carte des modules (`crates/mtg-engine/src`)

Chaque domaine de règles est séparé en une moitié compilation sous `card/` (script texte → `CardDef` typée) et une moitié règles à la racine du crate (exécution sur `Game`) :

| Domaine | Compilation | Règles |
|---|---|---|
| État de partie, boucle principale, pipeline d'événements, SBA | | `state` `engine` `pipeline` `events` `sba` |
| Suspension en cours d'événement et reprise par rejeu | | `suspend` `simul` `loops` |
| Décisions, modèle de connaissance, vues par siège | | `decision` `interact` `knowledge` `view` |
| Ordonnancement : APNAP, horodatages, dépendances de couches, 616 | | `order` |
| Lancement, coûts, modificateurs de coût, mana | `card::cost` `card::activated` | `casting` `mana` |
| Filtres et cibles | `card::filter` `card::slot` | `filter` |
| Effets et résolution | `card::ability` `card::effects` | `resolve` `effects` |
| Capacités statiques et couches (613) | `card::statics` | `statics` |
| Capacités déclenchées et effets de remplacement | `card::trigger` `card::replacement` | `triggers` `replacement` |
| Combat et assignation des blessures | | `combat` `allocate` |
| Mots-clés (702) et Formats (901–906) | `card::keyword` `card::seat` | `keywords` `seat` |

### Structure du projet

```
SA-engine/
├── crates/
│   ├── mtg-engine/
│   │   ├── src/            # engine (card/ = compile layer, root = rules layer)
│   │   ├── src/bin/        # card-coverage, card-index, scenario-run
│   │   ├── examples/       # quickstart, fuzz, bench, perf, loadcheck
│   │   ├── tests/          # pure unit tests (MIT)
│   │   └── data/           # type lists used by the compiler
│   └── mtg-meter/          # deterministic maps & work counters
├── cards/                  # 34,778 clean-room card scripts & 916 tokens (MIT)
├── wasm/                   # WebAssembly JSON bridge
├── python/                 # Liaison Python (PyO3), exemples et tests
├── demo/                   # React + WASM interactive browser table & inspector
└── docs/
    ├── assets/             # SVG diagrams
    ├── i18n/               # full-parity multilingual READMEs (JA, KO, DE, FR, ES)
    └── 开发者/引擎/          # design notes, scenario format, rule specs
```

## Propulsé par SA-engine

SA-engine est éprouvé en production comme moteur de règles central de **Solo Arcanum**, un simulateur Magic: The Gathering multiplateforme (Windows, macOS, Linux, Android) prenant en charge l'IA hors ligne, les modes solo RPG/roguelike, Draft/Scellé et le multijoueur en ligne.

## Développement

```bash
cargo build --all-targets
cargo test
cargo run --release --bin card-coverage -- cards/cardsfolder            # full card-pool coverage
cargo run --release --example fuzz -- cards/cardsfolder 100             # 100 random games, invariants checked
cargo run --release --example perf -- cards/cardsfolder                 # clone & throughput benchmarks
```

Les commentaires du code et les notes de conception sont rédigés en chinois. Les issues et pull requests sont les bienvenues dans toutes les langues.

## FAQ

**SA-engine est-il affilié à Forge ?**  
Non. SA-engine a été écrit indépendamment en Rust à partir de zéro. Sa syntaxe de scripts de cartes adopte des conventions familières de l'écosystème des simulateurs Magic, tandis que tous les scripts inclus dans `cards/` ont été rédigés indépendamment dans le cadre d'un vaste processus en salle blanche à partir du texte Oracle officiel et des Règles Complètes, et sont publiés sous licence MIT.

**Est-ce un produit officiel de Wizards of the Coast ?**  
Non. SA-engine est un Contenu de Fan non officiel autorisé par la Politique relative au Contenu de Fan. Non approuvé ni soutenu par Wizards. Certaines parties du matériel utilisé sont la propriété de Wizards of the Coast. ©Wizards of the Coast LLC. Ce dépôt ne contient aucune image de carte ni aucun actif client propriétaire.

## Références

- [Magic: The Gathering Comprehensive Rules](https://magic.wizards.com/en/rules) : la spécification implémentée par ce moteur.

## Licence

Licence [MIT](../../LICENSE), couvrant à la fois le code source du moteur et les scripts de cartes en salle blanche inclus (`cards/`). Voir [NOTICE](../../NOTICE).
