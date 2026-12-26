<p align="center">
  <img src="docs/assets/banner.svg" alt="SA-engine" width="900" />
</p>

<p align="center">
  <strong>用 Rust 编写的独立万智牌综合规则引擎——开箱自带 34,700+ 洁净室 MIT 牌张脚本。只管规则：不带 AI，不带界面。</strong>
</p>

<p align="center">
  <img src="https://img.shields.io/badge/license-MIT-c99a3e?style=for-the-badge" alt="许可证：MIT" />
  <img src="https://img.shields.io/badge/rust-stable-1d2532?style=for-the-badge&logo=rust" alt="Rust stable" />
  <img src="https://img.shields.io/badge/cards-34%2C700%2B%20MIT-2e5a44?style=for-the-badge" alt="34,700+ MIT 牌脚本" />
  <img src="https://img.shields.io/badge/pauper-98.2%25-3b6e52?style=for-the-badge" alt="Pauper 98.2%" />
  <img src="https://img.shields.io/badge/games-deterministic-46536a?style=for-the-badge" alt="确定性" />
  <img src="https://img.shields.io/badge/wasm-ready-654ff0?style=for-the-badge&logo=webassembly&logoColor=white" alt="支持 WebAssembly" />
</p>

<p align="center">
  <a href="README.md">English</a> ·
  <strong>简体中文</strong> ·
  <a href="docs/i18n/README.ja.md">日本語</a> ·
  <a href="docs/i18n/README.ko.md">한국어</a> ·
  <a href="docs/i18n/README.de.md">Deutsch</a> ·
  <a href="docs/i18n/README.fr.md">Français</a> ·
  <a href="docs/i18n/README.es.md">Español</a>
</p>

<p align="center">
  <a href="#快速开始">快速开始</a> ·
  <a href="#赛制覆盖率与综合规则">覆盖率与规则</a> ·
  <a href="#性能测算">性能测算</a> ·
  <a href="#接入指南与协议示例">接入与协议</a> ·
  <a href="#架构设计">架构设计</a> ·
  <a href="#常见问题">常见问题</a>
</p>

---

**SA-engine** 用 Rust 将威世智《万智牌综合规则》实现为纯确定性状态机。你给它牌脚本和玩家动作，它推进对局并返回下一个带类型的 `Decision` 与有序 `Event` 流。引擎内部没有 AI、没有渲染、没有网络代码——无论是 React/WebAssembly 浏览器牌桌、原生跨平台客户端、权威联机服务器、规则回归测试，还是强化学习 / MCTS 树搜索循环，都能干净接入。

本仓库开箱自带 **34,778 张洁净室独立编写的牌张脚本与 916 个衍生物/地城脚本**（`cards/`），与引擎本体一同按 **MIT** 许可开源。克隆后一条命令即可完整打完一局。

## 为什么重新写一个引擎

很多万智牌引擎是和界面、AI 一起长大的：规则代码阻塞在输入线程上，半截局面漏到屏幕里，「此刻能做什么」在三处各自实现并逐渐漂移。SA-engine 从反方向设计：

- **纯状态机，永不阻塞**：等玩家回答只是一个强类型值（`Decision`），而不是挂起的线程；
- **事件中途挂起与回放恢复（`suspend.rs`）**：替代效应与同步批量换区中途需要玩家做选择时，引擎挂起并精准恢复，绝不泄露半截状态；
- **合法动作唯一出处**：`legal_actions()` 是唯一权威，前端和 AI 无需重复实现规则；
- **权威校验**：每次提交的 `Action` 均由引擎校验，不信任调用方；
- **微秒级克隆与精确回放**：基于 `Arc` 写时复制，**4.84 µs** 克隆整局 `Game`，天然支持树搜索、预判推演、撤销与帧同步联机；
- **按座位隐藏信息模型**：`view_for(seat)` 严格对对手手牌、未看过的牌库顶牌和面朝下永久物脱敏。

## 赛制覆盖率与综合规则

### 主流赛制覆盖率（自带 MIT 牌脚本库）

按 MTGJSON 各赛制合法牌池实测（`34,778 / 34,778` 赛制内自带脚本 **100.0% 编译通过，0 报错**）：

| 赛制 | 已实现 MIT 牌数 | 赛制合法总数 | 覆盖率 |
|---|---:|---:|---:|
| **Pauper（铁牌）** | 10,539 | 10,734 | **98.2%** |
| **Modern（摩登）** | 21,327 | 22,318 | **95.6%** |
| **Legacy（薪传）** | 30,120 | 31,532 | **95.5%** |
| **Vintage（特选）** | 30,188 | 31,602 | **95.5%** |
| **Commander（指挥官）** | 30,153 | 31,690 | **95.1%** |
| **Pioneer（先驱）** | 13,869 | 14,670 | **94.5%** |
| **Standard（标准）** | 4,430 | 4,721 | **93.8%** |
| **Brawl（争锋）** | 14,363 | 15,548 | **92.4%** |

### 综合规则（CR）能力矩阵

| 规则领域 | 实现亮点 |
|---|---|
| **回合结构与优先权（500–514, 117）** | 完整阶段与步骤、额外回合、跳过步骤、APNAP 优先权传递、清除步骤手牌上限与状态动作循环 |
| **堆叠与施放流程（601–608）** | 完整 601.2 流程（选模式、目标、分配、宣告 X、费用增减、召集/掘穴/即兴、付费取消回滚） |
| **持续效应层级（613）** | 1–7d 层完整结算、时间戳、依赖关系排序、全区域特征定义异能、面朝下/复制/突变层级交互 |
| **替代与防止效应（614–616）** | 受影响牌手按 616 选序、自替代效应、进场中途挂起提问（`suspend.rs`）、伤害重定向 |
| **触发与最后已知信息（603, 608.2h）** | 中间 if 复核、延迟触发与反射触发、APNAP 排堆叠、跨区与解附完整 LKI 回头看 |
| **战斗与伤害分配（506–511）** | 多阻挡排序、践踏/死触超出伤害、先攻/连击、激怒、必须攻击与必须阻挡约束 |
| **状态动作（704）** | 传奇规则、致命伤害、0 防御力、鹏洛客忠诚归零、传纪牺牲、灵气/武具解附、衍生物清理 |
| **赛制与子系统（901–906）** | 1v1、多人混战、双头巨人、指挥官（税/同伴/统帅伤害）、Brawl、地城与先手、君主、魔戒、昼夜、时空竞逐、先锋化身 |

## 性能测算

<p align="center">
  <img src="docs/assets/benchmarks.svg" alt="SA-engine 性能基准" width="900" />
</p>

本地复现：`cargo run --release --example perf -- cards/cardsfolder`

| 指标 | 实测结果（单核 Release） | 说明 |
|---|---|---|
| `Game::clone()`（134 个对象） | **4.84 µs**（约 20.6 万次/秒） | 适合 MCTS / 前瞻分支推演 |
| 决策吞吐量 | **16,755 决策/秒** | 61.0 秒跑完 1,022,274 步（约 59.7 µs/步） |
| 随机合法整局对打 | **33 局/秒** | 连续 2,000 局完赛，逐字节确定性 |
| 随机合法整局对打（24 线程） | **~400 局/秒** | 简单套牌，`examples/bench.rs` |
| 全卡池脚本编译 | **5.27 秒**（约 6,600 张/秒） | 34,778 / 34,778 自带 MIT 牌脚本 100.0% 通过 |

### 与其他引擎对比

<p align="center">
  <img src="docs/assets/engine-comparison.svg" alt="Magic rules engines compared: cards, speed, formats" width="900" />
</p>

SA-engine 在 24 线程的 CPU 上每秒约跑 **400 局完整的随机对局**，由 [`examples/bench.rs`](crates/mtg-engine/examples/bench.rs) 用简单套牌实测：双方随机出招，每个决定都走公开接口，不跳步。其他引擎的速度来自第三方测试，我们没有复测；机器、套牌和线程数各不相同，仅供参考。来源见 [`engines.json`](docs/benchmarks/engines.json)。

自己复现（含多线程扩展）：

```bash
cargo run --release --example bench -- --threads 1,8,24
```

## 快速开始

### 本地运行（Rust）

需要 [Rust](https://rustup.rs/)（stable）和 git。

```bash
git clone https://github.com/smallchao/SA-engine.git
cd SA-engine

# 使用仓库自带的 MIT 牌脚本库（cards/）完整打完一局
cargo run --example quickstart
```

### 浏览器试玩（交互式 WebAssembly 牌桌）

[`demo/`](demo) 是一个完整的 React + WebAssembly 交互牌桌，支持 Scryfall 按需卡图、阶段进度条、堆叠浮层、悬停看牌、确定性种子复现，以及可折叠的**实时引擎检视器**（直接观察每一步的 `Decision`、`legal_actions()`、`Event` 流与 `view_for(seat)` 脱敏 JSON）：

```bash
cd demo
npm install
npm run cards       # 从 ../cards/cardsfolder 打包演示套牌
npm run wasm        # 编译 ../wasm（需先执行 rustup target add wasm32-unknown-unknown）
npm run dev
```

## 接入指南与协议示例

<p align="center">
  <img src="docs/assets/decision-loop.svg" alt="决策循环" width="900" />
</p>

### Rust 接入

```rust
use std::sync::Arc;
use mtg_engine::db::CardLibrary;
use mtg_engine::{CardDb, Decision, Game, PlayerId, Zone};

let mut db = CardDb::from_dir("cards/cardsfolder");
let bolt = db.get("Lightning Bolt")?;              // 引擎跑不了的牌在这里立刻报错

let mut g = Game::new(2, 42);                       // 两人局，确定性种子 42
g.set_card_library(Arc::new(CardLibrary::new(db)));
g.create_card(PlayerId(0), bolt, Zone::Library);
// 放好双方牌库……
g.start(PlayerId(0), 7);

while g.game_over.is_none() {
    let d = g.pending();                            // 带类型的 Decision
    let who = d.player().unwrap();
    let action = match d {
        Decision::Priority { player } => g.legal_actions(player)[0].clone(),
        _ => mtg_engine::scenario::default_answer(&g).unwrap().1,
    };
    let events = g.submit(who, action)?;            // 有序 Vec<Event>
}
```

### 类型化 JSON 协议（`Decision` → `Action` → `Event[]`）

跨引擎边界的一切数据均原生序列化为 JSON（原生 FFI、WebSocket 或 WebAssembly 通用）：

```json
// 1. 引擎通过 pending() / view_for(seat) 提问：
{ "kind": "priority", "player": 0 }

// 2. 调用方从 legal_actions(0) 挑选动作并 submit()：
{ "kind": "cast", "card": 14, "choices": { "targets": [[{ "player": 1 }]] } }

// 3. 引擎返回按顺序发生的 Event[]：
[
  { "kind": "spellCast", "player": 0, "card": 14, "targets": [[{ "player": 1 }]] },
  { "kind": "damage", "source": 14, "target": { "player": 1 }, "amount": 3 },
  { "kind": "lifeChanged", "player": 1, "delta": -3, "life": 17 }
]
```

### WebAssembly 胶水调用（~150 行，无需 `wasm-bindgen`）

```ts
await initEngine('./');
engine.load(cardsText);
const { state } = engine.newGame([redDeck, greenDeck], 42);
const next = engine.act({ kind: 'pass' });
```

### Python 接口

给智能体和搜索用的原生接口。决定、动作、事件都是普通字典，格式与 JSON 协议相同；整局对打可以放开 GIL，在原生线程上跑。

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

接口说明、示例与测试见 [`python/`](python/)。

### 洁净室牌脚本示例（`cards/cardsfolder/l/lightning_bolt.txt`）

```ini
Name:Lightning Bolt
ManaCost:R
Types:Instant
A:SP$ DealDamage | ValidTgts$ Any | NumDmg$ 3 | SpellDescription$ Lightning Bolt deals 3 damage to any target.
Oracle:Lightning Bolt deals 3 damage to any target.
```

### 全部 12 种问题类型

| 问题类型（`Decision`） | 回答方式（`Action`） |
|---|---|
| `Priority` | `legal_actions()` 中的一项：让过、下地、施放、起动 |
| `DeclareAttackers` / `DeclareBlockers` | 进攻者 → 被攻击方 / 阻挡者 → 进攻者 |
| `PickCards` / `PickTargets` / `PickOptions` | 在 `min..=max` 范围内选择牌 / 目标 / 选项下标 |
| `PickNumber` | 一个整数（X、要支付的生命……） |
| `Arrange` | 将牌分成几堆（占卜、刺探、牌库顶排序） |
| `Allocate` | 按目标分配数值（战斗伤害、分配伤害、指示物） |
| `NameCard` | 一个牌名 |
| `Mulligan` | 留手（连同放回牌库底的牌）或调度 |
| `GameOver` | 无需回答，对局已结束 |

完整可运行示例见 [`crates/mtg-engine/examples/quickstart.rs`](crates/mtg-engine/examples/quickstart.rs)。

## 架构设计

<p align="center">
  <img src="docs/assets/architecture.svg" alt="SA-engine 架构" width="900" />
</p>

### Workspace 结构

| Crate | 说明 |
|---|---|
| `mtg-engine` | 规则引擎：牌脚本编译器、纯对局状态机、知识模型、场景测试 |
| `mtg-meter` | 遍历顺序固定的确定性哈希表，以及性能回归工作量计数器 |
| `sa-engine-wasm` | 面向 WebAssembly 目标的 ~150 行极简 JSON C-ABI 桥接层 |

依赖方向：`mtg-meter ← mtg-engine ← 你的代码 / sa-engine-wasm`

### 模块地图（`crates/mtg-engine/src`）

每个规则领域拆成两半：`card/` 下是编译层（文本脚本 → 强类型 `CardDef`），根下同名模块是规则层（对着 `Game` 执行）：

| 规则领域 | 编译层 | 规则层 |
|---|---|---|
| 对局状态、主循环、事件管线、状态动作 | | `state` `engine` `pipeline` `events` `sba` |
| 事件中途挂起与回放恢复 | | `suspend` `simul` `loops` |
| 决策、知识模型、按座位脱敏视图 | | `decision` `interact` `knowledge` `view` |
| 顺序：APNAP、时间戳、层依赖、616 | | `order` |
| 施放、费用、费用增减、法术力 | `card::cost` `card::activated` | `casting` `mana` |
| 筛选器与目标 | `card::filter` `card::slot` | `filter` |
| 效果与结算 | `card::ability` `card::effects` | `resolve` `effects` |
| 静态异能与层（613） | `card::statics` | `statics` |
| 触发式异能与替代效应 | `card::trigger` `card::replacement` | `triggers` `replacement` |
| 战斗与伤害分配 | | `combat` `allocate` |
| 关键字（702）与赛制子系统（901–906） | `card::keyword` `card::seat` | `keywords` `seat` |

### 目录布局

```
SA-engine/
├── crates/
│   ├── mtg-engine/
│   │   ├── src/            # 引擎（card/ = 编译层，根下 = 规则层）
│   │   ├── src/bin/        # card-coverage、card-index、scenario-run
│   │   ├── examples/       # quickstart、fuzz、bench、perf、loadcheck
│   │   ├── tests/          # 纯单元测试（MIT）
│   │   └── data/           # 编译器使用的类别清单
│   └── mtg-meter/          # 确定性映射与工作量计数
├── cards/                  # 34,778 洁净室牌脚本与 916 衍生物/地城（MIT）
├── wasm/                   # WebAssembly JSON 桥接
├── python/                 # Python 接口（PyO3）、示例与测试
├── demo/                   # React + WASM 交互式浏览器牌桌与检视器
└── docs/
    ├── assets/             # SVG 架构与基准图
    ├── i18n/               # 同等深度多语言 README（JA、KO、DE、FR、ES）
    └── 开发者/引擎/          # 引擎设计、场景格式、规则规格
```

## 生产案例（Powered by SA-engine）

SA-engine 作为核心规则引擎，已在跨平台万智牌客户端 **独弈（Solo Arcanum）**（Windows / macOS / Linux / Android）中经受大规模实战检验，完整支撑离线 AI、单人冒险/爬塔、轮抓现开与在线联机。

## 开发与验证

```bash
cargo build --all-targets
cargo test
cargo run --release --bin card-coverage -- cards/cardsfolder            # 全卡池编译覆盖率
cargo run --release --example fuzz -- cards/cardsfolder 100             # 随机打 100 局，检查不变量
cargo run --release --example perf -- cards/cardsfolder                 # 克隆与整局吞吐基准
```

代码注释与设计文档以中文编写，欢迎使用任何语言提交 issue 与 PR。

## 常见问题

**SA-engine 和 Forge 有什么关系？**  
没有关系。SA-engine 是用 Rust 从零独立编写的规则引擎；卡牌脚本仅在语法格式上参考了万智牌模拟器生态的通用写法，仓库自带的 `cards/` 牌张脚本全部基于官方牌面描述与《综合规则》通过大规模洁净室独立编写，并与引擎本体一同以 MIT 协议开源。

**这是威世智（Wizards of the Coast）的官方项目吗？**  
不是。SA-engine 是依据威世智《粉丝内容政策》制作的非官方粉丝作品，未经威世智认可或赞助。万智牌（Magic: The Gathering）及其相关名称归 Wizards of the Coast LLC 所有。本仓库不含任何卡图或专有客户端资源。

## 参考

- [万智牌综合规则](https://magic.wizards.com/en/rules)：本引擎实现的规则规格。

## 许可证

引擎代码与自带洁净室牌张脚本库（`cards/`）均按 [MIT](LICENSE) 许可开源，见 [NOTICE](NOTICE)。
