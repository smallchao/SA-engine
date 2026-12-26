<p align="center">
  <img src="../assets/banner.svg" alt="SA-engine" width="900" />
</p>

<p align="center">
  <strong>Rust製の独立したマジック：ザ・ギャザリング総合ルールエンジン — 34,700枚以上のクリーンルームMITカードスクリプトを同梱。ルール専用：AIなし、UIなし。</strong>
</p>

<p align="center">
  <img src="https://img.shields.io/badge/license-MIT-c99a3e?style=for-the-badge" alt="ライセンス: MIT" />
  <img src="https://img.shields.io/badge/rust-stable-1d2532?style=for-the-badge&logo=rust" alt="Rust stable" />
  <img src="https://img.shields.io/badge/cards-34%2C700%2B%20MIT-2e5a44?style=for-the-badge" alt="34,700+ MITカード" />
  <img src="https://img.shields.io/badge/pauper-98.2%25-3b6e52?style=for-the-badge" alt="Pauper 98.2%" />
  <img src="https://img.shields.io/badge/games-deterministic-46536a?style=for-the-badge" alt="決定論的" />
  <img src="https://img.shields.io/badge/wasm-ready-654ff0?style=for-the-badge&logo=webassembly&logoColor=white" alt="WebAssembly対応" />
</p>

<p align="center">
  <a href="../../README.md">English</a> ·
  <a href="../../README.zh-CN.md">简体中文</a> ·
  <strong>日本語</strong> ·
  <a href="README.ko.md">한국어</a> ·
  <a href="README.de.md">Deutsch</a> ·
  <a href="README.fr.md">Français</a> ·
  <a href="README.es.md">Español</a>
</p>

<p align="center">
  <a href="#クイックスタート">クイックスタート</a> ·
  <a href="#カバレッジと総合ルール">カバレッジと総合ルール</a> ·
  <a href="#ベンチマーク">ベンチマーク</a> ·
  <a href="#組み込みとプロトコル">組み込みとプロトコル</a> ·
  <a href="#アーキテクチャ">アーキテクチャ</a> ·
  <a href="#faq">FAQ</a>
</p>

---

**SA-engine** は、*マジック：ザ・ギャザリング* 総合ルール（Comprehensive Rules）を Rust で純粋かつ決定論的なステートマシンとして実装したエンジンです。カードスクリプトとプレイヤーのアクションを渡すと、ゲームを進行させて次の型付き `Decision` と順序付き `Event` ストリームを返します。内部に AI・レンダラー・ネットワーク処理は一切含まれていないため、React/WebAssembly ブラウザ対戦卓、ネイティブのデスクトップ/モバイルクライアント、権威型マルチプレイヤーサーバー、ルールテストハーネス、あるいは強化学習 / MCTS 探索ループのいずれにも等しく容易に組み込めます。

リポジトリには **34,778枚のクリーンルーム独自カードスクリプトと916種のトークン/ダンジョンスクリプト** が `cards/` に標準同梱されており、エンジン本体とともに **MIT** ライセンスで提供されます。クローン後、1コマンドでフルゲームを実行できます。

## なぜ SA-engine なのか

多くのマジック用エンジンは UI や AI と密結合したまま成長してきました。その結果、ルール処理が入力スレッドでブロックされ、解決途中の状態が画面に漏れ出し、「このプレイヤーが今できること」が3箇所で重複実装されて徐々に乖離してしまいます。SA-engine は正反対のアプローチから設計されています：

- **決してブロックしない純粋ステートマシン**：プレイヤーの入力待ちはスレッドの中断ではなく、型付きの値（`Decision`）として表現されます。
- **再開可能なイベント途中中断（`suspend.rs`）**：解決途中でプレイヤーの選択を必要とする置換効果や同時一括移動が、途中状態を漏らすことなくクリーンに一時停止し、決定論的に再開されます。
- **合法アクションの単一情報源**：`legal_actions()` が唯一の権威であり、UI や AI がルールを推測する必要はありません。
- **権威的な検証**：提出されたすべての `Action` は呼び出し元を信頼せずエンジン側で厳密に検証されます。
- **マイクロ秒単位のクローンと厳密なリプレイ**：コピーオンライト状態（`Arc`）により、`Game` 全体を **4.84 µs** でクローンでき、木探索、先読み、アンドゥ、ロックステップ通信対戦に最適です。
- **シート別知識モデル**：`view_for(seat)` が対戦相手の手札、未確認のライブラリー、裏向きのパーマネントを厳格にマスクします。

## カバレッジと総合ルール

### フォーマット別カバレッジ（同梱 MIT カードライブラリ）

MTGJSON のフォーマット適正リストに対して直接計測（対象となる同梱スクリプト `34,778 / 34,778` 枚が **0 エラー** でクリーンにコンパイル）：

| フォーマット | プレイ可能 MIT カード数 | 適正プール | カバレッジ |
|---|---:|---:|---:|
| **Pauper** | 10,697 | 10,727 | **99.7%** |
| **Modern** | 22,194 | 22,262 | **99.7%** |
| **Legacy** | 31,229 | 31,463 | **99.3%** |
| **Vintage** | 31,298 | 31,532 | **99.3%** |
| **Commander** | 31,344 | 31,620 | **99.1%** |
| **Pioneer** | 14,591 | 14,628 | **99.7%** |
| **Standard** | 4,684 | 4,701 | **99.6%** |
| **Brawl** | 15,362 | 15,500 | **99.1%** |

### 総合ルール対応マトリクス

| CR 領域 | 実装ハイライト |
|---|---|
| **ターン構造と優先権 (500–514, 117)** | 全ステップ＆フェイズ、追加ターン、スキップされるステップ、APNAP 優先権パス、クリンナップの手札上限＆状況起因処理ループ |
| **スタックと唱える手順 (601–608)** | 完全な 601.2 手順（モード、対象、割り振り、変数 X、コスト増減、召集/探査/即席、キャンセル時のロールバック） |
| **継続的効果の種別 (613)** | 種別 1–7d、タイムスタンプ、依存関係の解決、全領域での特性定義能力（CDA）、裏向き/コピー/変容の相互作用 |
| **置換効果と軽減効果 (614–616)** | 影響を受けるプレイヤーによる 616 適用順選択、自己置換、イベント途中中断（`suspend.rs`）による ETB 選択、ダメージ移し替え |
| **誘発型能力と最後の情報 (603, 608.2h)** | intervening-if 節、遅延誘発＆再帰誘発、APNAP スタック積み、領域移動やはずれを跨ぐ完全な最後の情報（LKI） |
| **戦闘とダメージ (506–511)** | 複数ブロック時の割り振り順、トランプル/接死の余剰ダメージ、先制/二段攻撃、使嗾、攻撃強制/ブロック強制要件 |
| **状況起因処理 (704)** | レジェンド・ルール、致死ダメージ、タフネス 0、プレインズウォーカー忠誠度、英雄譚の生け贄、オーラ/装備品のはずれ、トークン消滅 |
| **フォーマットとサブシステム (901–906)** | 1v1、多人数無差別戦（FFA）、双頭巨人戦、統率者戦（統率者税、共闘、統率者ダメージ）、ブロール、ダンジョン＆イニシアチブ、統治者、指輪、昼/夜、プレインチェイス、ヴァンガード |

## ベンチマーク

<p align="center">
  <img src="../assets/benchmarks.svg" alt="SA-engine Benchmarks" width="900" />
</p>

ローカルでの再現コマンド：`cargo run --release --example perf -- cards/cardsfolder`

| 指標 | 実測値（1 CPU コア・release） | 備考 |
|---|---|---|
| `Game::clone()`（134 オブジェクト） | **4.84 µs**（約 206,000 /s） | MCTS / 先読み探索に最適 |
| 意思決定スループット | **16,755 decisions/sec** | 61.0 秒で 1,022,274 ステップ（約 59.7 µs/ステップ） |
| ランダム合法フルゲーム | **33 games/sec** | 2,000 ゲーム完走、バイト単位で決定論的 |
| ランダム合法フルゲーム（24 スレッド） | **~400 games/sec** | シンプルなデッキ、`examples/bench.rs` |
| 全カードプールコンパイル | **5.27 s**（約 6,600 cards/sec） | 34,778 / 34,778 同梱 MIT カード全通過（100.0%） |

### 他のエンジンとの比較

<p align="center">
  <img src="../assets/engine-comparison.svg" alt="Magic rules engines compared: cards, speed, formats" width="900" />
</p>

SA-engine は 24 スレッドの CPU で毎秒約 **400 ゲーム**のランダム対戦を最後まで実行します。[`examples/bench.rs`](../../crates/mtg-engine/examples/bench.rs) によるシンプルなデッキでの実測で、すべての決定を公開 API 経由で処理し、手順は省略していません。他のエンジンの速度は第三者による計測で、こちらでは再計測していません。マシン、デッキ、スレッド数が異なるため、参考値としてご覧ください。出典：[`engines.json`](../benchmarks/engines.json)。

再現方法（スレッド数による伸びも計測）：

```bash
cargo run --release --example bench -- --threads 1,8,24
```

## クイックスタート

### ネイティブ (Rust)

前提条件：[Rust](https://rustup.rs/)（stable）と git。

```bash
git clone https://github.com/smallchao/SA-engine.git
cd SA-engine

# Play a full game between two simple players using the bundled MIT card library (cards/)
cargo run --example quickstart
```

### ブラウザ（インタラクティブ WebAssembly 対戦卓）

[`demo/`](../../demo) は React + WebAssembly によるフル機能のインタラクティブ対戦卓です。オンデマンドの Scryfall カードアート表示、ライブ・フェイズレール、スタックオーバーレイ、ホバー拡大カードルーペ、決定論的シード選択機能に加え、生の `Decision`、`legal_actions()`、`Event` ストリーム、`view_for(seat)` JSON をリアルタイムに確認できる折りたたみ式 **Live Engine Inspector** を備えています：

```bash
cd demo
npm install
npm run cards       # packs demo decks from ../cards/cardsfolder
npm run wasm        # builds ../wasm (requires: rustup target add wasm32-unknown-unknown)
npm run dev
```

## 組み込みとプロトコル

<p align="center">
  <img src="../assets/decision-loop.svg" alt="The decision loop" width="900" />
</p>

### Rust への組み込み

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

### 型付き JSON プロトコル（`Decision` → `Action` → `Event[]`）

エンジン境界を越えるすべてのデータは JSON へクリーンにシリアライズできます（ネイティブ FFI、WebSocket、WebAssembly 対応）：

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

### WebAssembly ブリッジ（約150行、`wasm-bindgen` 不要）

```ts
await initEngine('./');
engine.load(cardsText);
const { state } = engine.newGame([redDeck, greenDeck], 42);
const next = engine.act({ kind: 'pass' });
```

### Python

エージェントや探索向けのネイティブバインディングです。決定・行動・イベントは JSON プロトコルと同じ形の辞書で、ゲーム全体を GIL を解放したネイティブスレッドで実行できます。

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

API・サンプル・テスト：[`python/`](../../python/)。

### クリーンルーム・カードスクリプト例（`cards/cardsfolder/l/lightning_bolt.txt`）

```ini
Name:Lightning Bolt
ManaCost:R
Types:Instant
A:SP$ DealDamage | ValidTgts$ Any | NumDmg$ 3 | SpellDescription$ Lightning Bolt deals 3 damage to any target.
Oracle:Lightning Bolt deals 3 damage to any target.
```

### 全12種類の Decision

| Decision | 応答内容 |
|---|---|
| `Priority` | `legal_actions()` の1つ：パス、土地プレイ、唱える、起動 |
| `DeclareAttackers` / `DeclareBlockers` | 攻撃者 → 防御者のペア / ブロック者 → 攻撃者のペア |
| `PickCards` / `PickTargets` / `PickOptions` | `min..=max` の範囲で選択されたカード / 対象 / オプション番号 |
| `PickNumber` | 整数値（X の値、支払うライフなど） |
| `Arrange` | 束に分割・並べ替えたカード（占術、諜報、ライブラリー一番上の順番） |
| `Allocate` | 対象ごとの割り振り量（戦闘ダメージ、割り振りダメージ、カウンター） |
| `NameCard` | カード名 |
| `Mulligan` | キープ（ライブラリー底へ戻すカード付き）またはマリガン |
| `GameOver` | なし（ゲーム終了済み） |

実行可能な完全サンプルは [`crates/mtg-engine/examples/quickstart.rs`](../../crates/mtg-engine/examples/quickstart.rs) を参照してください。

## アーキテクチャ

<p align="center">
  <img src="../assets/architecture.svg" alt="SA-engine architecture" width="900" />
</p>

### ワークスペースクレート

| クレート | 説明 |
|---|---|
| `mtg-engine` | ルールエンジン本体：カードコンパイラ、純粋ゲームステートマシン、知識モデル、シナリオ |
| `mtg-meter` | パフォーマンス回帰検査のための決定論的順序付きマップと作業量カウンター |
| `sa-engine-wasm` | WebAssembly ターゲット向けの最小約150行 JSON C-ABI ブリッジ |

依存方向：`mtg-meter ← mtg-engine ← あなたのコード / sa-engine-wasm`

### モジュール構成（`crates/mtg-engine/src`）

各ルール領域は `card/` 配下のコンパイル層（テキストスクリプト → 型付き `CardDef`）と、クレートルートのルール実行層（`Game` 上で実行）に分離されています：

| 領域 | コンパイル層 | ルール層 |
|---|---|---|
| ゲーム状態、メインループ、イベントパイプライン、SBA | | `state` `engine` `pipeline` `events` `sba` |
| イベント途中中断＆リプレイ復帰 | | `suspend` `simul` `loops` |
| 意思決定、知識モデル、シート別ビュー | | `decision` `interact` `knowledge` `view` |
| 順序制御：APNAP、タイムスタンプ、種別依存、616 | | `order` |
| 唱える手順、コスト、コスト修正、マナ | `card::cost` `card::activated` | `casting` `mana` |
| フィルターと対象 | `card::filter` `card::slot` | `filter` |
| 効果と解決 | `card::ability` `card::effects` | `resolve` `effects` |
| 常在型能力と種別 (613) | `card::statics` | `statics` |
| 誘発型能力＆置換効果 | `card::trigger` `card::replacement` | `triggers` `replacement` |
| 戦闘とダメージ割り振り | | `combat` `allocate` |
| キーワード能力 (702) ＆フォーマット (901–906) | `card::keyword` `card::seat` | `keywords` `seat` |

### プロジェクト構造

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
├── python/                 # Python バインディング（PyO3）、サンプル、テスト
├── demo/                   # React + WASM interactive browser table & inspector
└── docs/
    ├── assets/             # SVG diagrams
    ├── i18n/               # full-parity multilingual READMEs (JA, KO, DE, FR, ES)
    └── 开发者/引擎/          # design notes, scenario format, rule specs
```

## SA-engine 採用事例

SA-engine は、オフライン AI、ソロ RPG / ローグライクモード、ドラフト/シールド、オンラインマルチプレイヤーに対応するクロスプラットフォームのマジック：ザ・ギャザリング・シミュレーター **Solo Arcanum**（Windows、macOS、Linux、Android）のコアルールエンジンとして実戦投入されています。

## 開発

```bash
cargo build --all-targets
cargo test
cargo run --release --bin card-coverage -- cards/cardsfolder            # full card-pool coverage
cargo run --release --example fuzz -- cards/cardsfolder 100             # 100 random games, invariants checked
cargo run --release --example perf -- cards/cardsfolder                 # clone & throughput benchmarks
```

コード内コメントおよび設計ノートは中国語で記述されています。Issue およびプルリクエストはどの言語でも歓迎します。

## FAQ

**SA-engine は Forge と関係がありますか？**  
いいえ。SA-engine は Rust でゼロから独立して書かれています。カードスクリプト構文はマジック・シミュレーター界隈で広く親しまれている記法を踏襲していますが、`cards/` に同梱されているすべてのカードスクリプトは公式オラクルテキストおよび総合ルールに基づき、大規模なクリーンルームプロセスで独自に執筆されたものであり、MIT ライセンスの下で公開されています。

**これはウィザーズ・オブ・ザ・コーストの公式製品ですか？**  
いいえ。SA-engine はファンコンテンツ・ポリシーの下で許可された非公式ファンコンテンツであり、ウィザーズ社の承認・推薦を受けたものではありません。使用されている素材の一部はウィザーズ・オブ・ザ・コースト社の財産です。©Wizards of the Coast LLC. 本リポジトリにはカード画像およびプロプライエタリなクライアント資産は一切含まれていません。

## 参考資料

- [Magic: The Gathering Comprehensive Rules](https://magic.wizards.com/en/rules)：本エンジンが実装する公式仕様書。

## ライセンス

エンジン本体のソースコードおよび同梱クリーンルームカードスクリプト（`cards/`）の双方について、[MIT](../../LICENSE) ライセンスで提供されます。詳細は [NOTICE](../../NOTICE) を参照してください。
