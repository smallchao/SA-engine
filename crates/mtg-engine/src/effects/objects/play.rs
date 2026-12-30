//! 结算中施放（608.2g）：「你可以不支付法术力费用施放它」之类。不看时机；逐张问选哪张、选模式、选目标、付费，
//! 然后放上堆叠：它会在当前这条结算完之后才结算。
//!
//! 编译（`Play` 的参数）也在这里：从哪些区拿牌、由谁施放、代替的费用、加减费、总法术力值上限、复制品施放几次。

use std::collections::BTreeMap;
use std::sync::Arc;

use crate::card::script::Params;
use crate::card::{Amount, CardType, Cost, CostPart, Defined, Unsupported, ValidExpr, Who};
use crate::decision::{Action, Decision, EngineError, Opt, Purpose};
use crate::events::Event;
use crate::ids::{ObjectId, PlayerId};
use crate::mana::ManaCost;
use crate::resolve::NodeResult;
use crate::state::{Game, StackItem, Target, TriggerCtx, Zone};

/// 施放的牌从哪来。
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub enum PlayFrom {
    /// 点名或目标
    Who(Who),
    /// 这些区里符合条件的牌
    /// `any_hand`：写明了手牌是谁的；没写时只算施放者自己的。
    Zone { valid: ValidExpr, zones: Vec<Zone>, any_hand: bool },
    /// 来源最近说出的牌名造出的复制品（707.12；牌已随说出牌名那一步读进衍生物表）
    ChosenName,
    /// 游戏外随机抽 `num` 张牌造出的复制品（`AnySupportedCard$ | RandomCopied$`，effects/card_pool.rs）
    Random { pool: OutsidePool, num: Amount },
}

/// 游戏外的牌从哪里抽。
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub enum OutsidePool {
    /// 这几个牌名（读牌时已随来源读进衍生物表）
    Names(Vec<String>),
    /// 全卡池里符合条件的
    Valid(ValidExpr),
}

/// 代替法术力费用付的费用（`PlayCost$`）。
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub enum PlayCost {
    /// 写死的费用；费用里的 X 是这张牌的法术力值（`PayLife<ConvertedManaCost>`）
    Fixed(Cost),
    /// 这张牌的延缓费用（`SuspendCost`）
    Suspend,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct Play {
    pub from: PlayFrom,
    /// 能施放的咒语（`ValidSA$`）；空＝任何咒语
    pub spell: Option<ValidExpr>,
    pub free: bool,
    /// 施放几张；None＝全部
    pub amount: Option<Amount>,
    /// 这样施放的咒语离开堆叠时放逐
    pub exile_after: bool,
    /// 施放它的复制品（牌本身不动）
    pub copy: bool,
    /// 由谁施放（`Controller$`）；空＝这条效果的操控者
    pub caster: Option<Who>,
    /// 施放者可以一张都不施放（`Optional$`：由施放者自己决定，不是效果的操控者）
    pub optional: bool,
    /// 代替法术力费用付的费用
    pub alt_cost: Option<PlayCost>,
    /// 少付几点通用法术力（`PlayReduceCost$`）
    pub reduce: u32,
    /// 多付的法术力（`PlayRaiseCost$`）
    pub raise: ManaCost,
    /// 施放的牌法术力值合计不超过它（`WithTotalCMC$`）
    pub total_mv: Option<Amount>,
    /// 同一张牌的复制品可以施放多次（`AllowRepeats$`）：选一张，施放 `amount` 份
    pub repeats: bool,
    /// 法术力可以当任意颜色（false）／任意类型（true）使用（`ManaConversion$`）
    pub any_mana: Option<bool>,
    /// 施放时不管那张牌现在在哪（`ZoneRegardless$`：按记下的最后已知信息复制，或施放 `MakeCard Zone$ None` 造在游戏外的复制品）
    pub zone_regardless: bool,
    /// 施放（或使用）的这段时间由这位牌手操控施放者（`ControlledByPlayer$`，722）；这时选中的是地就照规则下这张地
    pub controlled_by: Option<Who>,
    /// 面朝下施放成 2/2 生物咒语（`CastFaceDown$`，Illusionary Mask）
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub face_down: bool,
    /// 它还没翻回正面时，要造成／受到伤害或横置，改为先翻回正面（`ReplaceIlluMask$`）
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub mask_flip: bool,
    /// 搜寻途中施放（crate::keywords::cast_while_searching）：这位搜寻者从自己牌库里施放带那种关键字的牌
    #[serde(skip_serializing_if = "Option::is_none")]
    pub searching: Option<PlayerId>,
    /// 「你可以使用它们」：选中的地照规则下（305.2–305.3）。脚本没写 `ValidSA$`（写了就是只能施放咒语），
    /// 也不是复制品、面朝下、牌名／随机造出来的（Runestone Caverns、Djinn of Wishes）
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub lands: bool,
}

impl Play {
    /// 搜寻者可以（不是必须）施放自己牌库里「搜寻途中可以施放」的牌，照付费用、不看时机。
    pub(crate) fn while_searching(searcher: PlayerId) -> Play {
        Play {
            from: PlayFrom::Zone { valid: ValidExpr { alts: vec![] }, zones: vec![Zone::Library], any_hand: false },
            spell: None,
            free: false,
            amount: None,
            exile_after: false,
            copy: false,
            caster: None,
            optional: true,
            alt_cost: None,
            reduce: 0,
            raise: ManaCost::default(),
            total_mv: None,
            repeats: false,
            any_mana: None,
            controlled_by: None,
            face_down: false,
            mask_flip: false,
            searching: Some(searcher),
            zone_regardless: false,
            lands: false,
        }
    }
}

/// 编译 `Play` 的参数。
pub(super) fn compile(p: &mut Params, svars: &BTreeMap<String, String>, own_slot: Option<usize>, last_slot: Option<usize>) -> Result<Play, Unsupported> {
    let bad = |s: String| Unsupported(s);
    // 「造一张选中牌名的复制品并施放」
    let named = p.flag("CopyFromChosenName");
    if named {
        p.take("Mandatory");
    }
    // 「随机抽三张瞬间牌造复制品，你可以施放其中一张」：抽几张（RandomNum）、从中施放几张（ChoiceNum，可以不施放）
    let random = match p.take("AnySupportedCard") {
        Some(v) => {
            if !p.flag("RandomCopied") {
                return Err(bad("AnySupportedCard 但不随机".into()));
            }
            let pool = match v.strip_prefix("Names:") {
                Some(list) => OutsidePool::Names(list.split(',').map(|n| n.trim().replace(';', ",")).collect()),
                None => OutsidePool::Valid(ValidExpr::parse(&v)?),
            };
            let num = match p.take("RandomNum") {
                Some(n) => Amount::parse(&n, svars)?,
                None => Amount::Fixed(1),
            };
            let choose = p.take("ChoiceNum").map(|n| Amount::parse(&n, svars)).transpose()?;
            Some((pool, num, choose))
        }
        None => None,
    };
    let from = match p.take("Valid") {
        _ if named => PlayFrom::ChosenName,
        _ if random.is_some() => {
            let (pool, num, _) = random.clone().expect("有");
            PlayFrom::Random { pool, num }
        }
        Some(v) => {
            let zones = match p.take("ValidZone") {
                None => vec![Zone::Hand],
                Some(list) => list
                    .split(',')
                    .map(|z| match z.trim() {
                        "Hand" => Ok(Zone::Hand),
                        "Graveyard" => Ok(Zone::Graveyard),
                        "Exile" => Ok(Zone::Exile),
                        "Library" => Ok(Zone::Library),
                        "Command" => Ok(Zone::Command),
                        "Sideboard" => Ok(Zone::Sideboard),
                        // 召现到「游戏外」的牌（MakeCard Zone$ None，Svega）
                        "None" => Ok(Zone::Gone),
                        z => Err(bad(format!("施放来源区 {z}"))),
                    })
                    .collect::<Result<Vec<_>, _>>()?,
            };
            // 「你可以从你手上施放……」：没写归属时只算施放者自己的手牌；点名了归属的照写的
            let any_hand = ["Own", "Ctrl", "OwnedBy", "ControlledBy", "IsRemembered"].iter().any(|w| v.contains(w));
            PlayFrom::Zone { valid: ValidExpr::parse(&v)?, zones, any_hand }
        }
        // 没点名也没目标：施放这张牌自己（「你可以从坟场施放本牌」）
        None => PlayFrom::Who(super::who(p, own_slot, last_slot, Some(Defined::Itself), "Play")?),
    };
    let spells_only = p.peek("ValidSA").is_some();
    let as_card = |v: &str| v.split(',').map(|a| if a.trim() == "Spell" { "Card".to_string() } else { a.trim().replacen("Spell.", "Card.", 1) }).collect::<Vec<_>>().join(",");
    let mut spell = match p.take("ValidSA") {
        None => None,
        Some(v) if v == "Spell" => None,
        Some(v) => Some(ValidExpr::parse(&as_card(&v))?),
    };
    // 「若该咒语的法术力值不超过……」（`ValidAfterStack$ Spell.cmcLEX`，Commander Spock）：放上堆叠后的咒语还要符合。
    // 已知简化：按牌查，不按堆叠上的咒语查，分体牌、双面牌只施放一半时法术力值会比牌小
    if let Some(v) = p.take("ValidAfterStack") {
        let after = ValidExpr::parse(&as_card(&v))?;
        let [extra] = after.alts.as_slice() else { return Err(bad(format!("ValidAfterStack {v}"))) };
        spell = Some(match spell {
            None => after.clone(),
            Some(mut s) => {
                for alt in &mut s.alts {
                    alt.props.extend(extra.props.iter().cloned());
                }
                s
            }
        });
    }
    let caster = match p.take("Controller").as_deref() {
        None | Some("You") => None,
        Some(c) => Some(super::defined(c, last_slot)?),
    };
    let amount = match p.take("Amount").as_deref() {
        None => Some(Amount::Fixed(1)),
        Some("All") => None,
        Some(v) => Some(Amount::parse(v, svars)?),
    };
    // 从随机造出的复制品里挑：至多挑 ChoiceNum 张，可以一张不挑
    let (amount, choose_up_to) = match random.and_then(|(_, _, c)| c) {
        Some(c) => (Some(c), true),
        None => (amount, false),
    };
    let exile_after = match p.take("ReplaceGraveyard").as_deref() {
        None => false,
        Some("Exile") => true,
        Some(z) => return Err(bad(format!("施放后去 {z}"))),
    };
    let alt_cost = match p.take("PlayCost").as_deref() {
        None => None,
        Some("SuspendCost") => Some(PlayCost::Suspend),
        // 「按它的法术力值付」：数量记成这次付费的 X，付费时代入这张牌的法术力值
        Some(c) => {
            let mut with_mv = svars.clone();
            with_mv.insert("PlayCostMV".into(), "Count$xPaid".into());
            let _scope = crate::card::filter::props::SvarScope::enter(&with_mv);
            Some(PlayCost::Fixed(Cost::parse(&c.replace("ConvertedManaCost", "PlayCostMV"))?))
        }
    };
    let reduce = match p.take("PlayReduceCost") {
        None => 0,
        Some(n) => n.trim().parse().map_err(|_| bad(format!("PlayReduceCost {n}")))?,
    };
    let raise = match p.take("PlayRaiseCost") {
        None => ManaCost::default(),
        Some(c) => ManaCost::parse(&c).map_err(|e| bad(format!("PlayRaiseCost {c}：{e}")))?,
    };
    let any_mana = match p.take("ManaConversion").as_deref() {
        None => None,
        Some("AnyType->AnyType") => Some(true),
        Some("AnyType->AnyColor") => Some(false),
        Some(m) => return Err(bad(format!("ManaConversion {m}"))),
    };
    let total_mv = p.take("WithTotalCMC").map(|v| Amount::parse(&v, svars)).transpose()?;
    // 挑牌时顺带给施放者看的牌（先前已经亮出过的），只影响界面
    p.take("ShowCards");
    // 异能描述里带上说出的牌名：只是给人看的文字
    p.take("DescriptionFromChosenName");
    // Forge 的 Play 也不看它：施放出来的永久物咒语照常结算进战场
    p.take("Destination");
    let controlled_by = p.take("ControlledByPlayer").map(|c| super::defined(&c, last_slot)).transpose()?;
    let optional = p.flag("Optional") || choose_up_to;
    // 「你可以……」问句的文字，前端按用途自己出
    if optional {
        p.take("OptionQuestion");
    }
    let copy = p.flag("CopyCard");
    let zone_regardless = p.flag("ZoneRegardless");
    let face_down = p.flag("CastFaceDown");
    let lands = !spells_only && !copy && !face_down && matches!(from, PlayFrom::Who(_) | PlayFrom::Zone { .. });
    Ok(Play {
        lands,
        from,
        spell,
        free: p.flag("WithoutManaCost"),
        amount,
        exile_after,
        copy,
        caster,
        optional,
        alt_cost,
        reduce,
        raise,
        total_mv,
        repeats: p.flag("AllowRepeats"),
        any_mana,
        zone_regardless,
        controlled_by,
        face_down,
        mask_flip: p.flag("ReplaceIlluMask"),
        searching: None,
    })
}

impl Play {
    /// 写死的牌名要随来源一起读好（读不懂整张不支持）。
    pub fn token_scripts(&self) -> Vec<String> {
        match &self.from {
            PlayFrom::Random { pool: OutsidePool::Names(ns), .. } => ns.iter().map(|n| crate::card::effects::params::card_token(n)).collect(),
            _ => vec![],
        }
    }
}

/// 结算中施放：卡面可选附加费用付了（借 kw_opts 的最高位，不进 kw_paid）
const OPTIONAL_PAID: u16 = 1 << 15;
/// 同上：付了购回
const BUYBACK_PAID: u16 = 1 << 14;

impl Game {
    /// 游戏外随机抽牌，造出复制品放在放逐区（算作衍生物；没被施放的由状态动作清掉，704.5d）。
    fn make_random_copies(&mut self, pool: &OutsidePool, num: &Amount, caster: PlayerId, item: &StackItem) -> Vec<ObjectId> {
        let n = self.amount(num, item).max(0) as usize;
        let defs = match pool {
            OutsidePool::Valid(v) => self.random_outside_cards(v, n, item.source, item.controller),
            OutsidePool::Names(names) => {
                let mut left: Vec<&String> = names.iter().collect();
                let mut out = Vec::new();
                while out.len() < n && !left.is_empty() {
                    let name = left.swap_remove(self.rng.below(left.len() as u64) as usize);
                    out.extend(self.outside_card(item.source, name));
                }
                out
            }
        };
        defs.into_iter()
            .map(|def| {
                let id = self.create_card(caster, def, Zone::Exile);
                self.obj_mut(id).token = true;
                id
            })
            .collect()
    }

    /// 「复制它代表的那张牌」而来源是面朝下的永久物（弦乐玛噶把法术牌面朝下放进战场）：面朝下时它的特征是空白 2/2，
    /// 照它复制只会再出一个面朝下的 2/2。先照牌本身造一份放在放逐区（衍生物，没施放由状态动作清掉），施放的是这一份。
    fn copy_hidden_sources(&mut self, pl: &Play, caster: PlayerId, item: &StackItem) {
        let PlayFrom::Who(w) = &pl.from else { return };
        let hidden: Vec<Arc<crate::card::CardDef>> = self.who_objects(w, item).into_iter().filter(|&c| self.obj(c).form.face_down).map(|c| self.obj(c).card.clone()).collect();
        for def in hidden {
            let id = self.create_card(caster, def, Zone::Exile);
            self.obj_mut(id).token = true;
            self.fx.scratch.offered.push(id);
        }
    }

    fn play_options(&self, pl: &Play, item: &StackItem) -> Vec<ObjectId> {
        let you = item.controller;
        if let Some(p) = pl.searching {
            return self.search_castable(p);
        }
        let cards: Vec<ObjectId> = match &pl.from {
            // 面朝下的来源（玛噶）复制的是那张牌本身：换成亮出来的复制品（copy_hidden_sources）
            PlayFrom::Who(w) if pl.copy && !pl.face_down => {
                let mut cs: Vec<ObjectId> = self.who_objects(w, item).into_iter().filter(|&c| !self.obj(c).form.face_down).collect();
                cs.extend(self.fx.scratch.offered.iter().copied().filter(|&o| self.obj(o).zone == Zone::Exile));
                cs
            }
            PlayFrom::Who(w) => self.who_objects(w, item),
            PlayFrom::Zone { zones, any_hand, .. } => {
                let mut cs = self.cards_in_zones(zones);
                // 游戏外（召现的牌，只能施放它们的复制品）
                if pl.copy && zones.contains(&Zone::Gone) {
                    cs.extend(self.objects.iter().filter(|o| o.zone == Zone::Gone).map(|o| o.id));
                }
                let hand_of = pl.caster.as_ref().and_then(|w| self.first_player(w, item)).unwrap_or(you);
                cs.retain(|&c| *any_hand || self.obj(c).zone != Zone::Hand || self.obj(c).owner == hand_of);
                cs.into_iter().filter(|&c| self.play_face(pl, c, item.source, you).is_some()).collect()
            }
            PlayFrom::ChosenName => {
                let name = self.memory(item.source).and_then(|m| m.named.last().cloned());
                self.objects.iter().rev().filter(|o| o.token && o.zone == Zone::Exile && !self.kw.prepared_copies.contains_key(&o.id) && Some(&o.def.name) == name.as_ref()).map(|o| o.id).take(1).collect()
            }
            PlayFrom::Random { .. } => self.fx.scratch.offered.iter().copied().filter(|&o| self.obj(o).zone == Zone::Exile).collect(),
        };
        let limit = pl.total_mv.as_ref().map(|a| self.amount(a, item).max(0) as u32);
        let caster = pl.caster.as_ref().and_then(|w| self.first_player(w, item)).unwrap_or(you);
        // 只有明确允许从游戏外（Zone::Gone）复制召现牌时才放行 Zone::Gone；
        // 像永生煞神刻法涅这种 PlayFrom::Who 的触发，若牌已换区变成 Zone::Gone（如响应异能施放进坟），不能再选（400.7）
        let conjured_gone = pl.copy && matches!(&pl.from, PlayFrom::Zone { zones, .. } if zones.contains(&Zone::Gone));
        let mut out: Vec<ObjectId> = Vec::new();
        for c in cards {
            let o = self.obj(c);
            let ways = self.play_ways_for(pl, c, item.source, you, caster);
            if (pl.zone_regardless || (conjured_gone && o.zone == Zone::Gone) || matches!(o.zone, Zone::Hand | Zone::Graveyard | Zone::Exile | Zone::Library | Zone::Command | Zone::Sideboard))
                && !self.is_phased_out(c)
                && !ways.is_empty()
                // 「不能施放」照样管结算中施放（世间导径施放过后「本回合不能再施放咒语」，万知堂也不能再施放）；
                // 逐面判定：市镇历险牌正面是地但背面是历险咒语，只要至少有一面可用就保留
                && ways.into_iter().any(|f| {
                    let is_land = f.map_or_else(|| self.chars(c).is(CardType::Land), |i| self.obj(c).card.faces.get(i).is_some_and(|d| d.types.has(CardType::Land)));
                    is_land || !self.cast_forbidden_way(caster, c, &crate::decision::Choices { face: f, ..Default::default() })
                })
                && limit.map_or(true, |l| self.mana_value_of(c) <= l)
                && !out.contains(&c)
            {
                out.push(c);
            }
        }
        out
    }

    /// 结算中下这张地：只在他的回合、还有下地次数、没有「不能下地」时（305.2–305.3；不看阶段和堆叠）。
    fn may_play_land_now(&self, you: PlayerId, card: ObjectId) -> bool {
        self.is_turn_of(you) && self.player(you).lands_played < self.land_plays_allowed(you) && !self.tail_cant_play_land(you, card)
    }

    /// 这张牌这样施放时用哪一面：`Some(None)` 正面，`Some(Some(i))` 第 i 面，`None` 哪一面都不符合。
    ///
    /// 「施放一个神器、瞬间或法术咒语」问的是要施放的那个咒语（601.3e、715.3）：冒险牌的冒险、分割牌的一半、
    /// 双面牌的另一面符合也行（Bilbo 从坟场施放碎骨巨人的「践踏」）。正面符合就照正面；正面不符合才找别的面。
    fn play_face(&self, pl: &Play, card: ObjectId, source: ObjectId, you: PlayerId) -> Option<Option<usize>> {
        self.play_ways(pl, card, source, you).first().copied()
    }

    /// 这张牌这样施放时能用的每一面（正面在前）：`None` 正面，`Some(i)` 第 i 面。
    ///
    /// 「你可以施放那张牌」施放的是那张牌的任一面（712.11b、715.3a）：模态双面牌的背面、冒险、预兆也可以选，
    /// 只要符合条件、不是地（Bring to Light 找到谎言神瓦尔基，可以施放背面提拔）。面朝下施放只有一种。
    fn play_ways(&self, pl: &Play, card: ObjectId, source: ObjectId, you: PlayerId) -> Vec<Option<usize>> {
        self.play_ways_for(pl, card, source, you, you)
    }

    fn play_ways_for(&self, pl: &Play, card: ObjectId, source: ObjectId, you: PlayerId, caster: PlayerId) -> Vec<Option<usize>> {
        let zone_valid = match &pl.from {
            PlayFrom::Zone { valid, .. } => Some(valid),
            _ => None,
        };
        use crate::card::Layout;
        // 分体牌（含房间）没有「整张施放」，只能施放其中一半（709.3）
        if self.obj(card).card.layout == Layout::Split {
            return self.play_halves(pl, card, source, you).into_iter().map(Some).collect();
        }
        let can_land = pl.controlled_by.is_some() || (pl.lands && self.may_play_land_now(caster, card));
        let front = |v: &ValidExpr| self.card_matches(v, card, source, you);
        let mut out = Vec::new();
        if (!self.chars(card).is(CardType::Land) || can_land)
            && zone_valid.map_or(true, |v| front(v))
            && pl.spell.as_ref().map_or(true, |v| front(v))
        {
            out.push(None);
        }
        let o = self.obj(card);
        if pl.face_down || !matches!(o.card.layout, Layout::Adventure | Layout::Omen | Layout::Modal) {
            return out;
        }
        let front_ok = !out.is_empty();
        out.extend((0..o.card.faces.len()).filter(|&i| {
            let def = &o.card.faces[i];
            let face_is_land = def.types.has(CardType::Land);
            // 背面是地的照正面施放（地不能施放，除非允许下地且正面不能用）
            (!face_is_land || (can_land && !front_ok))
                && zone_valid.map_or(true, |v| self.face_matches(v, def, card, source, you))
                && pl.spell.as_ref().map_or(true, |v| self.face_matches(v, def, card, source, you))
        })
        .map(Some));
        out
    }

    /// 分体牌这样施放时能施放哪几半：符合条件的那几半；余波那一半只能从坟场施放（702.127a）。
    fn play_halves(&self, pl: &Play, card: ObjectId, source: ObjectId, you: PlayerId) -> Vec<usize> {
        let zone_valid = match &pl.from {
            PlayFrom::Zone { valid, .. } => Some(valid),
            _ => None,
        };
        let o = self.obj(card);
        (0..o.card.faces.len().min(2))
            .filter(|&i| {
                let def = &o.card.faces[i];
                !(def.extra.aftermath && o.zone != Zone::Graveyard)
                    && !def.types.has(CardType::Land)
                    && zone_valid.map_or(true, |v| self.face_matches(v, def, card, source, you))
                    && pl.spell.as_ref().map_or(true, |v| self.face_matches(v, def, card, source, you))
            })
            .collect()
    }

    /// 按某一面的类别判断：类别、子类别看那一面，其余（归谁、在哪）看这张牌本身。
    fn face_matches(&self, v: &ValidExpr, face: &crate::card::CardDef, card: ObjectId, source: ObjectId, you: PlayerId) -> bool {
        use crate::card::filter::valid::{Alt, Base, Prop};
        v.alts.iter().any(|a| {
            let base_ok = match &a.base {
                Base::Card => true,
                Base::Permanent => face.types.is_permanent(),
                Base::Type(t) => face.types.has(*t),
                Base::Subtype(st) => face.types.has_subtype(st),
                Base::Player | Base::Any => false,
            };
            let type_props_ok = a.props.iter().all(|p| match p {
                Prop::Type(t) => face.types.has(*t),
                Prop::NonType(t) => !face.types.has(*t),
                Prop::Subtype(st) => face.types.has_subtype(st),
                Prop::NonSubtype(st) => !face.types.has_subtype(st),
                _ => true,
            });
            let rest: Vec<Prop> = a.props.iter().filter(|p| !matches!(p, Prop::Type(_) | Prop::NonType(_) | Prop::Subtype(_) | Prop::NonSubtype(_))).cloned().collect();
            base_ok && type_props_ok && self.card_matches(&ValidExpr { alts: vec![Alt { base: Base::Card, props: rest }] }, card, source, you)
        })
    }

    pub(crate) fn exec_play(&mut self, pl: &Play, item: &StackItem, answer: Option<Action>) -> Result<NodeResult, EngineError> {
        let r = self.exec_play_steps(pl, item, answer);
        // 做完了：还原暂时的操控关系
        if matches!(r, Ok(NodeResult::Done)) {
            if let Some(prev) = self.fx.scratch.saved_control.take() {
                self.seat.controlling = prev;
            }
        }
        r
    }

    fn exec_play_steps(&mut self, pl: &Play, item: &StackItem, answer: Option<Action>) -> Result<NodeResult, EngineError> {
        let mut answer = answer;
        if self.progress == 0 {
            if answer.is_none() {
                self.fx.scratch = Default::default();
            }
            let caster = match (&pl.caster, pl.searching) {
                (_, Some(p)) => Some(p),
                (None, None) => Some(item.controller),
                (Some(w), None) => self.first_player(w, item),
            };
            let Some(caster) = caster.filter(|&p| !self.player(p).lost) else { return Ok(NodeResult::Done) };
            // 由别人操控施放者：施放者要做的决定都交给操控者（crate::seat::control）
            if let (Some(w), true) = (&pl.controlled_by, self.fx.scratch.saved_control.is_none()) {
                if let Some(ctl) = self.first_player(w, item).filter(|&c| c != caster) {
                    self.fx.scratch.saved_control = Some(self.seat.controlling);
                    self.seat.controlling = Some((caster, ctl));
                }
            }
            // 先造出复制品（放在放逐区、算作衍生物）；没被施放的会被状态动作清掉（704.5d）
            if pl.from == PlayFrom::ChosenName && answer.is_none() {
                let name = self.memory(item.source).and_then(|m| m.named.last().cloned());
                // 脚本写死的牌名随来源读好了；随机、临时说出的从卡牌库拿
                let def = name.and_then(|n| self.outside_card(item.source, &n));
                let Some(def) = def else { return Ok(NodeResult::Done) };
                let id = self.create_card(caster, def, Zone::Exile);
                self.obj_mut(id).token = true;
            }
            if let (PlayFrom::Random { pool, num }, None) = (&pl.from, &answer) {
                self.fx.scratch.offered = self.make_random_copies(pool, num, caster, item);
            }
            if answer.is_none() && pl.copy && !pl.face_down {
                self.copy_hidden_sources(pl, caster, item);
            }
            let options = self.play_options(pl, item);
            if options.is_empty() {
                return Ok(NodeResult::Done);
            }
            let amount = pl.amount.as_ref().map(|a| self.amount(a, item).max(0) as usize);
            // 复制品重复施放：只挑一张
            let max = if pl.repeats { 1 } else { amount.unwrap_or(options.len()).min(options.len()) };
            if max == 0 {
                return Ok(NodeResult::Done);
            }
            let limit = pl.total_mv.as_ref().map(|a| self.amount(a, item).max(0) as u32);
            let mv_ok = |g: &Game, cards: &[ObjectId]| limit.map_or(true, |l| cards.iter().map(|&c| g.mana_value_of(c)).sum::<u32>() <= l);
            let min = if pl.optional { 0 } else { max };
            let picks = match answer.take() {
                Some(Action::PickCards { cards }) => {
                    let mut seen = cards.clone();
                    seen.sort();
                    seen.dedup();
                    if cards.len() < min || cards.len() > max || seen.len() != cards.len() || cards.iter().any(|c| !options.contains(c)) || !mv_ok(self, &cards) {
                        return Err(EngineError::Illegal("施放的牌选得不对".into()));
                    }
                    cards
                }
                Some(a) => return Err(EngineError::Illegal(format!("要选施放哪张，不能 {a:?}"))),
                // 没得选（必须施放、张数正好）就不问
                None if !pl.optional && max == options.len() && mv_ok(self, &options) => options,
                None => return Ok(NodeResult::Need(Decision::PickCards { player: caster, source: Some(item.source), purpose: Purpose::CastCard, options, min, max })),
            };
            let picks = match (pl.repeats, picks.first()) {
                (true, Some(&c)) => vec![c; amount.unwrap_or(1)],
                _ => picks,
            };
            self.fx.scratch.objects = picks;
            self.fx.scratch.player = Some(caster);
            self.progress = 1;
        }
        let you = self.fx.scratch.player.unwrap_or(item.controller);
        let conjured_gone = pl.copy && matches!(&pl.from, PlayFrom::Zone { zones, .. } if zones.contains(&Zone::Gone));
        while let Some(&card) = self.fx.scratch.objects.first() {
            let o = self.obj(card);
            if self.is_phased_out(card) || (!pl.zone_regardless && !(conjured_gone && o.zone == Zone::Gone) && !matches!(o.zone, Zone::Hand | Zone::Graveyard | Zone::Exile | Zone::Library | Zone::Command | Zone::Sideboard)) {
                self.next_play_card();
                continue;
            }
            // 正面不符合时按符合的那一面施放（play_ways）
            // 能用的面不止一种：问施放哪一面（分体牌哪一半、房间开哪扇门、双面牌正面还是背面、冒险还是生物）
            let face = if let Some(f) = self.fx.scratch.face {
                f
            } else {
                let ways = self.play_ways_for(pl, card, item.source, item.controller, you);
                let f = match ways.len() {
                    0 if self.obj(card).card.layout == crate::card::Layout::Split => {
                        self.next_play_card();
                        continue;
                    }
                    0 => None,
                    1 => ways[0],
                    // 只有真问过才读回答（后面的回答是给目标、模式的）
                    _ => match answer.take() {
                        Some(Action::PickOptions { picks }) => match picks.first().and_then(|&p| ways.get(p)).filter(|_| picks.len() == 1) {
                            Some(&f) => f,
                            None => return Err(EngineError::Illegal("施放哪一面选得不对".into())),
                        },
                        Some(a) => return Err(EngineError::Illegal(format!("要选施放哪一面，不能 {a:?}"))),
                        None => {
                            let c = &self.obj(card).card;
                            let options = ways.iter().map(|w| Opt::CardName(w.map_or(&c.name, |i| &c.faces[i].name).clone())).collect();
                            return Ok(NodeResult::Need(Decision::PickOptions { player: you, source: Some(card), purpose: Purpose::CastCard, options, min: 1, max: 1 }));
                        }
                    },
                };
                self.fx.scratch.face = Some(f);
                f
            };
            let face_choices = crate::decision::Choices { face, ..Default::default() };
            let def = if face.is_some() { self.cast_def(card, &face_choices) } else { self.obj(card).def.clone() };
            // 地：照规则下这张地（只在他的回合、还有下地次数时，305.2–305.3），不是施放；
            // 选了市镇的历险面（face = Some(i)）时看所选那一面，不能因为正面是地就当成下地
            let playing_land = face.map_or_else(|| self.chars(card).is(CardType::Land), |_| def.types.has(CardType::Land));
            if playing_land {
                if self.may_play_land_now(you, card) {
                    self.play_land(you, card, false);
                }
                self.next_play_card();
                continue;
            }
            // 模式
            if let Some(m) = def.spell.as_ref().and_then(|s| s.modes.as_ref()) {
                if self.fx.scratch.modes.is_none() {
                    // 可重复选的模式按次数重复列出（card/effects/flow_rare.rs），回答是选项下标
                    let list = crate::card::effects::flow_rare::mode_options(m, &(0..m.choices.len()).collect::<Vec<_>>());
                    match answer.take() {
                        Some(Action::PickOptions { picks }) => {
                            let chosen: Vec<usize> = picks.iter().filter_map(|&i| list.get(i).copied()).collect();
                            if !crate::card::effects::flow_rare::modes_ok(m, &chosen) {
                                return Err(EngineError::Illegal("模式选得不对".into()));
                            }
                            self.fx.scratch.modes = Some(chosen)
                        }
                        Some(a) => return Err(EngineError::Illegal(format!("要选模式，不能 {a:?}"))),
                        None => {
                            let (min, max) = self.mode_bounds(m, card, you);
                            let options = list.iter().map(|&i| Opt::Mode(i)).collect();
                            return Ok(NodeResult::Need(Decision::PickOptions { player: you, source: Some(card), purpose: Purpose::CastMode, options, min: min.min(list.len()), max: max.min(list.len()) }));
                        }
                    }
                }
            }
            let modes = self.fx.scratch.modes.clone().unwrap_or_default();
            let ab = self.spell_ability(&def, &modes).unwrap_or_default();
            // 付费：有要付的就问施放者付不付（付不起就不施放）
            let cost = self.play_cost(pl, you, card, &def, &modes, &face_choices);
            // 费用里要宣告的 X：主费用带 X 的（付它的法术力费用施放），和附加费用里的「付 X 点生命」「弃 X 张牌」（毒雨倾盆，
            // 「不支付法术力费用」时照样由施放者选）。法术力费用里有 {X}、这次又不付它的，X 只能是 0（107.3b）
            let has_x = crate::casting::variable_costs::announces_x(&cost) && (cost.mana.x > 0 || def.mana_cost.x == 0);
            let payer = Who::Defined(Defined::You);
            // 这笔费用是这个咒语的（601.2h）：来源是要施放的牌，不是让你施放它的那张。
            // 付的「牺牲了谁」才记在它自己名下（燔祭读 Sacrificed$CardManaCost），问句和战报也写它的名字；
            // 数量按目标算的（搜集证据 X，X 是目标的总法术力值）读它自己的目标
            let cast_item = |g: &Game| StackItem { source: card, controller: you, x: 0, ctx: TriggerCtx::for_cost(&g.fx.scratch.targets, None), ..item.clone() };
            // 先宣告 X 再选目标（601.2b、601.2c）：目标数、能指谁都可能随 X 变（火风暴「X 个目标」）
            if has_x && self.fx.scratch.paid.is_none() {
                if self.kw.gate.is_none() {
                    self.kw.gate = Some(crate::keywords::GateRun { payers: vec![you], idx: 0, confirmed: false, picks: vec![], x: 0, paid: false, x_chosen: false, partial: vec![], delve: None });
                }
                self.kw.gate_spell = Some(card);
                let limit = def.spell.as_ref().and_then(|s| self.x_limits(s, card, you).0);
                let it = cast_item(self);
                let fits = |g: &Game, x: u32| limit.map_or(true, |m| x <= m) && g.x_targets_possible(&ab, card, you, x);
                match self.gate_pick_x(&cost, &payer, None, &it, &mut answer, &fits)? {
                    Some(crate::casting::costs::GateStep::Ask(d)) => return Ok(NodeResult::Need(d)),
                    Some(crate::casting::costs::GateStep::Done(_)) => {
                        self.next_play_card();
                        continue;
                    }
                    None => {}
                }
            }
            let cast_x = if has_x { self.fx.scratch.paid.or(self.kw.gate.as_ref().map(|r| r.x)) } else { None };
            // 目标
            while self.fx.scratch.targets.len() < ab.slots.len() {
                let slot = &ab.slots[self.fx.scratch.targets.len()];
                let options = self.legal_targets_after(&ab, self.fx.scratch.targets.len(), card, you, cast_x, &self.fx.scratch.targets);
                let (min, max) = self.slot_bounds(slot, card, you, cast_x);
                let max = max.min(options.len());
                if options.len() < min {
                    break;
                }
                let pick = match answer.take() {
                    Some(Action::PickTargets { targets }) => {
                        self.check_slot_shape(slot, &targets)?;
                        if targets.len() < min || targets.len() > max || targets.iter().any(|t| !options.contains(t)) {
                            return Err(EngineError::Illegal("目标选得不对".into()));
                        }
                        targets
                    }
                    Some(a) => return Err(EngineError::Illegal(format!("要选目标，不能 {a:?}"))),
                    // X＝0 的「X 个目标」：没有要选的
                    None if max == 0 && cast_x.is_some() => Vec::new(),
                    None if options.len() == min && min == max => options,
                    None => return Ok(NodeResult::Need(Decision::PickTargets { player: you, source: Some(card), purpose: Purpose::CastTargets, options, min, max })),
                };
                self.fx.scratch.targets.push(pick);
            }
            if self.fx.scratch.targets.len() == ab.slots.len() {
                let spell_x = cast_x.unwrap_or(0);
                let cast_item = StackItem { x: spell_x, ..cast_item(self) };
                if self.fx.scratch.paid.is_none() && (!cost.mana.is_free() || !cost.parts.is_empty()) {
                    // 付费的是施放者：先把闸门的付费者定成他，run_gate 接着跑（要选 X 的上面已经开好、选好了）
                    if self.kw.gate.is_none() {
                        self.kw.gate = Some(crate::keywords::GateRun { payers: vec![you], idx: 0, confirmed: false, picks: vec![], x: 0, paid: false, x_chosen: false, partial: vec![], delve: None });
                    }
                    self.track.last_paid.clear();
                    self.kw.gate_spell = Some(card);
                    let step = self.run_gate(&cost, &payer, None, &cast_item, answer.take())?;
                    if matches!(step, crate::casting::costs::GateStep::Done(_)) {
                        self.kw.gate_spell = None;
                    }
                    match step {
                        crate::casting::costs::GateStep::Ask(d) => return Ok(NodeResult::Need(d)),
                        crate::casting::costs::GateStep::Done(false) => {
                            self.next_play_card();
                            continue;
                        }
                        crate::casting::costs::GateStep::Done(true) => {
                            self.fx.scratch.paid_mana.extend(std::mem::take(&mut self.track.last_paid));
                        }
                    }
                }
                self.fx.scratch.paid = Some(spell_x);
                // 增幅是可选的附加费用，免费施放也能付（601.2b、601.2f）：等时权杖施放欧琳的吟颂也能增幅。
                // 以这张牌为来源问，确认框写「欧琳的吟颂：要支付{W}吗？」；不付就照常施放、不算增幅
                let kick_item = cast_item;
                let open_gate = |g: &mut Game| {
                    if g.kw.gate.is_none() {
                        g.kw.gate = Some(crate::keywords::GateRun { payers: vec![you], idx: 0, confirmed: false, picks: vec![], x: 0, paid: false, x_chosen: false, partial: vec![], delve: None });
                    }
                };
                // 每一笔可选费用实收多少＝加上它的总费用减去没加它的（601.2f：减费是对总费用减的，主费用用不完的减到附加费用上）
                let way = |g: &Game| crate::decision::Choices { kicked: g.fx.scratch.kicked == Some(true), optional_costs: g.fx.scratch.opt_paid.clone(), times: g.fx.scratch.times, ..face_choices.clone() };
                let extra = |g: &Game, own: &Cost, with: crate::decision::Choices| -> Cost {
                    if own.mana.x > 0 {
                        return own.clone();
                    }
                    let before = g.play_total(pl, you, card, &def, &modes, &way(g), spell_x).mana;
                    let after = g.play_total(pl, you, card, &def, &modes, &with, spell_x).mana;
                    Cost { mana: after.minus(&before), ..own.clone() }
                };
                if self.fx.scratch.kicked.is_none() {
                    let mut kicked = false;
                    let k = self.cast_view(card, &face_choices).kicker_cost(card);
                    if let Some(k) = k.map(|k| extra(self, &k, crate::decision::Choices { kicked: true, ..way(self) })) {
                        open_gate(self);
                        self.track.last_paid.clear();
                        match self.run_gate(&k, &Who::Defined(Defined::You), None, &kick_item, answer.take())? {
                            crate::casting::costs::GateStep::Ask(d) => return Ok(NodeResult::Need(d)),
                            crate::casting::costs::GateStep::Done(paid) => {
                                if paid {
                                    self.fx.scratch.paid_mana.extend(std::mem::take(&mut self.track.last_paid));
                                }
                                kicked = paid;
                            }
                        }
                    }
                    self.fx.scratch.kicked = Some(kicked);
                }
                let kicked = self.fx.scratch.kicked.unwrap_or(false);
                // 关键字的可选附加费用同理（601.2b）：恳求魔镜免费施放第二张恳求魔镜也能加码，伤亡、子嗣照问。
                // 要另作选择的（赠礼选对手、共谋横置生物、连用改模式）结算中施放不问
                // 卡面写的「你可以……作为附加费用」（致命掩盖搜集证据）也问，付了记成 OPTIONAL_PAID
                let opts: Vec<_> = self
                    .optional_costs_by(you, card, &face_choices)
                    .into_iter()
                    .enumerate()
                    .filter(|(_, (k, _))| matches!(k, crate::keywords::cast::OptKind::Buyback | crate::keywords::cast::OptKind::Optional | crate::keywords::cast::OptKind::Bargain | crate::keywords::cast::OptKind::Casualty | crate::keywords::cast::OptKind::Offspring | crate::keywords::cast::OptKind::Kicker2))
                    .collect();
                while let Some((i, (kind, c))) = opts.get(self.fx.scratch.kw_opts.0) {
                    let mut with = way(self);
                    with.optional_costs.push(*i);
                    let c = extra(self, c, with);
                    open_gate(self);
                    self.track.last_paid.clear();
                    match self.run_gate(&c, &Who::Defined(Defined::You), None, &kick_item, answer.take())? {
                        crate::casting::costs::GateStep::Ask(d) => return Ok(NodeResult::Need(d)),
                        crate::casting::costs::GateStep::Done(paid) => {
                            if paid {
                                self.fx.scratch.paid_mana.extend(std::mem::take(&mut self.track.last_paid));
                                self.fx.scratch.kw_opts.1 |= match kind {
                                    crate::keywords::cast::OptKind::Optional => OPTIONAL_PAID,
                                    crate::keywords::cast::OptKind::Buyback => BUYBACK_PAID,
                                    k => k.bit(),
                                };
                                self.fx.scratch.opt_paid.push(*i);
                            }
                            self.fx.scratch.kw_opts.0 += 1;
                        }
                    }
                }
                // 多重增幅、复诵、班组：想付几次付几次，付一次再问下一次，不付就停
                while !self.fx.scratch.times_done {
                    let own = self.repeatable_cost(card, &face_choices);
                    // 减费减到一点不收的付不完：最多照这么多次
                    let Some(own) = own.filter(|_| self.fx.scratch.times < 20) else {
                        self.fx.scratch.times_done = true;
                        break;
                    };
                    let mut with = way(self);
                    with.times += 1;
                    let c = extra(self, &own, with);
                    open_gate(self);
                    self.track.last_paid.clear();
                    match self.run_gate(&c, &Who::Defined(Defined::You), None, &kick_item, answer.take())? {
                        crate::casting::costs::GateStep::Ask(d) => return Ok(NodeResult::Need(d)),
                        crate::casting::costs::GateStep::Done(true) => {
                            self.fx.scratch.paid_mana.extend(std::mem::take(&mut self.track.last_paid));
                            self.fx.scratch.times += 1;
                        }
                        crate::casting::costs::GateStep::Done(false) => self.fx.scratch.times_done = true,
                    }
                }
                let mut kw_bits = self.fx.scratch.kw_opts.1;
                if self.fx.scratch.times > 0 && self.repeatable_is_replicate(card, &face_choices) {
                    kw_bits |= crate::keywords::paid::REPLICATE;
                }
                let targets = std::mem::take(&mut self.fx.scratch.targets);
                self.cast_during_resolution(you, card, ab, targets, pl, spell_x, kicked, kw_bits, face.map(|_| (def.clone(), face_choices.clone())));
            }
            self.next_play_card();
        }
        Ok(NodeResult::Done)
    }

    /// 这样施放这张牌要付的费用。
    fn play_cost(&self, pl: &Play, you: PlayerId, card: ObjectId, def: &crate::card::CardDef, modes: &[usize], face: &crate::decision::Choices) -> Cost {
        // X 留着，付费时由施放者选
        let mut cost = self.play_total(pl, you, card, def, modes, face, 0);
        cost.mana.x = self.play_base(pl, you, card, def).mana.x;
        cost
    }

    /// 这样施放的主费用（还没加附加费用、没套加减费）。
    fn play_base(&self, pl: &Play, you: PlayerId, card: ObjectId, def: &crate::card::CardDef) -> Cost {
        match (&pl.alt_cost, pl.free) {
            (_, true) => Cost::default(),
            // 替代费用里的 X 是这张牌的法术力值（「按它的法术力值付生命」），在这里落成具体数量；附加费用里的 X 是另一回事，由施放者选
            (Some(PlayCost::Fixed(c)), _) => {
                let mv = def.mana_cost.mana_value();
                let mut out = Cost { parts: vec![], ..c.clone() };
                for p in &c.parts {
                    match p {
                        CostPart::Scaled { n: Some(Amount::X), .. } => out.parts.extend(self.concrete_cost(&Cost { parts: vec![p.clone()], ..Cost::default() }, card, you, mv, &TriggerCtx::default()).parts),
                        _ => out.parts.push(p.clone()),
                    }
                }
                out
            }
            (Some(PlayCost::Suspend), _) => def
                .keywords
                .iter()
                .find_map(|k| if let crate::card::Keyword::Suspend(_, c) = k { Some(c.clone()) } else { None })
                .unwrap_or_default(),
            // 付它的法术力费用施放：X 留着，付费时由施放者选（不付法术力费用时 X 只能是 0，107.3）
            (None, false) => Cost { mana: def.mana_cost.clone(), ..Cost::default() },
        }
    }

    /// 总费用（601.2f）：主费用＋必付的附加费用＋选了付的增幅、可选费用、付几次的那笔，再套加减费。
    /// `way`：施放的那一面和选了付哪些；它们的非法术力部分由各自那一问收，这里只并法术力。`x`：主费用里 X 已选的值。
    #[allow(clippy::too_many_arguments)]
    fn play_total(&self, pl: &Play, you: PlayerId, card: ObjectId, def: &crate::card::CardDef, modes: &[usize], way: &crate::decision::Choices, x: u32) -> Cost {
        if let std::borrow::Cow::Owned(view) = self.cast_view(card, way) {
            return view.play_total(pl, you, card, def, modes, way, x);
        }
        let mut cost = self.play_base(pl, you, card, def);
        let has_x = cost.mana.x > 0;
        if has_x {
            cost.mana = cost.mana.with_x(x);
        }
        // 附加费用不是法术力费用，「不支付法术力费用」也照付（601.2b、118.8d）：分级、狂欢选的模式各自的费用，必付的附加费用
        if self.chars(card).keywords.iter().any(|k| matches!(k, crate::card::Keyword::Spree | crate::card::Keyword::Tiered)) || !def.ext.mode_costs.is_empty() {
            for c in modes.iter().filter_map(|&m| def.ext.mode_costs.get(m)) {
                cost.mana = cost.mana.plus(&c.mana);
                cost.parts.extend(c.parts.iter().cloned());
            }
        }
        if let [c] = def.ext.additional.as_slice() {
            cost.mana = cost.mana.plus(&c.mana);
            cost.parts.extend(c.parts.iter().cloned());
        }
        cost.mana = cost.mana.reduce_generic(pl.reduce).plus(&pl.raise);
        // 指挥官税照付（903.8）：「不支付法术力费用」不免税
        if !pl.copy {
            cost.mana = cost.mana.plus(&self.commander_tax(card, self.obj(card).zone));
        }
        if way.kicked {
            if let Some(k) = self.kicker_cost(card) {
                cost.mana = cost.mana.plus(&k.mana);
            }
        }
        if !way.optional_costs.is_empty() {
            let opts = self.optional_costs_by(you, card, way);
            for (_, c) in way.optional_costs.iter().filter_map(|&i| opts.get(i)) {
                cost.mana = cost.mana.plus(&c.mana);
            }
        }
        if way.times > 0 {
            if let Some(c) = self.repeatable_cost(card, way) {
                cost.mana = cost.mana.plus(&c.times(way.times).mana);
            }
        }
        // 费用改变照套（601.2f）：结算中施放也是施放，「不支付法术力费用」时加费、三定法球的下限都还要付；施放者是 `you` 而非牌原拥有者
        let choices = crate::decision::Choices { alt: pl.free.then_some(crate::decision::AltCast::Free), ..way.clone() };
        let _casting = crate::track::CastingGuard::enter(card, you, self.obj(card).zone);
        let mut delta = self.spell_cost_changes(you, card, &choices, def, &mut cost.mana, &mut cost.parts);
        delta += self.kw_reductions(you, card, &choices);
        cost.mana = if delta < 0 { cost.mana.reduce_generic((-delta) as u32) } else { ManaCost { generic: cost.mana.generic + delta as u32, ..cost.mana } };
        // 带 X 的费用 X 付费时才选，这里算下限会按 X＝0 多收，留给付费那一步
        if !has_x {
            self.stx_min_cost(card, 0, &mut cost.mana);
        }
        if let Some(any_type) = pl.any_mana {
            crate::statics::stx_any_mana(&mut cost.mana, any_type);
        }
        cost
    }

    /// 正在为结算中施放的哪张牌付费（选 X、付附加费用）：AI 按「这张咒语 X 取几最好」来答。
    pub fn paying_to_cast(&self) -> Option<ObjectId> {
        self.kw.gate_spell.filter(|_| self.kw.gate.is_some())
    }

    fn next_play_card(&mut self) {
        let s = &mut self.fx.scratch;
        if !s.objects.is_empty() {
            s.objects.remove(0);
        }
        s.modes = None;
        s.face = None;
        s.targets.clear();
        s.paid = None;
        s.paid_mana.clear();
        s.kicked = None;
        s.kw_opts = (0, 0);
        s.opt_paid.clear();
        s.times = 0;
        s.times_done = false;
        // 选了 X 却没施放成的，闸门别留给下一张
        self.kw.gate = None;
        self.kw.gate_spell = None;
    }

    /// 放上堆叠（费用已经付过）。算作施放了一个咒语：计入本回合施放数、触发「每当你施放」。
    fn cast_during_resolution(&mut self, player: PlayerId, card: ObjectId, ab: crate::card::Ability, targets: Vec<Vec<Target>>, pl: &Play, x: u32, kicked: bool, kw_bits: u16, face: Option<(Arc<crate::card::CardDef>, crate::decision::Choices)>) {
        let times = self.fx.scratch.times;
        let multi = times > 0 && self.cast_keywords(card).iter().any(|k| matches!(k, crate::card::Keyword::Multikicker(_)));
        let kicked = kicked || multi || kw_bits & crate::keywords::paid::KICKER2 != 0;
        let from = self.obj(card).zone;
        let on_stack = if pl.copy || from == Zone::Gone {
            let def = self.obj(card).def.clone();
            let id = self.create_card(player, def, Zone::Stack);
            self.obj_mut(id).token = true;
            id
        } else {
            self.move_card_raw(card, Zone::Stack)
        };
        self.carry_paid_to_stack(card, on_stack);
        let paid_mana = std::mem::take(&mut self.fx.scratch.paid_mana);
        if !paid_mana.is_empty() {
            let mut colors = 0u8;
            for p in &paid_mana {
                if p.mana.color < 5 {
                    colors |= 1 << p.mana.color;
                }
            }
            let spent = paid_mana.len().min(u16::MAX as usize) as u16;
            let o = self.obj_mut(on_stack);
            o.ext.colors_spent = colors;
            o.ext.mana_spent = spent;
            self.track.spent.insert(on_stack, crate::track::Spent::of(&paid_mana));
        }
        let serial = self.next_timestamp();
        {
            let o = self.obj_mut(on_stack);
            o.controller = player;
            o.flashback = pl.exile_after;
            o.kicked = kicked;
            o.ext.kw_paid |= kw_bits & !(OPTIONAL_PAID | BUYBACK_PAID);
            o.ext.buyback = kw_bits & BUYBACK_PAID != 0;
            o.ext.times = times;
            o.ext.optional_paid = kw_bits & OPTIONAL_PAID != 0;
            if kicked && !multi {
                o.ext.kw_paid |= crate::keywords::paid::KICKER1;
            }
            o.x = x;
            o.ext.stack_serial = serial;
            o.ext.cast_from = Some(from);
        }
        // 施放的是另一面：堆叠上的咒语只有那一面（冒险结算后进放逐区「冒险中」由 cast_as 记）
        if let Some((def, c)) = &face {
            self.cast_as(on_stack, def.clone(), c);
        }
        // 面朝下的 2/2 咒语（Illusionary Mask）：没翻回正面前造成／受到伤害、横置时先翻回正面
        let ab = if pl.face_down {
            let c = crate::decision::Choices { face_down: true, ..Default::default() };
            let card_def = self.obj(on_stack).card.clone();
            self.cast_as(on_stack, crate::faces::face_down_def_of(&card_def), &c);
            if pl.mask_flip {
                self.mem.mask_flip.insert(on_stack);
            }
            crate::card::Ability::default()
        } else {
            ab
        };
        let has_ability = !ab.slots.is_empty() || !ab.nodes.is_empty();
        self.stack.push(StackItem {
            card: Some(on_stack),
            source: on_stack,
            controller: player,
            ability: has_ability.then(|| Arc::new(ab)),
            targets: targets.clone(),
            x,
            kicked,
            ctx: TriggerCtx { serial, ..TriggerCtx::default() },
            optional: false,
        });
        self.refresh();
        *self.kw.spells_cast.entry(player).or_insert(0) += 1;
        self.note_spell_cast(player, on_stack);
        self.emit(Event::SpellCast { player, card: on_stack, targets: targets.clone() });
        self.note_targets(player, on_stack, serial, true, &targets);
    }
}
