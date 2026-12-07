//! 十一种交互里专门的两种：说出牌名、起手调度。

use std::collections::BTreeMap;
use std::sync::Arc;

use crate::card::filter::valid::{Alt, Base, Prop, ValidExpr};
use crate::card::TypeLine;
use crate::decision::{Decision, EngineError};
use crate::events::Event;
use crate::ids::{ObjectId, PlayerId};
use crate::mana::Color;
use crate::state::Game;

/// 全卡池的「牌名 → 牌面」索引：说出牌名时校验回答用。只读每张牌的名字、类别、费用、颜色，不编译脚本。
#[derive(Clone, Debug, Default)]
pub struct NameIndex {
    pub faces: BTreeMap<String, NameFacts>,
    /// 模拟器支持范围内每张牌在对局外的牌名（第一面；分割牌是整张），排好序：随机造牌的候选
    pub pool: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct NameFacts {
    pub types: TypeLine,
    pub colors: Vec<Color>,
    pub mana_value: u32,
    /// 印制的法术力费用（「费用完全相同的牌名」）；分割牌整张的名字没有单一费用，为空
    pub mana_cost: crate::mana::ManaCost,
    /// 双面牌（转化／模式双面）：轮抓的补充包槽位按它挑牌
    pub dfc: bool,
    /// 轮抓用的脚本提示（只从脚本文本读；由牌面定义造的没有）
    pub draft: std::sync::Arc<DraftHints>,
    /// 模拟器支持范围之外（[`crate::db::outside_simulator`]）或引擎读不懂：牌名还能说出，但不进补充包、奖励、系统组的牌
    pub outside: bool,
}

/// 轮抓组牌提示（Forge 的 DeckHints／DeckNeeds／DeckHas／关键字／AI:RemoveDeck:All）。
#[derive(Clone, Debug, Default)]
pub struct DraftHints {
    /// 「这张牌带动别的牌」：`Type$Elf`、`Ability$Token|Sacrifice`、`Color$Red`、`Keyword$Flying`、`Name$X`，多个条件用 & 连
    pub hints: Vec<String>,
    /// 「这张牌需要别的牌」
    pub needs: Vec<String>,
    /// 这张牌自己供应的能力（`Ability$Token`、`Ability$Discard`…）
    pub has: Vec<String>,
    pub keywords: Vec<String>,
    /// `AI:RemoveDeck:All`：Forge 认为 AI 打不好
    pub remove_deck: bool,
    /// 这张牌在套路里扮演的角色（[`role`] 的位），从异能行粗读：爬塔给对手按流派组牌用
    pub roles: u16,
}

/// 索引摘要里记套路角色的行：`Roles:<位>`（脚本里没有这种行，是建索引时折出来的）
pub const ROLES_LINE: &str = "Roles:";

/// 牌的套路角色（[`DraftHints::roles`]）。只看异能行里的 API 名和几个参数，宁漏不错。
pub mod role {
    /// 磨对手的牌库
    pub const MILL: u16 = 1;
    /// 反击咒语
    pub const COUNTER: u16 = 1 << 1;
    /// 解生物（消灭、伤害、放逐、减防、清场）
    pub const REMOVAL: u16 = 1 << 2;
    /// 抓牌
    pub const DRAW: u16 = 1 << 3;
    /// 地落（你的地进战场时触发）
    pub const LANDFALL: u16 = 1 << 4;
    /// 施放瞬间／法术时触发
    pub const SPELLS: u16 = 1 << 5;
    /// 派衍生物
    pub const TOKEN: u16 = 1 << 6;
    /// 献祭生物当费用，或生物死去时触发
    pub const SACRIFICE: u16 = 1 << 7;
    /// 往自己坟场填牌（磨自己、刺探）：拉札夫这类从坟场借生物的
    pub const SELF_MILL: u16 = 1 << 8;
    /// 加速：非地的牌产法术力，或从牌库找地进战场（冒险模式组牌：高费核心牌要带它）
    pub const RAMP: u16 = 1 << 9;
    /// 从坟场放回战场
    pub const REANIMATE: u16 = 1 << 10;
    /// 从坟场拿回手
    pub const RECUR: u16 = 1 << 11;
    /// 从牌库找牌到手
    pub const TUTOR: u16 = 1 << 12;
    /// 放 +1/+1 指示物
    pub const COUNTERS: u16 = 1 << 13;
    /// 自己弃牌（费用或效果）：疯狂、坟场路线的发动机
    pub const LOOT: u16 = 1 << 14;
    /// 清场：打所有生物（生物牌组的解牌配额不要它，自己的兵也死）
    pub const SWEEP: u16 = 1 << 15;

    /// 脚本里一行异能（`A:`／`T:`／`S:`／`SVar:`）的角色
    pub fn of_line(line: &str) -> u16 {
        if !["A:", "T:", "S:", "SVar:"].iter().any(|p| line.starts_with(p)) {
            return 0;
        }
        let api = |name: &str| ["SP$ ", "AB$ ", "DB$ "].iter().any(|p| {
            let key = format!("{p}{name}");
            line.match_indices(&key).any(|(i, _)| matches!(line[i + key.len()..].chars().next(), None | Some(' ' | '|')))
        });
        let creature_target = ["ValidTgts$ Creature", "ValidTgts$ Any", "ValidTgts$ Permanent", "ValidTgts$ Card.Creature"].iter().any(|t| line.contains(t));
        let mut r = 0;
        if api("Mill") && !line.contains("Defined$ You") {
            r |= MILL;
        }
        if (api("Mill") && line.contains("Defined$ You")) || api("Surveil") {
            r |= SELF_MILL;
        }
        if api("Counter") {
            r |= COUNTER;
        }
        let kills = (api("Destroy") || api("DealDamage") || api("Fight") || (api("ChangeZone") && line.contains("Destination$ Exile")) || (api("Pump") && line.contains("NumDef$ -"))) && creature_target;
        let sweeps = (api("DestroyAll") || api("DamageAll") || (api("PumpAll") && line.contains("NumDef$ -"))) && line.contains("Creature");
        if kills || sweeps {
            r |= REMOVAL;
        }
        if api("Draw") && !line.contains("Defined$ Opponent") {
            r |= DRAW;
        }
        if line.starts_with("T:") {
            let zone = line.contains("Mode$ ChangesZone");
            if zone && line.contains("Destination$ Battlefield") && line.contains("ValidCard$ Land") && line.contains("YouCtrl") {
                r |= LANDFALL;
            }
            if line.contains("Mode$ SpellCast") && (line.contains("Instant") || line.contains("Sorcery")) {
                r |= SPELLS;
            }
            if zone && line.contains("Origin$ Battlefield") && line.contains("Destination$ Graveyard") && line.contains("ValidCard$ Creature") {
                r |= SACRIFICE;
            }
        }
        if api("Token") {
            r |= TOKEN;
        }
        if line.starts_with("A:") && line.contains("Sac<") && (line.contains("Creature") || line.contains("Permanent")) {
            r |= SACRIFICE;
        }
        if api("Mana") || (api("ChangeZone") && line.contains("Origin$ Library") && line.contains("Destination$ Battlefield") && line.contains("Land")) {
            r |= RAMP;
        }
        if api("ChangeZone") && line.contains("Origin$ Graveyard") {
            if line.contains("Destination$ Battlefield") {
                // 真复活：指定坟场里的生物，不限费用（自己回场的、「法术力值 2 以下」的带不动大怪）
                if line.contains("ValidTgts$ Creature") && !line.contains("cmc") {
                    r |= REANIMATE;
                }
            } else if line.contains("Destination$ Hand") {
                r |= RECUR;
            }
        }
        if api("ChangeZone") && line.contains("Origin$ Library") && line.contains("Destination$ Hand") {
            r |= TUTOR;
        }
        if api("PutCounter") && line.contains("CounterType$ P1P1") {
            r |= COUNTERS;
        }
        if line.contains("Discard<") || (api("Discard") && line.contains("Defined$ You")) {
            r |= LOOT;
        }
        if sweeps {
            r |= SWEEP;
        }
        r
    }
}

/// 索引摘要里记招牌词的行：`Marks:<词>,<词>`（同 [`ROLES_LINE`]，建索引时折出来的）
pub const MARKS_LINE: &str = "Marks:";

/// 招牌词：K 行认不到、脚本里换了写法的机制名，读出来并进 [`DraftHints::keywords`]，组牌按招牌挑牌时跟关键字一样认。
/// - 能力词（综合规则 207.2c，「营阵 — 每当……」）：没有规则含义，脚本里不写 K 行，只在 Oracle 文字里以「词 —」开头；
/// - 关键字动作（701）和 Forge 用参数写的关键字：效果类别（`DB$ Detain`）或开关参数（`Populate$ True`、`Adapt$ 1`、`Forecast$ True`）。
/// 词表照规则列死，不从文字里猜，免得把随便什么词当招牌。
pub mod marks {
    /// 综合规则 207.2c 的能力词
    const ABILITY_WORDS: &[&str] = &[
        "Adamant", "Addendum", "Alliance", "Battalion", "Bloodrush", "Celebration", "Channel", "Chroma", "Cohort", "Constellation", "Converge",
        "Corrupted", "Council's dilemma", "Coven", "Delirium", "Descend 4", "Descend 8", "Domain", "Eerie", "Eminence", "Enrage", "Fateful hour",
        "Fathomless descent", "Ferocious", "Flurry", "Formidable", "Grandeur", "Hellbent", "Hero's Reward", "Heroic", "Imprint", "Infusion", "Inspired",
        "Join forces", "Kinship", "Landfall", "Lieutenant", "Magecraft", "Max speed", "Metalcraft", "Morbid", "Opus", "Pack tactics", "Paradox",
        "Parley", "Radiance", "Raid", "Rally", "Renew", "Repartee", "Revolt", "Secret council", "Spell mastery", "Strive", "Survival", "Sweep",
        "Tempting offer", "Threshold", "Undergrowth", "Valiant", "Vivid", "Void", "Will of the council",
    ];
    /// 关键字动作（701）里有招牌意味的，加上 Forge 用参数写的关键字（预示）。占卜不收：几乎哪个系列都有，
    /// 记成招牌词会让爬塔组牌（foe_deck 的同招牌加分）把不相干的牌凑到一起
    const ACTIONS: &[&str] = &[
        "Adapt", "Amass", "Bolster", "Clash", "Connive", "Detain", "Discover", "Explore", "Fateseal", "Forecast", "Goad", "Incubate",
        "Investigate", "Learn", "Manifest", "Monstrosity", "Populate", "Proliferate", "Support", "Surveil", "Venture",
    ];
    /// 做这种衍生物的牌也算这个套路（衍生物名里的词，招牌词）。只收系列专属的；宝物、食物不收，理由同占卜
    const TOKEN_THEMES: &[(&str, &str)] = &[("inkling", "token:inkling"), ("pest", "token:pest"), ("fractal", "token:fractal")];

    /// 这一行脚本带出的招牌词
    pub fn of_line(line: &str) -> Vec<&'static str> {
        let mut out = Vec::new();
        if let Some(text) = line.strip_prefix("Oracle:") {
            // Oracle 里分段写成字面的 `\n`；能力词在段首（或模式的「•」后面）
            for part in text.split("\\n") {
                let part = part.trim().trim_start_matches('•').trim();
                out.extend(ABILITY_WORDS.iter().copied().filter(|w| part.strip_prefix(w).is_some_and(|rest| rest.trim_start().starts_with('—'))));
            }
        } else if ["A:", "T:", "S:", "R:", "SVar:"].iter().any(|p| line.starts_with(p)) {
            let api = |w: &str| ["SP$ ", "AB$ ", "DB$ "].iter().any(|p| {
                let key = format!("{p}{w}");
                line.match_indices(&key).any(|(i, _)| matches!(line[i + key.len()..].chars().next(), None | Some(' ' | '|')))
            });
            let param = |w: &str| line.match_indices(&format!("{w}$")).any(|(i, _)| i == 0 || matches!(line[..i].chars().last(), Some(' ' | '|')));
            out.extend(ACTIONS.iter().copied().filter(|w| api(w) || param(w)));
            for (at, key) in line.match_indices("TokenScript$ ") {
                let names = line[at + key.len()..].split([' ', '|']).next().unwrap_or("");
                let words: Vec<&str> = names.split([',', '_']).collect();
                out.extend(TOKEN_THEMES.iter().filter(|(w, m)| words.contains(w) && !out.contains(m)).map(|(_, m)| *m).collect::<Vec<_>>());
            }
        }
        out
    }
}

/// 按牌面判断不了、要看局面的属性（「法术力值等于 X」「费用与装备着的生物相同」）由局面补答；None＝看不出，按不符合。
type NameCtx<'a> = &'a dyn Fn(&NameFacts, &Prop) -> Option<bool>;

/// 起手调度的进度（103.5）：每一轮从先手起按座次一位一位宣告（宣告公开，后面的人看得到），
/// 全都宣告完才一起生效：留的定手，调度的同时重抓，下一轮只剩他们。
#[derive(Clone, Debug)]
pub struct MulliganState {
    /// 这一轮还在调度的人，按座次
    pub queue: Vec<PlayerId>,
    pub taken: BTreeMap<PlayerId, u32>,
    pub opening_hand: usize,
    /// 这一轮已经宣告的（按宣告顺序）：牌手、留不留、留手时放底的牌
    pub declared: Vec<(PlayerId, bool, Vec<ObjectId>)>,
}

impl NameFacts {
    pub(crate) fn matches_in(&self, name: &str, v: &ValidExpr, ctx: NameCtx) -> bool {
        v.alts.iter().any(|a| self.alt(name, a, ctx))
    }

    fn alt(&self, name: &str, a: &Alt, ctx: NameCtx) -> bool {
        let base = match &a.base {
            Base::Card | Base::Any => true,
            Base::Permanent => self.types.is_permanent(),
            Base::Type(t) => self.types.has(*t),
            Base::Subtype(s) => self.types.has_subtype(s),
            Base::Player => false,
        };
        base && a.props.iter().all(|p| self.prop(name, p, ctx))
    }

    /// 只认牌面上看得出来的属性（加上局面补答的）；其余（在场、被结附……）对牌名没有意义，按不符合处理
    fn prop(&self, name: &str, p: &Prop, ctx: NameCtx) -> bool {
        if let Some(r) = ctx(self, p) {
            return r;
        }
        match p {
            Prop::Type(t) => self.types.has(*t),
            Prop::NonType(t) => !self.types.has(*t),
            Prop::Subtype(s) => self.types.has_subtype(s),
            Prop::NonSubtype(s) => !self.types.has_subtype(s),
            Prop::Supertype(s) => self.types.has_supertype(*s),
            Prop::NonSupertype(s) => !self.types.has_supertype(*s),
            Prop::Color(c) => self.colors.contains(c),
            Prop::NonColor(c) => !self.colors.contains(c),
            Prop::Colorless => self.colors.is_empty(),
            Prop::Multicolor => self.colors.len() > 1,
            Prop::Cmc(cmp, n) => cmp.test(self.mana_value as i32, *n),
            Prop::Not(inner) => !self.prop(name, inner, ctx),
            // 「从这几个牌名里选」（ChooseFromList$）
            Prop::F(f) => matches!(f.as_ref(), crate::card::filter::props::FProp::Named(n) if n == name),
            _ => false,
        }
    }
}

impl Game {
    /// 装上全卡池牌名索引（开局时由卡牌库给；不装时说出牌名只查本局出现过的牌）。
    pub fn set_name_index(&mut self, index: Arc<NameIndex>) {
        self.name_index = Some(index);
    }

    /// 装上卡牌库（开局时由比赛层给）：牌名索引一并换成它的。不装时按牌名造牌、随机造牌都做不了（什么也不造）。
    pub fn set_card_library(&mut self, lib: Arc<crate::db::CardLibrary>) {
        self.name_index = Some(lib.index.clone());
        self.card_library = Some(lib);
        self.resolve_deck_notes();
    }

    /// 这个牌名是不是全卡池里的、并且符合约束。
    pub fn name_allowed(&self, filter: Option<&ValidExpr>, name: &str) -> bool {
        self.name_fits(filter, name, None)
    }

    /// 同上，约束里要看局面的部分（「法术力值等于 X」「费用与装备着的生物相同」）按来源 `at`（来源, 牌手）算。
    pub fn name_fits(&self, filter: Option<&ValidExpr>, name: &str, at: Option<(ObjectId, PlayerId)>) -> bool {
        let ctx = |f: &NameFacts, p: &Prop| at.and_then(|(src, you)| self.name_prop_here(f, p, src, you));
        if let Some(idx) = &self.name_index {
            return idx.faces.get(name).is_some_and(|f| filter.map_or(true, |v| f.matches_in(name, v, &ctx)));
        }
        self.objects.iter().any(|o| o.def.name == name && filter.map_or(true, |v| NameFacts::of(&o.def).matches_in(name, v, &ctx)))
    }

    /// 一张游戏外的牌（已取到定义）符不符合牌名约束，局面部分按 `at` 算。召现挑牌用：没有全卡池牌名表时也能判。
    pub(crate) fn def_fits(&self, filter: &ValidExpr, def: &crate::card::CardDef, at: (ObjectId, PlayerId)) -> bool {
        if self.name_index.is_some() {
            return self.name_fits(Some(filter), &def.name, Some(at));
        }
        let ctx = |f: &NameFacts, p: &Prop| self.name_prop_here(f, p, at.0, at.1);
        NameFacts::of(def).matches_in(&def.name, filter, &ctx)
    }

    /// 牌名约束里要看局面的属性。
    fn name_prop_here(&self, f: &NameFacts, p: &Prop, src: ObjectId, you: PlayerId) -> Option<bool> {
        use crate::card::filter::players_defined::XProp;
        use crate::card::filter::props::{FProp, Stat};
        match p {
            Prop::F(b) => match b.as_ref() {
                FProp::Stat { stat: Stat::Cmc, cmp, rhs } => Some(cmp.test(f.mana_value as i32, self.filter_amount(rhs, src, you, None))),
                _ => None,
            },
            Prop::X(b) => match b.as_ref() {
                XProp::ManaCostSame(w) => Some(self.xwho_objects(w, src, you, None).iter().any(|&o| self.obj(o).def.mana_cost == f.mana_cost)),
                _ => None,
            },
            _ => None,
        }
    }

    /// 这个对象（特征值）有没有这个名字：Spy Kit 让它另有所有非传奇生物牌的名字。面朝下没有名字。
    pub(crate) fn has_name(&self, c: &crate::statics::layers::Characteristics, name: &str) -> bool {
        !name.is_empty() && (c.name == name || c.all_creature_names && self.is_nonlegendary_creature_name(name))
    }

    /// 两个对象有没有共同的名字（「同名」、传奇规则）。
    pub(crate) fn share_name(&self, a: &crate::statics::layers::Characteristics, b: &crate::statics::layers::Characteristics) -> bool {
        self.has_name(b, &a.name) || self.has_name(a, &b.name) || a.all_creature_names && b.all_creature_names
    }

    fn is_nonlegendary_creature_name(&self, name: &str) -> bool {
        let facts = match &self.name_index {
            Some(idx) => idx.faces.get(name).cloned(),
            None => self.objects.iter().find(|o| o.def.name == name).map(|o| NameFacts::of(&o.def)),
        };
        facts.is_some_and(|f| f.types.has(crate::card::CardType::Creature) && !f.types.has_supertype(crate::card::Supertype::Legendary))
    }

    /// 默认回答（自动测试用）：符合约束的第一个牌名。
    pub fn some_allowed_name(&self, filter: Option<&ValidExpr>) -> Option<String> {
        self.some_fitting_name(filter, None)
    }

    /// 符合约束的全部牌名（界面列出来让人搜着挑），按字母序
    pub fn fitting_names(&self, filter: Option<&ValidExpr>, at: Option<(ObjectId, PlayerId)>) -> Vec<String> {
        if let Some(idx) = &self.name_index {
            return idx.faces.keys().filter(|n| self.name_fits(filter, n, at)).cloned().collect();
        }
        let mut names: Vec<String> = self.objects.iter().filter(|o| !o.def.name.is_empty() && !o.token && self.name_fits(filter, &o.def.name, at)).map(|o| o.def.name.clone()).collect();
        names.sort();
        names.dedup();
        names
    }

    pub fn some_fitting_name(&self, filter: Option<&ValidExpr>, at: Option<(ObjectId, PlayerId)>) -> Option<String> {
        if let Some(idx) = &self.name_index {
            return idx.faces.keys().find(|n| self.name_fits(filter, n, at)).cloned();
        }
        // 面朝下、衍生物之类没有牌名的对象不算
        let mut names: Vec<&String> = self.objects.iter().filter(|o| !o.def.name.is_empty() && !o.token && self.name_fits(filter, &o.def.name, at)).map(|o| &o.def.name).collect();
        names.sort();
        names.first().map(|n| (*n).clone())
    }

    /// 开局抓完起手后开始调度；没人要问（没有牌手）返回 false。
    pub(crate) fn begin_mulligans(&mut self, opening_hand: usize) -> bool {
        // 关卡指定了起手的牌手不调度（opening_hand.rs）
        let queue: Vec<PlayerId> = self.apnap_from(self.first_player).into_iter().filter(|&p| !self.has_fixed_opening_hand(p)).collect();
        self.mulligan = Some(MulliganState { queue, taken: BTreeMap::new(), opening_hand, declared: Vec::new() });
        self.ask_next_mulligan()
    }

    /// 多人局第一次调度免费（103.5c）。
    /// 起手调度免费几次（游戏模式定；不设按人数）。在 `start` 之前调。
    pub fn set_free_mulligans(&mut self, n: u32) {
        self.seat.free_mulligans = Some(n);
    }

    fn mulligan_bottom(&self, taken: u32) -> usize {
        let free = self.seat.free_mulligans.unwrap_or(u32::from(self.players.len() > 2));
        taken.saturating_sub(free) as usize
    }

    fn mulligan_question(&self, player: PlayerId) -> Decision {
        let st = self.mulligan.as_ref().expect("在调度");
        let taken = st.taken.get(&player).copied().unwrap_or(0);
        let hand = self.player(player).hand.clone();
        let bottom = self.mulligan_bottom(taken).min(hand.len());
        let peers = self
            .apnap_from(self.first_player)
            .into_iter()
            .filter(|&p| p != player)
            .map(|p| {
                let keep = match st.declared.iter().find(|d| d.0 == p) {
                    Some(d) => Some(d.1),
                    // 不在这一轮里＝更早就留了
                    None => (!st.queue.contains(&p)).then_some(true),
                };
                crate::decision::MulliganPeer { player: p, taken: st.taken.get(&p).copied().unwrap_or(0), keep }
            })
            .collect();
        let exile_hand = hand.iter().copied().filter(|&c| self.obj(c).def.ext.mulligan_exile).collect();
        Decision::Mulligan { player, hand, taken, bottom, peers, exile_hand }
    }

    /// 问这一轮下一位还没宣告的人（103.5：先手先宣告，其余按座次）；都宣告了就一起生效、开下一轮。
    pub(crate) fn ask_next_mulligan(&mut self) -> bool {
        loop {
            let Some(st) = &self.mulligan else { return false };
            if st.queue.is_empty() {
                self.mulligan = None;
                return false;
            }
            if let Some(&next) = st.queue.iter().find(|&&p| !st.declared.iter().any(|d| d.0 == p)) {
                let q = self.mulligan_question(next);
                self.awaiting = Some(q);
                return true;
            }
            // 全都宣告了：按宣告顺序一起生效
            let declared = std::mem::take(&mut self.mulligan.as_mut().expect("在调度").declared);
            for (p, keep, bottom) in declared {
                self.apply_mulligan_one(p, keep, bottom);
            }
        }
    }

    /// 形状已由 check_answer 查过。宣告先记下（公开），这一轮都宣告了才生效。
    pub(crate) fn answer_mulligan(&mut self, player: PlayerId, keep: bool, bottom: Vec<ObjectId>) -> Result<(), EngineError> {
        self.awaiting = None;
        self.mulligan.as_mut().expect("在调度").declared.push((player, keep, bottom));
        if !self.ask_next_mulligan() {
            self.after_mulligans();
        }
        Ok(())
    }

    /// 浆液粉末：放逐整手，抓同样张数；不算调度、不算宣告，再问同一位（他可以再用、留或调度）。
    pub(crate) fn answer_mulligan_exile(&mut self, player: PlayerId) {
        self.awaiting = None;
        let hand = self.player(player).hand.clone();
        let n = hand.len();
        for c in hand {
            self.move_object(c, crate::state::Zone::Exile, crate::pipeline::MoveOpts::default());
        }
        for _ in 0..n {
            self.draw(player);
        }
        self.pending_triggers.clear();
        if !self.ask_next_mulligan() {
            self.after_mulligans();
        }
    }

    /// 一位牌手的调度结果生效：留＝把要放底的放到牌库底、退出调度；不留＝手牌洗回、重抓。
    pub(crate) fn apply_mulligan_one(&mut self, player: PlayerId, keep: bool, bottom: Vec<ObjectId>) {
        if keep {
            let lib = &mut self.player_mut(player).library;
            // 第一张在最底下
            for &c in bottom.iter().rev() {
                lib.insert(0, c);
            }
            let hand = &mut self.player_mut(player).hand;
            hand.retain(|c| !bottom.contains(c));
            for &c in &bottom {
                self.obj_mut(c).zone = crate::state::Zone::Library;
            }
            let st = self.mulligan.as_mut().expect("在调度");
            st.queue.retain(|&p| p != player);
            let taken = st.taken.get(&player).copied().unwrap_or(0);
            self.emit(Event::MulliganDone { player, keep: true, bottom: bottom.len() as u32, taken });
        } else {
            let hand = std::mem::take(&mut self.player_mut(player).hand);
            for &c in &hand {
                self.obj_mut(c).zone = crate::state::Zone::Library;
            }
            self.player_mut(player).library.extend(hand);
            let st = self.mulligan.as_mut().expect("在调度");
            *st.taken.entry(player).or_insert(0) += 1;
            let taken = st.taken[&player];
            let opening = st.opening_hand as i32;
            let n = (opening + self.hand_size_mod(player)).max(0);
            // 调度重抓也平滑（opening_hand.rs）
            self.shuffle_for_opening_hand(player, n as usize);
            for _ in 0..n {
                self.draw(player);
            }
            self.emit(Event::MulliganDone { player, keep: false, bottom: 0, taken });
            self.emit(Event::Shuffled { player });
        }
    }

    /// 起手都定了：先问「如果它在你的起手牌中……」，然后开始第 1 回合。
    pub(crate) fn after_mulligans(&mut self) {
        self.pending_triggers.clear();
        if !self.begin_opening_hand_actions() {
            self.start_first_turn();
        }
    }
}

impl NameFacts {
    pub fn of(def: &crate::card::CardDef) -> NameFacts {
        NameFacts { types: def.types.clone(), colors: def.colors.clone(), mana_value: def.mana_cost.mana_value(), mana_cost: def.mana_cost.clone(), dfc: matches!(def.layout, crate::card::Layout::Transform | crate::card::Layout::Modal), draft: Default::default(), outside: false }
    }

    /// 从脚本文本读牌面（只看 Name/Types/ManaCost/Colors 行），多面牌每一面各一条。
    pub fn from_script(text: &str) -> Vec<(String, NameFacts)> {
        let mut out: Vec<(String, NameFacts)> = Vec::new();
        let mut cur: Option<(String, NameFacts)> = None;
        for line in text.lines() {
            let line = line.trim();
            if let Some(n) = line.strip_prefix("Name:") {
                if let Some(c) = cur.take() {
                    out.push(c);
                }
                cur = Some((n.trim().to_string(), NameFacts { types: TypeLine::default(), colors: vec![], mana_value: 0, mana_cost: Default::default(), dfc: false, draft: Default::default(), outside: false }));
            } else if let Some((_, f)) = cur.as_mut() {
                // 招牌词（能力词、关键字动作）跟 K 行的关键字记在一处；索引摘要里是折好的 `Marks:` 行
                let marks: Vec<&str> = match line.strip_prefix(MARKS_LINE) {
                    Some(list) => list.split(',').map(str::trim).filter(|m| !m.is_empty()).collect(),
                    None => marks::of_line(line),
                };
                for m in marks {
                    if !f.draft.keywords.iter().any(|k| k == m) {
                        std::sync::Arc::make_mut(&mut f.draft).keywords.push(m.to_string());
                    }
                }
                if let Some(t) = line.strip_prefix("Types:") {
                    f.types = TypeLine::parse(t);
                } else if let Some(m) = line.strip_prefix("ManaCost:") {
                    if let Ok(c) = crate::mana::ManaCost::parse(m) {
                        f.mana_value = c.mana_value();
                        f.mana_cost = c.clone();
                        if f.colors.is_empty() {
                            f.colors = c.colors();
                        }
                    }
                } else if let Some(h) = line.strip_prefix("DeckHints:") {
                    std::sync::Arc::make_mut(&mut f.draft).hints.push(h.trim().to_string());
                } else if let Some(h) = line.strip_prefix("DeckNeeds:") {
                    std::sync::Arc::make_mut(&mut f.draft).needs.push(h.trim().to_string());
                } else if let Some(h) = line.strip_prefix("DeckHas:") {
                    std::sync::Arc::make_mut(&mut f.draft).has.push(h.trim().to_string());
                } else if let Some(k) = line.strip_prefix("K:") {
                    std::sync::Arc::make_mut(&mut f.draft).keywords.push(k.split(':').next().unwrap_or(k).trim().to_string());
                } else if line.starts_with("AI:RemoveDeck:All") {
                    std::sync::Arc::make_mut(&mut f.draft).remove_deck = true;
                } else if let Some(bits) = line.strip_prefix(ROLES_LINE) {
                    // 索引摘要里由异能行折成的一行（见 db.rs 的 script_index）
                    std::sync::Arc::make_mut(&mut f.draft).roles |= bits.trim().parse::<u16>().unwrap_or(0);
                } else if role::of_line(line) != 0 {
                    std::sync::Arc::make_mut(&mut f.draft).roles |= role::of_line(line);
                } else if let Some(c) = line.strip_prefix("Colors:") {
                    f.colors = c
                        .split(',')
                        .filter_map(|w| match w.trim() {
                            "white" => Some(Color::W),
                            "blue" => Some(Color::U),
                            "black" => Some(Color::B),
                            "red" => Some(Color::R),
                            "green" => Some(Color::G),
                            _ => None,
                        })
                        .collect();
                }
            }
        }
        if let Some(c) = cur {
            out.push(c);
        }
        // 双面牌（转化、模式双面）：每一面都标上
        if text.lines().any(|l| matches!(l.trim(), "AlternateMode:DoubleFaced" | "AlternateMode:Modal")) {
            for (_, f) in out.iter_mut() {
                f.dfc = true;
            }
        }
        // 分割牌整张的名字「左 // 右」也算一个牌名（709.4）
        if text.lines().any(|l| l.trim() == "AlternateMode:Split") && out.len() > 1 {
            let full = out.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>().join(" // ");
            let mut types = out[0].1.types.clone();
            for (_, f) in &out[1..] {
                for t in &f.types.types {
                    if !types.types.contains(t) {
                        types.types.push(*t);
                    }
                }
            }
            let mut colors: Vec<Color> = out.iter().flat_map(|(_, f)| f.colors.clone()).collect();
            colors.sort();
            colors.dedup();
            let mana_value = out.iter().map(|(_, f)| f.mana_value).sum();
            out.push((full, NameFacts { types, colors, mana_value, mana_cost: Default::default(), dfc: false, draft: Default::default(), outside: false }));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn name_index_checks_names_without_loading_cards() {
        let mut idx = NameIndex::default();
        for script in [
            "Name:Lightning Bolt\nManaCost:R\nTypes:Instant\nA:SP$ Whatever",
            "Name:Forest\nManaCost:no cost\nTypes:Basic Land Forest",
            "Name:Fire\nManaCost:1 R\nTypes:Instant\nALTERNATE\nName:Ice\nManaCost:1 U\nTypes:Instant\nAlternateMode:Split",
        ] {
            for (n, f) in NameFacts::from_script(script) {
                idx.faces.insert(n, f);
            }
        }
        let mut g = Game::new(2, 1);
        g.set_name_index(Arc::new(idx));
        let nonland = ValidExpr::parse("Card.nonLand").unwrap();
        assert!(g.name_allowed(Some(&nonland), "Lightning Bolt"));
        assert!(!g.name_allowed(Some(&nonland), "Forest"));
        assert!(g.name_allowed(None, "Fire // Ice"));
        assert!(!g.name_allowed(None, "Not A Real Card"));
    }
}

impl Game {
    /// 双方同意和局（104.4a）：整盘以平局结束
    pub fn agree_draw(&mut self) -> Vec<Event> {
        self.settled = false;
        if self.game_over.is_some() {
            return vec![];
        }
        let e = Event::GameOver { winners: vec![] };
        self.emit(e.clone());
        self.game_over = Some(vec![]);
        self.awaiting = None;
        self.priority = None;
        vec![e]
    }

    /// 认输（104.3a）：任何时候都行，不用优先权、不上堆叠。多人局里他正要回答的问题按默认答完再离局，
    /// 其余牌手接着打。
    pub fn concede(&mut self, p: PlayerId) -> Result<Vec<Event>, EngineError> {
        self.settled = false;
        if self.game_over.is_some() {
            return Err(EngineError::GameOver);
        }
        if self.player(p).lost {
            return Err(EngineError::Illegal("已经出局".into()));
        }
        // 事件做到一半在等人回答（crate::suspend）：问的是他就按默认答完；问的是别人，等这件事做完再离局
        let mut early = Vec::new();
        let mut guard = 0;
        while self.mid_question().is_some() && self.pending().player() == Some(p) && guard < 64 {
            guard += 1;
            let Some((_, a)) = crate::scenario::default_answer(self) else { break };
            match self.submit(p, a) {
                Ok(evs) => early.extend(evs),
                Err(_) => break,
            }
        }
        if self.mid_question().is_some() {
            self.mid_concede_later(p);
            return Ok(early);
        }
        self.lose(p);
        let mut out = early;
        out.append(&mut self.events);
        while self.game_over.is_none() && self.pending_raw().player() == Some(p) && guard < 64 {
            guard += 1;
            let Some((_, a)) = crate::scenario::default_answer(self) else { break };
            let who = self.pending().player().unwrap_or(p);
            match self.submit(who, a) {
                Ok(evs) => out.extend(evs),
                Err(_) => break,
            }
        }
        self.run();
        out.append(&mut self.events);
        Ok(out)
    }
}
