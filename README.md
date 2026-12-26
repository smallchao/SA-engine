<p align="center">
  <img src="docs/assets/banner.svg" alt="SA-engine" width="900" />
</p>

<p align="center">
  <strong>A standalone Magic: The Gathering Comprehensive Rules engine in Rust — shipping with 34,700+ clean-room MIT card scripts. Rules only: no AI, no UI.</strong>
</p>

<p align="center">
  <img src="https://img.shields.io/badge/license-MIT-c99a3e?style=for-the-badge" alt="License: MIT" />
  <img src="https://img.shields.io/badge/rust-stable-1d2532?style=for-the-badge&logo=rust" alt="Rust stable" />
  <img src="https://img.shields.io/badge/cards-34%2C700%2B%20MIT-2e5a44?style=for-the-badge" alt="34,700+ MIT cards" />
  <img src="https://img.shields.io/badge/pauper-98.2%25-3b6e52?style=for-the-badge" alt="Pauper 98.2%" />
  <img src="https://img.shields.io/badge/games-deterministic-46536a?style=for-the-badge" alt="Deterministic" />
  <img src="https://img.shields.io/badge/wasm-ready-654ff0?style=for-the-badge&logo=webassembly&logoColor=white" alt="WebAssembly ready" />
</p>

<p align="center">
  <strong>English</strong> ·
  <a href="README.zh-CN.md">简体中文</a> ·
  <a href="docs/i18n/README.ja.md">日本語</a> ·
  <a href="docs/i18n/README.ko.md">한국어</a> ·
  <a href="docs/i18n/README.de.md">Deutsch</a> ·
  <a href="docs/i18n/README.fr.md">Français</a> ·
  <a href="docs/i18n/README.es.md">Español</a>
</p>

<p align="center">
  <a href="#quick-start">Quick Start</a> ·
  <a href="#coverage--comprehensive-rules">Coverage & CR</a> ·
  <a href="#benchmarks">Benchmarks</a> ·
  <a href="#embedding--protocol">Embedding & Protocol</a> ·
  <a href="#architecture">Architecture</a> ·
  <a href="#faq">FAQ</a>
</p>

---

**SA-engine** implements the *Magic: The Gathering* Comprehensive Rules as a pure, deterministic state machine in Rust. Give it card scripts and player actions; it advances the game and returns the next typed `Decision` plus an ordered stream of `Event`s. There is no AI, no renderer, and no networking inside — so it powers a React/WebAssembly browser table, a native desktop/mobile client, an authoritative multiplayer server, a rules test harness, or a reinforcement-learning / MCTS search loop with equal ease.

Out of the box, the repository bundles **34,778 clean-room card scripts and 916 token/dungeon scripts** under `cards/`, licensed under **MIT** alongside the engine itself. Clone and run a full game in one command.

## Why SA-engine

Most Magic engines grew up tightly coupled to their UI and AI. Rules code ends up blocking on input threads, half-resolved states leak onto the screen, and "what may this player do now" gets re-implemented in three places that slowly drift apart. SA-engine starts from the other end:

- **Pure state machine, never blocks**: waiting for a player is a typed value (`Decision`), never a suspended thread.
- **Resumable mid-event suspension (`suspend.rs`)**: replacement effects and simultaneous batch moves that need player choices mid-resolution pause cleanly and resume deterministically without leaking partial state.
- **Single source of legal actions**: `legal_actions()` is the sole authority; UIs and AIs never guess rules.
- **Authoritative validation**: every submitted `Action` is validated by the engine, not trusted from the caller.
- **Microsecond cloning & exact replay**: copy-on-write state (`Arc`) clones an entire `Game` in **4.84 µs** for tree search, look-ahead, undo, or lockstep netplay.
- **Per-seat knowledge model**: `view_for(seat)` strictly masks opponents' hands, unseen library cards, and face-down permanents.

## Coverage & Comprehensive Rules

### Format Coverage (Bundled MIT Card Library)

Measured directly against MTGJSON format legalities (`34,778 / 34,778` in-scope bundled scripts compile cleanly with **0 errors**):

| Format | Playable MIT Cards | Legal Pool | Coverage |
|---|---:|---:|---:|
| **Pauper** | 10,697 | 10,727 | **99.7%** |
| **Modern** | 22,194 | 22,262 | **99.7%** |
| **Legacy** | 31,229 | 31,463 | **99.3%** |
| **Vintage** | 31,298 | 31,532 | **99.3%** |
| **Commander** | 31,344 | 31,620 | **99.1%** |
| **Pioneer** | 14,591 | 14,628 | **99.7%** |
| **Standard** | 4,684 | 4,701 | **99.6%** |
| **Brawl** | 15,362 | 15,500 | **99.1%** |

### Comprehensive Rules Matrix

| CR Domain | Implementation Highlights |
|---|---|
| **Turn Structure & Priority (500–514, 117)** | All steps & phases, extra turns, skipped steps, APNAP priority passing, cleanup hand-size & SBA loops |
| **Stack & Casting (601–608)** | Full 601.2 sequence (modes, targets, divisions, variable X, cost reductions/increases, convoke/delve/improvise, rollback on cancel) |
| **Continuous-Effect Layers (613)** | Layers 1–7d, timestamps, dependency resolution, CDAs across all zones, face-down/copy/mutate interactions |
| **Replacement & Prevention (614–616)** | Affected-player 616 ordering, self-replacement, ETB choices via mid-event suspension (`suspend.rs`), damage redirection |
| **Triggers & LKI (603, 608.2h)** | Intervening-if, delayed & reflexive triggers, APNAP stacking, full last-known information across zone changes & detachment |
| **Combat & Damage (506–511)** | Multi-blocker ordering, trample/deathtouch excess damage, first/double strike, goad, must-attack/must-block requirements |
| **State-Based Actions (704)** | Legend rule, lethal damage, 0 toughness, planeswalker loyalty, saga sacrifice, aura/equipment detachment, token cleanup |
| **Formats & Subsystems (901–906)** | 1v1, Multiplayer FFA, Two-Headed Giant, Commander (tax, partner, commander damage), Brawl, Dungeons & Initiative, Monarch, Ring, Day/Night, Planechase, Vanguard |

## Benchmarks

<p align="center">
  <img src="docs/assets/benchmarks.svg" alt="SA-engine Benchmarks" width="900" />
</p>

Reproduce locally with `cargo run --release --example perf -- cards/cardsfolder`:

| Metric | Measured (1 CPU core, release) | Notes |
|---|---|---|
| `Game::clone()` (134 objects) | **4.84 µs** (~206,000 /s) | Suitable for MCTS / look-ahead search |
| Decision throughput | **16,755 decisions/sec** | 1,022,274 steps in 61.0 s (~59.7 µs/step) |
| Full random legal games | **33 games/sec** | 2,000 complete games, byte-for-byte deterministic |
| Full random legal games, 24 threads | **~400 games/sec** | simple decks, `examples/bench.rs` |
| Full card-pool compilation | **5.27 s** (~6,600 cards/sec) | 34,778 / 34,778 bundled MIT cards pass (100.0%) |

### Compared with other engines

<p align="center">
  <img src="docs/assets/engine-comparison.svg" alt="Magic rules engines compared: cards, speed, formats" width="900" />
</p>

SA-engine plays about **400 full random games per second** on a 24-thread CPU, measured by [`examples/bench.rs`](crates/mtg-engine/examples/bench.rs) with simple decks: random players, every decision through the public API, no steps skipped. The other speeds are third-party measurements that we have not repeated. Machines, decks and thread counts differ, so the chart is for reference only. Sources: [`engines.json`](docs/benchmarks/engines.json).

Reproduce it, thread scaling included:

```bash
cargo run --release --example bench -- --threads 1,8,24
```

## Quick Start

### Native (Rust)

Prerequisites: [Rust](https://rustup.rs/) (stable) and git.

```bash
git clone https://github.com/smallchao/SA-engine.git
cd SA-engine

# Play a full game between two simple players using the bundled MIT card library (cards/)
cargo run --example quickstart
```

### Browser (Interactive WebAssembly Table)

[`demo/`](demo) is a full React + WebAssembly interactive table featuring on-demand Scryfall card art, a live phase rail, stack overlay, hover card loupe, deterministic seed selector, and a collapsible **Live Engine Inspector** showing the raw `Decision`, `legal_actions()`, `Event` stream, and `view_for(seat)` JSON in real time:

```bash
cd demo
npm install
npm run cards       # packs demo decks from ../cards/cardsfolder
npm run wasm        # builds ../wasm (requires: rustup target add wasm32-unknown-unknown)
npm run dev
```

## Embedding & Protocol

<p align="center">
  <img src="docs/assets/decision-loop.svg" alt="The decision loop" width="900" />
</p>

### Rust Embedding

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

### Typed JSON Protocol (`Decision` → `Action` → `Event[]`)

Everything crossing the engine boundary serializes cleanly to JSON (native FFI, WebSocket, or WebAssembly):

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

### WebAssembly Bridge (~150 lines, zero `wasm-bindgen`)

```ts
await initEngine('./');
engine.load(cardsText);
const { state } = engine.newGame([redDeck, greenDeck], 42);
const next = engine.act({ kind: 'pass' });
```

### Python

Native bindings for agents and search. Decisions, actions and events are plain dicts in the same shape as the JSON protocol; whole games can run on native threads with the GIL released.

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

API, examples and tests: [`python/`](python/).

### Clean-Room Card Script Example (`cards/cardsfolder/l/lightning_bolt.txt`)

```ini
Name:Lightning Bolt
ManaCost:R
Types:Instant
A:SP$ DealDamage | ValidTgts$ Any | NumDmg$ 3 | SpellDescription$ Lightning Bolt deals 3 damage to any target.
Oracle:Lightning Bolt deals 3 damage to any target.
```

### All 12 Decision Kinds

| Decision | Answered with |
|---|---|
| `Priority` | one of `legal_actions()`: pass, play a land, cast, activate |
| `DeclareAttackers` / `DeclareBlockers` | attacker → defender pairs / blocker → attacker pairs |
| `PickCards` / `PickTargets` / `PickOptions` | chosen cards / targets / option indices within `min..=max` |
| `PickNumber` | an integer (X, life to pay, …) |
| `Arrange` | cards split into piles (scry, surveil, top-of-library order) |
| `Allocate` | amounts per target (combat damage, divided damage, counters) |
| `NameCard` | a card name |
| `Mulligan` | keep (with cards to bottom) or mulligan |
| `GameOver` | nothing; the game has ended |

See [`crates/mtg-engine/examples/quickstart.rs`](crates/mtg-engine/examples/quickstart.rs) for a complete runnable program.

## Architecture

<p align="center">
  <img src="docs/assets/architecture.svg" alt="SA-engine architecture" width="900" />
</p>

### Workspace Crates

| Crate | Description |
|---|---|
| `mtg-engine` | Rules engine: card compiler, pure game state machine, knowledge model, scenarios |
| `mtg-meter` | Deterministic ordered maps and work counters for performance regression checks |
| `sa-engine-wasm` | Minimal ~150-line JSON C-ABI bridge for WebAssembly targets |

Dependency flow: `mtg-meter ← mtg-engine ← your code / sa-engine-wasm`

### Module Map (`crates/mtg-engine/src`)

Each rules domain is split into a compile half under `card/` (text script → typed `CardDef`) and a rules half at the crate root (executing against `Game`):

| Domain | Compile | Rules |
|---|---|---|
| Game state, main loop, event pipeline, SBAs | | `state` `engine` `pipeline` `events` `sba` |
| Mid-event suspension & replay recovery | | `suspend` `simul` `loops` |
| Decisions, knowledge, per-seat views | | `decision` `interact` `knowledge` `view` |
| Ordering: APNAP, timestamps, layer dependencies, 616 | | `order` |
| Casting, costs, cost modifiers, mana | `card::cost` `card::activated` | `casting` `mana` |
| Filters and targets | `card::filter` `card::slot` | `filter` |
| Effects and resolution | `card::ability` `card::effects` | `resolve` `effects` |
| Static abilities and layers (613) | `card::statics` | `statics` |
| Triggered abilities & replacement effects | `card::trigger` `card::replacement` | `triggers` `replacement` |
| Combat and damage assignment | | `combat` `allocate` |
| Keywords (702) & Formats (901–906) | `card::keyword` `card::seat` | `keywords` `seat` |

### Project Structure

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
├── python/                 # Python bindings (PyO3), examples and tests
├── demo/                   # React + WASM interactive browser table & inspector
└── docs/
    ├── assets/             # SVG diagrams
    ├── i18n/               # full-parity multilingual READMEs (JA, KO, DE, FR, ES)
    └── 开发者/引擎/          # design notes, scenario format, rule specs
```

## Powered by SA-engine

SA-engine is battle-tested in production as the core rules engine of **Solo Arcanum**, a cross-platform Magic: The Gathering simulator (Windows, macOS, Linux, Android) supporting offline AI, solo RPG/roguelike modes, Draft/Sealed, and online multiplayer.

## Development

```bash
cargo build --all-targets
cargo test
cargo run --release --bin card-coverage -- cards/cardsfolder            # full card-pool coverage
cargo run --release --example fuzz -- cards/cardsfolder 100             # 100 random games, invariants checked
cargo run --release --example perf -- cards/cardsfolder                 # clone & throughput benchmarks
```

Code comments and design notes are written in Chinese. Issues and pull requests in any language are welcome.

## FAQ

**Is SA-engine affiliated with Forge?**  
No. SA-engine is written independently in Rust from scratch. Its card-script syntax adopts conventions familiar to the broader Magic simulator ecosystem, while all bundled card scripts under `cards/` were written independently in a large-scale clean-room process from official Oracle text and the Comprehensive Rules, and are licensed under MIT.

**Is this an official Wizards of the Coast product?**  
No. SA-engine is unofficial Fan Content permitted under the Fan Content Policy. Not approved/endorsed by Wizards. Portions of the materials used are property of Wizards of the Coast. ©Wizards of the Coast LLC. This repository contains no card images and no proprietary client assets.

## References

- [Magic: The Gathering Comprehensive Rules](https://magic.wizards.com/en/rules): the specification implemented by this engine.

## License

Licensed under [MIT](LICENSE), covering both the engine source code and the bundled clean-room card scripts (`cards/`). See [NOTICE](NOTICE).
