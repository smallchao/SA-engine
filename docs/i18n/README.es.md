<p align="center">
  <img src="../assets/banner.svg" alt="SA-engine" width="900" />
</p>

<p align="center">
  <strong>Un motor independiente de las Reglas Completas de Magic: The Gathering en Rust — incluye más de 34,700 scripts de cartas MIT de sala limpia. Solo reglas: sin IA, sin interfaz.</strong>
</p>

<p align="center">
  <img src="https://img.shields.io/badge/license-MIT-c99a3e?style=for-the-badge" alt="Licencia: MIT" />
  <img src="https://img.shields.io/badge/rust-stable-1d2532?style=for-the-badge&logo=rust" alt="Rust stable" />
  <img src="https://img.shields.io/badge/cards-34%2C700%2B%20MIT-2e5a44?style=for-the-badge" alt="34,700+ cartas MIT" />
  <img src="https://img.shields.io/badge/pauper-98.2%25-3b6e52?style=for-the-badge" alt="Pauper 98.2%" />
  <img src="https://img.shields.io/badge/games-deterministic-46536a?style=for-the-badge" alt="Determinista" />
  <img src="https://img.shields.io/badge/wasm-ready-654ff0?style=for-the-badge&logo=webassembly&logoColor=white" alt="Listo para WebAssembly" />
</p>

<p align="center">
  <a href="../../README.md">English</a> ·
  <a href="../../README.zh-CN.md">简体中文</a> ·
  <a href="README.ja.md">日本語</a> ·
  <a href="README.ko.md">한국어</a> ·
  <a href="README.de.md">Deutsch</a> ·
  <a href="README.fr.md">Français</a> ·
  <strong>Español</strong>
</p>

<p align="center">
  <a href="#inicio-rápido">Inicio rápido</a> ·
  <a href="#cobertura-y-reglas-completas">Cobertura y CR</a> ·
  <a href="#rendimiento">Rendimiento</a> ·
  <a href="#integración-y-protocolo">Integración y protocolo</a> ·
  <a href="#arquitectura">Arquitectura</a> ·
  <a href="#faq">FAQ</a>
</p>

---

**SA-engine** implementa las *Reglas Completas de Magic: The Gathering* como una máquina de estados pura y determinista en Rust. Entrégale scripts de cartas y acciones de los jugadores; el motor avanza la partida y devuelve la siguiente `Decision` tipada junto con un flujo ordenado de `Event`s. No contiene IA, ni motor de renderizado, ni código de red — por lo que impulsa con la misma facilidad una mesa web en React/WebAssembly, un cliente nativo de escritorio o móvil, un servidor multijugador autoritativo, un entorno de pruebas de reglas o un bucle de aprendizaje por refuerzo / búsqueda MCTS.

De fábrica, el repositorio incluye **34,778 scripts de cartas escritos en sala limpia y 916 scripts de fichas/mazmorras** en `cards/`, con licencia **MIT** junto con el propio motor. Clona y ejecuta una partida completa con un solo comando.

## Por qué SA-engine

La mayoría de los motores de Magic crecieron estrechamente acoplados a su interfaz e IA. El código de reglas termina bloqueándose en hilos de entrada, estados a medio resolver se filtran a la pantalla y «qué puede hacer este jugador ahora» acaba reimplementado en tres lugares distintos que divergen lentamente. SA-engine parte desde el extremo opuesto:

- **Máquina de estados pura, nunca bloquea**: esperar a un jugador es un valor tipado (`Decision`), nunca un hilo suspendido.
- **Suspensión reanudable en mitad de un evento (`suspend.rs`)**: los efectos de reemplazo y los movimientos simultáneos en lote que requieren elecciones del jugador a mitad de resolución se pausan limpiamente y se reanudan de forma determinista sin exponer estados parciales.
- **Única fuente de acciones legales**: `legal_actions()` es la única autoridad; las interfaces y las IA nunca adivinan reglas.
- **Validación autoritativa**: cada `Action` enviada es validada por el motor, sin confiar ciegamente en quien la invoca.
- **Clonado en microsegundos y repetición exacta**: el estado copy-on-write (`Arc`) clona un `Game` completo en **4.84 µs** para búsqueda en árbol, anticipación, deshacer o multijugador en red lockstep.
- **Modelo de conocimiento por asiento**: `view_for(seat)` oculta estrictamente las manos de los oponentes, las cartas no vistas de la biblioteca y los permanentes boca abajo.

## Cobertura y Reglas Completas

### Cobertura por formato (biblioteca de cartas MIT incluida)

Medida directamente frente a las legalidades de formato de MTGJSON (`34,778 / 34,778` scripts incluidos dentro del alcance compilan limpiamente con **0 errores**):

| Formato | Cartas MIT jugables | Pool legal | Cobertura |
|---|---:|---:|---:|
| **Pauper** | 10,697 | 10,727 | **99.7%** |
| **Modern** | 22,194 | 22,262 | **99.7%** |
| **Legacy** | 31,229 | 31,463 | **99.3%** |
| **Vintage** | 31,298 | 31,532 | **99.3%** |
| **Commander** | 31,344 | 31,620 | **99.1%** |
| **Pioneer** | 14,591 | 14,628 | **99.7%** |
| **Standard** | 4,684 | 4,701 | **99.6%** |
| **Brawl** | 15,362 | 15,500 | **99.1%** |

### Matriz de Reglas Completas

| Dominio CR | Aspectos destacados de la implementación |
|---|---|
| **Estructura del turno y prioridad (500–514, 117)** | Todos los pasos y fases, turnos extra, pasos omitidos, paso de prioridad APNAP, límite de mano en paso de limpieza y bucles de acciones basadas en estado (SBA) |
| **Pila y lanzamiento de hechizos (601–608)** | Secuencia 601.2 completa (modos, objetivos, divisiones, variable X, reducciones/aumentos de coste, convocar/excavar/improvisar, reversión al cancelar) |
| **Capas de efectos continuos (613)** | Capas 1–7d, marcas de tiempo, resolución de dependencias, habilidades definidoras de características (CDA) en todas las zonas, interacciones boca abajo/copia/mutar |
| **Reemplazo y prevención (614–616)** | Ordenación 616 por el jugador afectado, autorreemplazo, elecciones al entrar al campo de batalla (ETB) mediante suspensión en mitad de evento (`suspend.rs`), redirección de daño |
| **Habilidades disparadas y LKI (603, 608.2h)** | Cláusulas «intervening-if», disparadores retrasados y reflexivos, apilamiento APNAP, última información conocida (LKI) completa entre cambios de zona y desanexiones |
| **Combate y daño (506–511)** | Orden de múltiples bloqueadores, daño sobrante de arrollar/toque mortal, dañar primero/dañar dos veces, incitar, requisitos de atacar/bloquear obligatoriamente |
| **Acciones basadas en estado (704)** | Regla de leyendas, daño letal, resistencia 0, lealtad de planeswalkers, sacrificio de sagas, desanexión de auras/equipos, limpieza de fichas |
| **Formatos y subsistemas (901–906)** | 1v1, Multijugador todos contra todos (FFA), Gigante de Dos Cabezas, Commander (impuesto, camarada, daño de comandante), Brawl, Mazmorras e Iniciativa, Monarca, Anillo, Día/Noche, Planechase, Vanguard |

## Rendimiento

<p align="center">
  <img src="../assets/benchmarks.svg" alt="SA-engine Benchmarks" width="900" />
</p>

Reproducible localmente con `cargo run --release --example perf -- cards/cardsfolder`:

| Métrica | Medido (1 núcleo CPU, release) | Notas |
|---|---|---|
| `Game::clone()` (134 objetos) | **4.84 µs** (~206,000 /s) | Adecuado para MCTS / búsqueda anticipada |
| Rendimiento de decisiones | **16,755 decisions/sec** | 1,022,274 pasos en 61.0 s (~59.7 µs/paso) |
| Partidas legales aleatorias completas | **33 games/sec** | 2,000 partidas completas, deterministas byte a byte |
| Partidas legales aleatorias completas, 24 hilos | **~400 games/sec** | mazos sencillos, `examples/bench.rs` |
| Compilación del pool completo de cartas | **5.27 s** (~6,600 cards/sec) | 34,778 / 34,778 cartas MIT incluidas superadas (100.0%) |

### Comparación con otros motores

<p align="center">
  <img src="../assets/engine-comparison.svg" alt="Magic rules engines compared: cards, speed, formats" width="900" />
</p>

SA-engine juega unas **400 partidas aleatorias completas por segundo** en una CPU de 24 hilos, medido con [`examples/bench.rs`](../../crates/mtg-engine/examples/bench.rs) y mazos sencillos: cada decisión pasa por la API pública y no se omite ningún paso. Las demás velocidades son mediciones de terceros que no hemos repetido. Los equipos, los mazos y el número de hilos son distintos, así que el gráfico es solo orientativo. Fuentes: [`engines.json`](../benchmarks/engines.json).

Para reproducirlo, también con varios hilos:

```bash
cargo run --release --example bench -- --threads 1,8,24
```

## Inicio rápido

### Nativo (Rust)

Requisitos previos: [Rust](https://rustup.rs/) (stable) y git.

```bash
git clone https://github.com/smallchao/SA-engine.git
cd SA-engine

# Play a full game between two simple players using the bundled MIT card library (cards/)
cargo run --example quickstart
```

### Navegador (mesa interactiva en WebAssembly)

[`demo/`](../../demo) es una mesa interactiva completa en React + WebAssembly con arte de cartas de Scryfall bajo demanda, barra de fases en vivo, panel superpuesto de pila, lupa de carta al pasar el cursor, selector de semilla determinista y un **Live Engine Inspector** desplegable que muestra en tiempo real el JSON sin procesar de `Decision`, `legal_actions()`, el flujo de `Event` y `view_for(seat)`:

```bash
cd demo
npm install
npm run cards       # packs demo decks from ../cards/cardsfolder
npm run wasm        # builds ../wasm (requires: rustup target add wasm32-unknown-unknown)
npm run dev
```

## Integración y protocolo

<p align="center">
  <img src="../assets/decision-loop.svg" alt="The decision loop" width="900" />
</p>

### Integración en Rust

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

### Protocolo JSON tipado (`Decision` → `Action` → `Event[]`)

Todo lo que cruza la frontera del motor se serializa limpiamente a JSON (FFI nativo, WebSocket o WebAssembly):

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

### Puente WebAssembly (~150 líneas, sin `wasm-bindgen`)

```ts
await initEngine('./');
engine.load(cardsText);
const { state } = engine.newGame([redDeck, greenDeck], 42);
const next = engine.act({ kind: 'pass' });
```

### Python

Interfaz nativa para agentes y búsqueda. Decisiones, acciones y eventos son diccionarios normales con la misma forma que el protocolo JSON; las partidas completas pueden ejecutarse en hilos nativos con el GIL liberado.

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

API, ejemplos y pruebas: [`python/`](../../python/).

### Ejemplo de script de carta de sala limpia (`cards/cardsfolder/l/lightning_bolt.txt`)

```ini
Name:Lightning Bolt
ManaCost:R
Types:Instant
A:SP$ DealDamage | ValidTgts$ Any | NumDmg$ 3 | SpellDescription$ Lightning Bolt deals 3 damage to any target.
Oracle:Lightning Bolt deals 3 damage to any target.
```

### Los 12 tipos de Decision

| Decision | Respondida con |
|---|---|
| `Priority` | una de `legal_actions()`: pasar, jugar una tierra, lanzar, activar |
| `DeclareAttackers` / `DeclareBlockers` | pares atacante → defensor / pares bloqueador → atacante |
| `PickCards` / `PickTargets` / `PickOptions` | cartas / objetivos / índices de opciones elegidos dentro de `min..=max` |
| `PickNumber` | un número entero (X, vidas a pagar, …) |
| `Arrange` | cartas divididas en montones (adivinar, vigilar, orden de la parte superior de la biblioteca) |
| `Allocate` | cantidades por objetivo (daño de combate, daño dividido, contadores) |
| `NameCard` | un nombre de carta |
| `Mulligan` | quedarse con la mano (con cartas para poner al fondo) o hacer mulligan |
| `GameOver` | nada; la partida ha terminado |

Consulta [`crates/mtg-engine/examples/quickstart.rs`](../../crates/mtg-engine/examples/quickstart.rs) para ver un programa ejecutable completo.

## Arquitectura

<p align="center">
  <img src="../assets/architecture.svg" alt="SA-engine architecture" width="900" />
</p>

### Crates del workspace

| Crate | Descripción |
|---|---|
| `mtg-engine` | Motor de reglas: compilador de cartas, máquina de estados pura, modelo de conocimiento, escenarios |
| `mtg-meter` | Mapas ordenados deterministas y contadores de trabajo para comprobaciones de regresión de rendimiento |
| `sa-engine-wasm` | Puente C-ABI JSON mínimo de ~150 líneas para objetivos WebAssembly |

Flujo de dependencias: `mtg-meter ← mtg-engine ← tu código / sa-engine-wasm`

### Mapa de módulos (`crates/mtg-engine/src`)

Cada dominio de reglas se divide en una mitad de compilación bajo `card/` (script de texto → `CardDef` tipada) y una mitad de reglas en la raíz del crate (ejecución sobre `Game`):

| Dominio | Compilación | Reglas |
|---|---|---|
| Estado de juego, bucle principal, pipeline de eventos, SBA | | `state` `engine` `pipeline` `events` `sba` |
| Suspensión en mitad de evento y recuperación por repetición | | `suspend` `simul` `loops` |
| Decisiones, conocimiento, vistas por asiento | | `decision` `interact` `knowledge` `view` |
| Ordenación: APNAP, marcas de tiempo, dependencias de capas, 616 | | `order` |
| Lanzamiento, costes, modificadores de coste, maná | `card::cost` `card::activated` | `casting` `mana` |
| Filtros y objetivos | `card::filter` `card::slot` | `filter` |
| Efectos y resolución | `card::ability` `card::effects` | `resolve` `effects` |
| Habilidades estáticas y capas (613) | `card::statics` | `statics` |
| Habilidades disparadas y efectos de reemplazo | `card::trigger` `card::replacement` | `triggers` `replacement` |
| Combate y asignación de daño | | `combat` `allocate` |
| Palabras clave (702) y Formatos (901–906) | `card::keyword` `card::seat` | `keywords` `seat` |

### Estructura del proyecto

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
├── python/                 # Interfaz de Python (PyO3), ejemplos y pruebas
├── demo/                   # React + WASM interactive browser table & inspector
└── docs/
    ├── assets/             # SVG diagrams
    ├── i18n/               # full-parity multilingual READMEs (JA, KO, DE, FR, ES)
    └── 开发者/引擎/          # design notes, scenario format, rule specs
```

## Impulsado por SA-engine

SA-engine está probado en producción como el motor de reglas principal de **Solo Arcanum**, un simulador multiplataforma de Magic: The Gathering (Windows, macOS, Linux, Android) con soporte para IA sin conexión, modos RPG/roguelike en solitario, Draft/Sellado y multijugador en línea.

## Desarrollo

```bash
cargo build --all-targets
cargo test
cargo run --release --bin card-coverage -- cards/cardsfolder            # full card-pool coverage
cargo run --release --example fuzz -- cards/cardsfolder 100             # 100 random games, invariants checked
cargo run --release --example perf -- cards/cardsfolder                 # clone & throughput benchmarks
```

Los comentarios del código y las notas de diseño están escritos en chino. Se agradecen issues y pull requests en cualquier idioma.

## FAQ

**¿SA-engine está afiliado a Forge?**  
No. SA-engine está escrito de forma independiente en Rust desde cero. Su sintaxis de scripts de cartas adopta convenciones conocidas en el ecosistema más amplio de simuladores de Magic, mientras que todos los scripts incluidos en `cards/` se redactaron de forma independiente en un proceso a gran escala de sala limpia a partir del texto Oracle oficial y las Reglas Completas, y se distribuyen bajo licencia MIT.

**¿Es este un producto oficial de Wizards of the Coast?**  
No. SA-engine es Contenido de Fans no oficial permitido bajo la Política de Contenido de Fans. No está aprobado ni respaldado por Wizards. Parte de los materiales utilizados son propiedad de Wizards of the Coast. ©Wizards of the Coast LLC. Este repositorio no contiene imágenes de cartas ni activos propietarios de clientes.

## Referencias

- [Magic: The Gathering Comprehensive Rules](https://magic.wizards.com/en/rules): la especificación implementada por este motor.

## Licencia

Bajo licencia [MIT](../../LICENSE), cubriendo tanto el código fuente del motor como los scripts de cartas de sala limpia incluidos (`cards/`). Consulta [NOTICE](../../NOTICE).
