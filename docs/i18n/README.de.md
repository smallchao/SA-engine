<p align="center">
  <img src="../assets/banner.svg" alt="SA-engine" width="900" />
</p>

<p align="center">
  <strong>Eine eigenständige Magic: The Gathering Comprehensive-Rules-Engine in Rust — ausgeliefert mit über 34.700 Clean-Room-MIT-Kartenskripten. Nur Regeln: keine KI, keine UI.</strong>
</p>

<p align="center">
  <img src="https://img.shields.io/badge/license-MIT-c99a3e?style=for-the-badge" alt="Lizenz: MIT" />
  <img src="https://img.shields.io/badge/rust-stable-1d2532?style=for-the-badge&logo=rust" alt="Rust stable" />
  <img src="https://img.shields.io/badge/cards-34%2C700%2B%20MIT-2e5a44?style=for-the-badge" alt="34.700+ MIT-Karten" />
  <img src="https://img.shields.io/badge/pauper-98.2%25-3b6e52?style=for-the-badge" alt="Pauper 98,2 %" />
  <img src="https://img.shields.io/badge/games-deterministic-46536a?style=for-the-badge" alt="Deterministisch" />
  <img src="https://img.shields.io/badge/wasm-ready-654ff0?style=for-the-badge&logo=webassembly&logoColor=white" alt="WebAssembly-bereit" />
</p>

<p align="center">
  <a href="../../README.md">English</a> ·
  <a href="../../README.zh-CN.md">简体中文</a> ·
  <a href="README.ja.md">日本語</a> ·
  <a href="README.ko.md">한국어</a> ·
  <strong>Deutsch</strong> ·
  <a href="README.fr.md">Français</a> ·
  <a href="README.es.md">Español</a>
</p>

<p align="center">
  <a href="#schnellstart">Schnellstart</a> ·
  <a href="#abdeckung--comprehensive-rules">Abdeckung & CR</a> ·
  <a href="#benchmarks">Benchmarks</a> ·
  <a href="#einbettung--protokoll">Einbettung & Protokoll</a> ·
  <a href="#architektur">Architektur</a> ·
  <a href="#faq">FAQ</a>
</p>

---

**SA-engine** implementiert die *Magic: The Gathering* Comprehensive Rules als reine, deterministische Zustandsmaschine in Rust. Man übergibt Kartenskripte und Spieleraktionen; die Engine treibt die Partie voran und liefert die nächste typisierte `Decision` sowie einen geordneten Strom von `Event`s zurück. Es gibt weder KI noch Renderer oder Netzwerkcode darin — so betreibt sie mit gleicher Leichtigkeit einen React/WebAssembly-Browsertisch, einen nativen Desktop-/Mobile-Client, einen autoritativen Multiplayer-Server, eine Regel-Testumgebung oder eine Reinforcement-Learning-/MCTS-Suchschleife.

Direkt ab Werk bündelt das Repository **34.778 Clean-Room-Kartenskripte und 916 Spielstein-/Gewölbe-Skripte** unter `cards/`, lizenziert unter **MIT** gemeinsam mit der Engine selbst. Klonen und eine komplette Partie mit einem einzigen Befehl starten.

## Warum SA-engine

Die meisten Magic-Engines sind eng verzahnt mit ihrer UI und KI gewachsen. Regelcode blockiert am Ende auf Eingabe-Threads, halb verrechnete Zustände sickern auf den Bildschirm durch, und „was darf dieser Spieler jetzt tun“ wird an drei Stellen neu implementiert, die langsam auseinanderdriften. SA-engine setzt am anderen Ende an:

- **Reine Zustandsmaschine, blockiert niemals**: Das Warten auf einen Spieler ist ein typisierter Wert (`Decision`), niemals ein angehaltener Thread.
- **Fortsetzbare Unterbrechung mitten im Ereignis (`suspend.rs`)**: Ersatzeffekte und gleichzeitige Sammelbewegungen, die mitten in der Verrechnung Spielerentscheidungen erfordern, pausieren sauber und fahren deterministisch fort, ohne unvollständige Zustände preiszugeben.
- **Einzige Quelle legaler Aktionen**: `legal_actions()` ist die alleinige Autorität; UIs und KIs raten niemals Regeln.
- **Autoritative Validierung**: Jede eingereichte `Action` wird von der Engine geprüft und nicht blind vom Aufrufer übernommen.
- **Klonen im Mikrosekundenbereich & exaktes Replay**: Copy-on-Write-Zustände (`Arc`) klonen ein komplettes `Game` in **4.84 µs** für Baumsuche, Vorausschau, Undo oder Lockstep-Netzwerkspiele.
- **Sitzplatzbezogenes Wissensmodell**: `view_for(seat)` maskiert strikt gegnerische Hände, ungesehene Bibliothekskarten und verdeckte bleibende Karten.

## Abdeckung & Comprehensive Rules

### Format-Abdeckung (gebündelte MIT-Kartenbibliothek)

Direkt gegen die MTGJSON-Formatlegalitäten gemessen (`34,778 / 34,778` relevante gebündelte Skripte kompilieren sauber mit **0 Fehlern**):

| Format | Spielbare MIT-Karten | Legaler Kartenpool | Abdeckung |
|---|---:|---:|---:|
| **Pauper** | 10,697 | 10,727 | **99.7%** |
| **Modern** | 22,194 | 22,262 | **99.7%** |
| **Legacy** | 31,229 | 31,463 | **99.3%** |
| **Vintage** | 31,298 | 31,532 | **99.3%** |
| **Commander** | 31,344 | 31,620 | **99.1%** |
| **Pioneer** | 14,591 | 14,628 | **99.7%** |
| **Standard** | 4,684 | 4,701 | **99.6%** |
| **Brawl** | 15,362 | 15,500 | **99.1%** |

### Comprehensive-Rules-Matrix

| CR-Bereich | Implementierungs-Highlights |
|---|---|
| **Zugstruktur & Priorität (500–514, 117)** | Alle Schritte & Phasen, Extrazüge, übersprungene Schritte, APNAP-Prioritätsweitergabe, Aufräum-Handkartenlimit & SBA-Schleifen |
| **Stapel & Wirken (601–608)** | Vollständige 601.2-Sequenz (Modi, Ziele, Aufteilungen, Variable X, Kostenreduktionen/-erhöhungen, Einberufen/Wühlen/Improvisieren, Rollback bei Abbruch) |
| **Schichten dauerhafter Effekte (613)** | Schichten 1–7d, Zeitstempel, Abhängigkeitsauflösung, CDAs in allen Zonen, Verdeckt-/Kopie-/Mutation-Interaktionen |
| **Ersatz- & Verhinderungseffekte (614–616)** | 616-Reihenfolge durch den betroffenen Spieler, Selbstersetzung, ETB-Auswahlen via Unterbrechung mitten im Ereignis (`suspend.rs`), Schadensumleitung |
| **Ausgelöste Fähigkeiten & LKI (603, 608.2h)** | Intervening-if-Bedingungen, verzögerte & reflexive Auslöser, APNAP-Stapelung, vollständige letzte bekannte Information (LKI) über Zonenwechsel & Ablösung hinweg |
| **Kampf & Schaden (506–511)** | Reihenfolge mehrerer Blocker, Überschussschaden bei Trampeln/Todesberührung, Erst-/Doppelschlag, Aufstacheln, Angriffs-/Blockzwang |
| **Zustandsbasierte Aktionen (704)** | Legendenregel, tödlicher Schaden, 0 Widerstandskraft, Planeswalker-Loyalität, Sagen-Opfern, Aura-/Ausrüstungs-Ablösung, Spielstein-Bereinigung |
| **Formate & Subsysteme (901–906)** | 1v1, Multiplayer-FFA, Two-Headed Giant, Commander (Steuer, Partner, Commander-Schaden), Brawl, Gewölbe & Initiative, Monarch, Ring, Tag/Nacht, Planechase, Vanguard |

## Benchmarks

<p align="center">
  <img src="../assets/benchmarks.svg" alt="SA-engine Benchmarks" width="900" />
</p>

Lokal reproduzierbar mit `cargo run --release --example perf -- cards/cardsfolder`:

| Kennzahl | Gemessen (1 CPU-Kern, release) | Hinweise |
|---|---|---|
| `Game::clone()` (134 Objekte) | **4.84 µs** (~206,000 /s) | Geeignet für MCTS / Vorausschau-Suche |
| Entscheidungs-Durchsatz | **16,755 decisions/sec** | 1,022,274 Schritte in 61.0 s (~59.7 µs/Schritt) |
| Vollständige zufällige legale Partien | **33 games/sec** | 2,000 abgeschlossene Partien, Byte-für-Byte deterministisch |
| Vollständige zufällige legale Partien, 24 Threads | **~400 games/sec** | einfache Decks, `examples/bench.rs` |
| Kompilierung des gesamten Kartenpools | **5.27 s** (~6,600 cards/sec) | 34,778 / 34,778 gebündelte MIT-Karten bestanden (100.0%) |

### Vergleich mit anderen Engines

<p align="center">
  <img src="../assets/engine-comparison.svg" alt="Magic rules engines compared: cards, speed, formats" width="900" />
</p>

SA-engine spielt auf einer CPU mit 24 Threads rund **400 vollständige Zufallspartien pro Sekunde**, gemessen von [`examples/bench.rs`](../../crates/mtg-engine/examples/bench.rs) mit einfachen Decks: jede Entscheidung über die öffentliche API, kein Schritt übersprungen. Die übrigen Geschwindigkeiten stammen aus Messungen Dritter, die wir nicht wiederholt haben. Rechner, Decks und Thread-Zahlen unterscheiden sich, die Grafik dient nur zur Orientierung. Quellen: [`engines.json`](../benchmarks/engines.json).

Selbst nachmessen, auch mit mehreren Threads:

```bash
cargo run --release --example bench -- --threads 1,8,24
```

## Schnellstart

### Nativ (Rust)

Voraussetzungen: [Rust](https://rustup.rs/) (stable) und git.

```bash
git clone https://github.com/smallchao/SA-engine.git
cd SA-engine

# Play a full game between two simple players using the bundled MIT card library (cards/)
cargo run --example quickstart
```

### Browser (Interaktiver WebAssembly-Spieltisch)

[`demo/`](../../demo) ist ein vollständiger interaktiver React-+-WebAssembly-Spieltisch mit On-Demand-Scryfall-Kartenbildern, Live-Phasenleiste, Stapel-Overlay, Kartenlupe beim Überfahren, deterministischem Seed-Wähler und einem einklappbaren **Live Engine Inspector**, der die rohe `Decision`, `legal_actions()`, den `Event`-Strom und `view_for(seat)`-JSON in Echtzeit anzeigt:

```bash
cd demo
npm install
npm run cards       # packs demo decks from ../cards/cardsfolder
npm run wasm        # builds ../wasm (requires: rustup target add wasm32-unknown-unknown)
npm run dev
```

## Einbettung & Protokoll

<p align="center">
  <img src="../assets/decision-loop.svg" alt="The decision loop" width="900" />
</p>

### Rust-Einbettung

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

### Typisiertes JSON-Protokoll (`Decision` → `Action` → `Event[]`)

Alles, was die Engine-Grenze überschreitet, lässt sich sauber nach JSON serialisieren (natives FFI, WebSocket oder WebAssembly):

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

### WebAssembly-Brücke (~150 Zeilen, ohne `wasm-bindgen`)

```ts
await initEngine('./');
engine.load(cardsText);
const { state } = engine.newGame([redDeck, greenDeck], 42);
const next = engine.act({ kind: 'pass' });
```

### Python

Native Anbindung für Agenten und Suche. Entscheidungen, Aktionen und Ereignisse sind einfache Dicts in derselben Form wie im JSON-Protokoll; ganze Partien laufen bei freigegebenem GIL auf nativen Threads.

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

API, Beispiele und Tests: [`python/`](../../python/).

### Clean-Room-Kartenskript-Beispiel (`cards/cardsfolder/l/lightning_bolt.txt`)

```ini
Name:Lightning Bolt
ManaCost:R
Types:Instant
A:SP$ DealDamage | ValidTgts$ Any | NumDmg$ 3 | SpellDescription$ Lightning Bolt deals 3 damage to any target.
Oracle:Lightning Bolt deals 3 damage to any target.
```

### Alle 12 Decision-Arten

| Decision | Beantwortet mit |
|---|---|
| `Priority` | einer Aktion aus `legal_actions()`: passen, Land spielen, wirken, aktivieren |
| `DeclareAttackers` / `DeclareBlockers` | Angreifer → Verteidiger-Paare / Blocker → Angreifer-Paare |
| `PickCards` / `PickTargets` / `PickOptions` | gewählte Karten / Ziele / Optionsindizes innerhalb von `min..=max` |
| `PickNumber` | einer Ganzzahl (X, zu zahlende Lebenspunkte, …) |
| `Arrange` | Karten aufgeteilt in Stapel (Hellsicht, Überwachen, Reihenfolge oben auf der Bibliothek) |
| `Allocate` | Mengen pro Ziel (Kampfschaden, aufgeteilter Schaden, Marken) |
| `NameCard` | einem Kartennamen |
| `Mulligan` | behalten (mit Karten für unter die Bibliothek) oder Mulligan |
| `GameOver` | nichts; die Partie ist beendet |

Siehe [`crates/mtg-engine/examples/quickstart.rs`](../../crates/mtg-engine/examples/quickstart.rs) für ein vollständiges ausführbares Programm.

## Architektur

<p align="center">
  <img src="../assets/architecture.svg" alt="SA-engine architecture" width="900" />
</p>

### Workspace-Crates

| Crate | Beschreibung |
|---|---|
| `mtg-engine` | Regel-Engine: Kartencompiler, reine Spiel-Zustandsmaschine, Wissensmodell, Szenarien |
| `mtg-meter` | Deterministische geordnete Maps und Arbeitszähler für Performance-Regressionsprüfungen |
| `sa-engine-wasm` | Minimale ~150-Zeilen-JSON-C-ABI-Brücke für WebAssembly-Ziele |

Abhängigkeitsfluss: `mtg-meter ← mtg-engine ← dein Code / sa-engine-wasm`

### Modul-Übersicht (`crates/mtg-engine/src`)

Jeder Regelbereich ist aufgeteilt in eine Compiler-Hälfte unter `card/` (Textskript → typisierte `CardDef`) und eine Regel-Hälfte im Crate-Root (Ausführung auf `Game`):

| Bereich | Kompilierung | Regeln |
|---|---|---|
| Spielzustand, Hauptschleife, Event-Pipeline, SBAs | | `state` `engine` `pipeline` `events` `sba` |
| Unterbrechung mitten im Ereignis & Replay-Wiederherstellung | | `suspend` `simul` `loops` |
| Entscheidungen, Wissensmodell, Sitzplatz-Ansichten | | `decision` `interact` `knowledge` `view` |
| Reihenfolge: APNAP, Zeitstempel, Schicht-Abhängigkeiten, 616 | | `order` |
| Wirken, Kosten, Kostenmodifikatoren, Mana | `card::cost` `card::activated` | `casting` `mana` |
| Filter und Ziele | `card::filter` `card::slot` | `filter` |
| Effekte und Verrechnung | `card::ability` `card::effects` | `resolve` `effects` |
| Statische Fähigkeiten und Schichten (613) | `card::statics` | `statics` |
| Ausgelöste Fähigkeiten & Ersatzeffekte | `card::trigger` `card::replacement` | `triggers` `replacement` |
| Kampf und Schadenszuweisung | | `combat` `allocate` |
| Schlüsselwörter (702) & Formate (901–906) | `card::keyword` `card::seat` | `keywords` `seat` |

### Projektstruktur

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
├── python/                 # Python-Anbindung (PyO3), Beispiele und Tests
├── demo/                   # React + WASM interactive browser table & inspector
└── docs/
    ├── assets/             # SVG diagrams
    ├── i18n/               # full-parity multilingual READMEs (JA, KO, DE, FR, ES)
    └── 开发者/引擎/          # design notes, scenario format, rule specs
```

## Angetrieben von SA-engine

SA-engine ist im Produktiveinsatz erprobt als Kern-Regel-Engine von **Solo Arcanum**, einem plattformübergreifenden Magic: The Gathering-Simulator (Windows, macOS, Linux, Android) mit Offline-KI, Solo-RPG-/Roguelike-Modi, Draft/Sealed und Online-Multiplayer.

## Entwicklung

```bash
cargo build --all-targets
cargo test
cargo run --release --bin card-coverage -- cards/cardsfolder            # full card-pool coverage
cargo run --release --example fuzz -- cards/cardsfolder 100             # 100 random games, invariants checked
cargo run --release --example perf -- cards/cardsfolder                 # clone & throughput benchmarks
```

Codekommentare und Designnotizen sind auf Chinesisch verfasst. Issues und Pull Requests sind in jeder Sprache willkommen.

## FAQ

**Ist SA-engine mit Forge verbunden?**  
Nein. SA-engine wurde unabhängig von Grund auf in Rust geschrieben. Die Kartenskript-Syntax übernimmt Konventionen, die im breiteren Magic-Simulator-Ökosystem vertraut sind, während alle gebündelten Kartenskripte unter `cards/` unabhängig in einem groß angelegten Clean-Room-Verfahren aus dem offiziellen Oracle-Text und den Comprehensive Rules erstellt wurden und unter MIT lizenziert sind.

**Ist dies ein offizielles Produkt von Wizards of the Coast?**  
Nein. SA-engine ist inoffizieller Fan-Content gemäß der Fan-Content-Richtlinie und wird von Wizards weder genehmigt noch unterstützt. Teile der verwendeten Materialien sind Eigentum von Wizards of the Coast. ©Wizards of the Coast LLC. Dieses Repository enthält keine Kartenbilder und keine proprietären Client-Assets.

## Referenzen

- [Magic: The Gathering Comprehensive Rules](https://magic.wizards.com/en/rules): die von dieser Engine implementierte Spezifikation.

## Lizenz

Lizenziert unter [MIT](../../LICENSE), sowohl für den Engine-Quellcode als auch für die gebündelten Clean-Room-Kartenskripte (`cards/`). Siehe [NOTICE](../../NOTICE).
