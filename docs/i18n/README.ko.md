<p align="center">
  <img src="../assets/banner.svg" alt="SA-engine" width="900" />
</p>

<p align="center">
  <strong>Rust로 작성된 독립형 매직: 더 개더링 종합 규칙 엔진 — 34,700장 이상의 클린룸 MIT 카드 스크립트 기본 포함. 규칙 전용: AI 없음, UI 없음.</strong>
</p>

<p align="center">
  <img src="https://img.shields.io/badge/license-MIT-c99a3e?style=for-the-badge" alt="라이선스: MIT" />
  <img src="https://img.shields.io/badge/rust-stable-1d2532?style=for-the-badge&logo=rust" alt="Rust stable" />
  <img src="https://img.shields.io/badge/cards-34%2C700%2B%20MIT-2e5a44?style=for-the-badge" alt="34,700+ MIT 카드" />
  <img src="https://img.shields.io/badge/pauper-98.2%25-3b6e52?style=for-the-badge" alt="Pauper 98.2%" />
  <img src="https://img.shields.io/badge/games-deterministic-46536a?style=for-the-badge" alt="결정론적" />
  <img src="https://img.shields.io/badge/wasm-ready-654ff0?style=for-the-badge&logo=webassembly&logoColor=white" alt="WebAssembly 지원" />
</p>

<p align="center">
  <a href="../../README.md">English</a> ·
  <a href="../../README.zh-CN.md">简体中文</a> ·
  <a href="README.ja.md">日本語</a> ·
  <strong>한국어</strong> ·
  <a href="README.de.md">Deutsch</a> ·
  <a href="README.fr.md">Français</a> ·
  <a href="README.es.md">Español</a>
</p>

<p align="center">
  <a href="#빠른-시작">빠른 시작</a> ·
  <a href="#포맷-커버리지-및-종합-규칙">커버리지 및 규칙</a> ·
  <a href="#벤치마크">벤치마크</a> ·
  <a href="#임베딩-및-프로토콜">임베딩 및 프로토콜</a> ·
  <a href="#아키텍처">아키텍처</a> ·
  <a href="#faq">FAQ</a>
</p>

---

**SA-engine**은 *매직: 더 개더링* 종합 규칙(Comprehensive Rules)을 Rust의 순수하고 결정론적인 상태 머신으로 구현합니다. 카드 스크립트와 플레이어 액션을 전달하면 게임을 진행시키고 다음 타입이 지정된 `Decision`과 순서가 보장된 `Event` 스트림을 반환합니다. 내부에 AI, 렌더러, 네트워크 코드가 전혀 없기 때문에 React/WebAssembly 브라우저 테이블, 네이티브 데스크톱/모바일 클라이언트, 권위형 멀티플레이어 서버, 규칙 테스트 하니스, 또는 강화 학습 / MCTS 탐색 루프 어디에나 동일한 용이성으로 통합할 수 있습니다.

저장소에는 **34,778개의 클린룸 카드 스크립트와 916개의 토큰/던전 스크립트**가 `cards/` 아래에 기본 번들로 포함되어 있으며, 엔진 본체와 함께 **MIT** 라이선스로 배포됩니다. 클론 후 단일 명령어로 전체 게임을 실행할 수 있습니다.

## 왜 SA-engine인가

대부분의 매직 엔진은 UI 및 AI와 강하게 결합된 채로 성장해 왔습니다. 그 결과 규칙 코드가 입력 스레드에서 블로킹되고, 절반만 해결된 상태가 화면에 노출되며, "이 플레이어가 지금 무엇을 할 수 있는가"가 세 곳에 중복 구현되어 서서히 어긋나게 됩니다. SA-engine은 정반대의 출발점에서 설계되었습니다:

- **블로킹 없는 순수 상태 머신**: 플레이어 입력 대기는 중단된 스레드가 아니라 타입이 지정된 값(`Decision`)으로 표현됩니다.
- **재개 가능한 이벤트 도중 일시 중단(`suspend.rs`)**: 해결 도중 플레이어의 선택이 필요한 대체 효과와 동시 일괄 이동이 부분 상태를 노출하지 않고 깔끔하게 일시 중단되었다가 결정론적으로 재개됩니다.
- **합법적 행동의 단일 진실 공급원**: `legal_actions()`가 유일한 권위이며, UI와 AI가 규칙을 추측할 필요가 없습니다.
- **권위적 검증**: 제출된 모든 `Action`은 호출자를 신뢰하지 않고 엔진이 직접 검증합니다.
- **마이크로초 단위 복제 및 정확한 리플레이**: Copy-on-Write 상태(`Arc`)를 통해 전체 `Game`을 **4.84 µs** 만에 복제하므로 트리 탐색, 선행 탐색, 되돌리기, 록스텝 네트워크 플레이에 적합합니다.
- **좌석별 정보 모델**: `view_for(seat)`가 상대방의 손, 확인되지 않은 서고 카드, 뒷면 지속물을 엄격하게 마스킹합니다.

## 포맷 커버리지 및 종합 규칙

### 포맷별 커버리지 (번들 MIT 카드 라이브러리)

MTGJSON 포맷 적법성 기준 직접 측정(범위 내 번들 스크립트 `34,778 / 34,778`개 **0 오류**로 깔끔하게 컴파일):

| 포맷 | 플레이 가능 MIT 카드 | 적법 카드 풀 | 커버리지 |
|---|---:|---:|---:|
| **Pauper** | 10,697 | 10,727 | **99.7%** |
| **Modern** | 22,194 | 22,262 | **99.7%** |
| **Legacy** | 31,229 | 31,463 | **99.3%** |
| **Vintage** | 31,298 | 31,532 | **99.3%** |
| **Commander** | 31,344 | 31,620 | **99.1%** |
| **Pioneer** | 14,591 | 14,628 | **99.7%** |
| **Standard** | 4,684 | 4,701 | **99.6%** |
| **Brawl** | 15,362 | 15,500 | **99.1%** |

### 종합 규칙 구현 매트릭스

| CR 영역 | 구현 하이라이트 |
|---|---|
| **턴 구조 및 우선권 (500–514, 117)** | 모든 단계 및 페이즈, 추가 턴, 건너뛰는 단계, APNAP 우선권 넘기기, 정리 단계 손 크기 및 상황 기반 행동 루프 |
| **스택 및 발동 (601–608)** | 전체 601.2 절차(모드, 목표, 분배, 변수 X, 비용 감소/증가, 소집/파헤치기/즉석, 취소 시 롤백) |
| **지속 효과 레이어 (613)** | 레이어 1–7d, 타임스탬프, 의존성 해결, 모든 영역의 특성 정의 능력(CDA), 뒷면/복사/변이 상호작용 |
| **대체 및 방지 효과 (614–616)** | 영향받는 플레이어의 616 순서 지정, 자기 대체, 이벤트 도중 중단(`suspend.rs`)을 통한 전장 진입(ETB) 선택, 피해 재지정 |
| **격발 능력 및 마지막 알려진 정보 (603, 608.2h)** | Intervening-if 절, 지연 및 반사 격발, APNAP 스택 쌓기, 영역 이동 및 분리를 넘나드는 완전한 마지막 알려진 정보(LKI) |
| **전투 및 피해 (506–511)** | 다중 방어자 순서 지정, 돌진/치명타 초과 피해, 선제공격/이단공격, 사주, 공격 강제/방어 강제 요구사항 |
| **상황 기반 행동 (704)** | 전설 규칙, 치명적 피해, 방어력 0, 플레인즈워커 충성도, 서사시 희생, 마법진/장비 분리, 토큰 정리 |
| **포맷 및 서브시스템 (901–906)** | 1v1, 다인전 난투(FFA), 쌍두 거인전, 커맨더(세금, 파트너, 커맨더 피해), 브롤, 던전 및 주도권, 군주, 반지, 낮/밤, 플레인체이스, 뱅가드 |

## 벤치마크

<p align="center">
  <img src="../assets/benchmarks.svg" alt="SA-engine Benchmarks" width="900" />
</p>

로컬 재현 명령: `cargo run --release --example perf -- cards/cardsfolder`

| 지표 | 측정값 (단일 CPU 코어, release) | 비고 |
|---|---|---|
| `Game::clone()` (134개 오브젝트) | **4.84 µs** (~206,000 /s) | MCTS / 선행 탐색에 적합 |
| 의사결정 처리량 | **16,755 decisions/sec** | 61.0초 동안 1,022,274 스텝 (~59.7 µs/스텝) |
| 무작위 합법 전체 게임 | **33 games/sec** | 2,000회 완전한 게임, 바이트 단위 결정론적 |
| 무작위 합법 전체 게임(24스레드) | **~400 games/sec** | 단순한 덱, `examples/bench.rs` |
| 전체 카드 풀 컴파일 | **5.27 s** (~6,600 cards/sec) | 34,778 / 34,778 번들 MIT 카드 통과 (100.0%) |

### 다른 엔진과의 비교

<p align="center">
  <img src="../assets/engine-comparison.svg" alt="Magic rules engines compared: cards, speed, formats" width="900" />
</p>

SA-engine은 24스레드 CPU에서 초당 약 **400판**의 무작위 게임을 끝까지 진행합니다. [`examples/bench.rs`](../../crates/mtg-engine/examples/bench.rs)로 단순한 덱을 사용해 측정했으며, 모든 결정이 공개 API를 거치고 생략한 단계는 없습니다. 다른 엔진의 속도는 제3자가 측정한 값이며 직접 다시 측정하지는 않았습니다. 컴퓨터, 덱, 스레드 수가 서로 다르므로 참고용으로만 보세요. 출처: [`engines.json`](../benchmarks/engines.json).

재현 방법(스레드 확장 포함):

```bash
cargo run --release --example bench -- --threads 1,8,24
```

## 빠른 시작

### 네이티브 (Rust)

사전 요구사항: [Rust](https://rustup.rs/) (stable) 및 git.

```bash
git clone https://github.com/smallchao/SA-engine.git
cd SA-engine

# Play a full game between two simple players using the bundled MIT card library (cards/)
cargo run --example quickstart
```

### 브라우저 (인터랙티브 WebAssembly 테이블)

[`demo/`](../../demo)는 온디맨드 Scryfall 카드 아트, 실시간 페이즈 레일, 스택 오버레이, 호버 카드 확대경, 결정론적 시드 선택기, 그리고 원본 `Decision`, `legal_actions()`, `Event` 스트림, `view_for(seat)` JSON을 실시간으로 표시하는 접이식 **Live Engine Inspector**를 갖춘 완전한 React + WebAssembly 인터랙티브 테이블입니다:

```bash
cd demo
npm install
npm run cards       # packs demo decks from ../cards/cardsfolder
npm run wasm        # builds ../wasm (requires: rustup target add wasm32-unknown-unknown)
npm run dev
```

## 임베딩 및 프로토콜

<p align="center">
  <img src="../assets/decision-loop.svg" alt="The decision loop" width="900" />
</p>

### Rust 임베딩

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

### 타입 지정 JSON 프로토콜 (`Decision` → `Action` → `Event[]`)

엔진 경계를 넘나드는 모든 데이터는 JSON으로 깔끔하게 직렬화됩니다 (네이티브 FFI, WebSocket, WebAssembly 지원):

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

### WebAssembly 브리지 (~150줄, `wasm-bindgen` 없음)

```ts
await initEngine('./');
engine.load(cardsText);
const { state } = engine.newGame([redDeck, greenDeck], 42);
const next = engine.act({ kind: 'pass' });
```

### Python

에이전트와 탐색을 위한 네이티브 바인딩입니다. 결정, 행동, 이벤트는 JSON 프로토콜과 같은 형태의 딕셔너리이며, 게임 전체를 GIL을 해제한 네이티브 스레드에서 실행할 수 있습니다.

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

API, 예제, 테스트: [`python/`](../../python/).

### 클린룸 카드 스크립트 예시 (`cards/cardsfolder/l/lightning_bolt.txt`)

```ini
Name:Lightning Bolt
ManaCost:R
Types:Instant
A:SP$ DealDamage | ValidTgts$ Any | NumDmg$ 3 | SpellDescription$ Lightning Bolt deals 3 damage to any target.
Oracle:Lightning Bolt deals 3 damage to any target.
```

### 12가지 전체 Decision 종류

| Decision | 응답 방식 |
|---|---|
| `Priority` | `legal_actions()` 중 하나: 패스, 대지 내려놓기, 발동, 활성화 |
| `DeclareAttackers` / `DeclareBlockers` | 공격자 → 방어 대상 쌍 / 방어자 → 공격자 쌍 |
| `PickCards` / `PickTargets` / `PickOptions` | `min..=max` 범위 내 선택된 카드 / 목표 / 옵션 인덱스 |
| `PickNumber` | 정수 (X, 지불할 생명점 등) |
| `Arrange` | 더미로 나눈 카드 (점술, 감시, 서고 맨 위 순서) |
| `Allocate` | 목표별 배분량 (전투 피해, 분배 피해, 카운터) |
| `NameCard` | 카드 이름 |
| `Mulligan` | 유지 (서고 맨 아래로 보낼 카드 포함) 또는 멀리건 |
| `GameOver` | 없음; 게임이 종료됨 |

완전한 실행 가능 예제는 [`crates/mtg-engine/examples/quickstart.rs`](../../crates/mtg-engine/examples/quickstart.rs)를 참고하세요.

## 아키텍처

<p align="center">
  <img src="../assets/architecture.svg" alt="SA-engine architecture" width="900" />
</p>

### 워크스페이스 크레이트

| 크레이트 | 설명 |
|---|---|
| `mtg-engine` | 규칙 엔진: 카드 컴파일러, 순수 게임 상태 머신, 정보 모델, 시나리오 |
| `mtg-meter` | 성능 회귀 검사를 위한 결정론적 정렬 맵 및 작업 카운터 |
| `sa-engine-wasm` | WebAssembly 타깃을 위한 최소 ~150줄 JSON C-ABI 브리지 |

의존성 흐름: `mtg-meter ← mtg-engine ← 사용자 코드 / sa-engine-wasm`

### 모듈 맵 (`crates/mtg-engine/src`)

각 규칙 도메인은 `card/` 하위의 컴파일 계층(텍스트 스크립트 → 타입 지정 `CardDef`)과 크레이트 루트의 규칙 계층(`Game` 대상 실행)으로 나뉩니다:

| 도메인 | 컴파일 | 규칙 |
|---|---|---|
| 게임 상태, 메인 루프, 이벤트 파이프라인, SBA | | `state` `engine` `pipeline` `events` `sba` |
| 이벤트 도중 중단 및 리플레이 복구 | | `suspend` `simul` `loops` |
| 의사결정, 정보 모델, 좌석별 뷰 | | `decision` `interact` `knowledge` `view` |
| 순서 제어: APNAP, 타임스탬프, 레이어 의존성, 616 | | `order` |
| 발동, 비용, 비용 수정자, 마나 | `card::cost` `card::activated` | `casting` `mana` |
| 필터 및 목표 | `card::filter` `card::slot` | `filter` |
| 효과 및 해결 | `card::ability` `card::effects` | `resolve` `effects` |
| 정적 능력 및 레이어 (613) | `card::statics` | `statics` |
| 격발 능력 및 대체 효과 | `card::trigger` `card::replacement` | `triggers` `replacement` |
| 전투 및 피해 배정 | | `combat` `allocate` |
| 키워드 (702) 및 포맷 (901–906) | `card::keyword` `card::seat` | `keywords` `seat` |

### 프로젝트 구조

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
├── python/                 # Python 바인딩(PyO3), 예제, 테스트
├── demo/                   # React + WASM interactive browser table & inspector
└── docs/
    ├── assets/             # SVG diagrams
    ├── i18n/               # full-parity multilingual READMEs (JA, KO, DE, FR, ES)
    └── 开发者/引擎/          # design notes, scenario format, rule specs
```

## SA-engine 기반 프로젝트

SA-engine은 오프라인 AI, 솔로 RPG/로그라이크 모드, 드래프트/실드, 온라인 멀티플레이어를 지원하는 크로스 플랫폼 매직: 더 개더링 시뮬레이터 **Solo Arcanum**(Windows, macOS, Linux, Android)의 핵심 규칙 엔진으로 실전 검증되었습니다.

## 개발

```bash
cargo build --all-targets
cargo test
cargo run --release --bin card-coverage -- cards/cardsfolder            # full card-pool coverage
cargo run --release --example fuzz -- cards/cardsfolder 100             # 100 random games, invariants checked
cargo run --release --example perf -- cards/cardsfolder                 # clone & throughput benchmarks
```

코드 주석과 설계 문서는 중국어로 작성되어 있습니다. 모든 언어의 이슈와 풀 리퀘스트를 환영합니다.

## FAQ

**SA-engine은 Forge와 관련이 있나요?**  
아니요. SA-engine은 Rust로 처음부터 독립적으로 작성되었습니다. 카드 스크립트 문법은 매직 시뮬레이터 생태계에서 익숙한 표기 관례를 따르지만, `cards/` 아래에 번들된 모든 카드 스크립트는 공식 오라클 텍스트와 종합 규칙을 바탕으로 대규모 클린룸 프로세스를 통해 독자적으로 작성되었으며 MIT 라이선스로 배포됩니다.

**Wizards of the Coast의 공식 제품인가요?**  
아니요. SA-engine은 팬 콘텐츠 정책에 따라 허용되는 비공식 팬 콘텐츠이며, Wizards의 승인이나 보증을 받지 않았습니다. 사용된 자료의 일부는 Wizards of the Coast의 자산입니다. ©Wizards of the Coast LLC. 이 저장소에는 카드 이미지나 독점 클라이언트 자산이 전혀 포함되어 있지 않습니다.

## 참고 자료

- [Magic: The Gathering Comprehensive Rules](https://magic.wizards.com/en/rules): 이 엔진이 구현하는 공식 규칙 명세.

## 라이선스

엔진 소스 코드와 번들 클린룸 카드 스크립트(`cards/`) 모두 [MIT](../../LICENSE) 라이선스가 적용됩니다. 자세한 내용은 [NOTICE](../../NOTICE)를 참조하세요.
