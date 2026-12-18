//! 开发者模式（对应 Forge 的 Dev Mode）：凭空放牌、改生命、加法术力、动指示物、换区、搜牌、不限地数、免费施放、
//! 操控掷骰结果、直接获胜。给 DIY 作者试牌、复现局面用；联机局不开（sidecar 那边拦）。
//!
//! 每个动作和一次提交一样走主循环：改完照常结算状态动作、把触发放上堆叠；进战场照常过替代效果与进场触发。
//! 动作中途要问人（替代效果选择之类）时也照 [`crate::suspend`] 的回放办法停下来问，所以动作本身要能原样重做（[`DevOp`] 可克隆）。

use std::sync::Arc;

use crate::card::{CardDef, CounterKind};
use crate::decision::EngineError;
use crate::events::Event;
use crate::ids::{ObjectId, PlayerId};
use crate::mana::{Mana, ManaVia};
use crate::pipeline::MoveOpts;
use crate::state::{Game, Zone};

/// 鹏洛客异能里造徽记的那条效果（名字以 Emblem 开头的 Effect），选模式的异能也找。
pub fn emblem_spec(walker: &CardDef) -> Option<&crate::card::effects::flow::EffectSpec> {
    fn in_ability(a: &crate::card::ability::Ability) -> Option<&crate::card::effects::flow::EffectSpec> {
        a.nodes.iter().find_map(|n| match &n.effect {
            crate::card::ability::Effect::Flow(f) => match f.as_ref() {
                crate::card::effects::flow::FlowEffect::CreateEffect(spec) if spec.name.as_deref().is_some_and(|name| name.starts_with("Emblem")) => Some(spec.as_ref()),
                _ => None,
            },
            _ => None,
        }).or_else(|| a.modes.as_ref().and_then(|m| m.choices.iter().find_map(in_ability)))
    }
    fn in_replacement(action: &crate::card::replacement::ReplAction) -> Option<&crate::card::effects::flow::EffectSpec> {
        use crate::card::replacement::ReplAction;
        match action {
            ReplAction::Instead(a) | ReplAction::Updated(a) | ReplAction::Redirect { then: a, .. } => in_ability(a),
            ReplAction::Then(inner, a) | ReplAction::Before(a, inner) => in_ability(a).or_else(|| in_replacement(inner)),
            _ => None,
        }
    }
    // 忠诚异能最常见；也有咒语本身、触发式异能、进场时（ETBReplacement，提伯特）给的徽记
    walker.activated.iter().find_map(|a| in_ability(&a.ability))
        .or_else(|| walker.spell.as_ref().and_then(in_ability))
        .or_else(|| walker.triggers.iter().find_map(|t| in_ability(&t.ability)))
        .or_else(|| walker.replacements.iter().find_map(|r| in_replacement(&r.action)))
}

/// 开着的开发者开关（随局面一起复制、回放）。
#[derive(Clone, Debug, Default)]
pub struct DevState {
    /// 这些牌手每回合放地不限次数
    pub unlimited_lands: Vec<PlayerId>,
    /// 这些牌手施放咒语不用付法术力费用（其余费用照付）
    pub free_spells: Vec<PlayerId>,
    /// 接下来几次掷骰的结果（先进先出；超出骰面的按骰面截断）
    pub rigged_rolls: Vec<i32>,
}

#[derive(Clone, Debug)]
pub enum DevOp {
    /// 凭空放几张牌进某区。进战场的照常进场（替代效果、进场触发）；`ready`＝不算召唤失调；进牌库的 `bottom` 放底下
    Put { owner: PlayerId, def: Arc<CardDef>, zone: Zone, count: u32, ready: bool, bottom: bool },
    /// 产生几个衍生物
    Token { owner: PlayerId, def: Arc<CardDef>, count: u32 },
    /// 把一张牌换到某区（照常换区：替代效果、离场／进场触发都算）
    Move { card: ObjectId, zone: Zone, bottom: bool },
    /// 移出对局（不经任何区、不触发）
    Remove { card: ObjectId },
    Tap { card: ObjectId, tapped: bool },
    /// 永久物上的指示物：正数放、负数移走
    Counters { card: ObjectId, kind: CounterKind, delta: i32 },
    /// 牌手身上的指示物（毒性、能量……）
    PlayerCounters { player: PlayerId, kind: CounterKind, delta: i32 },
    Life { player: PlayerId, life: i32 },
    /// 往法术力池里加：颜色下标 0–4 是白蓝黑红绿，5 是无色
    Mana { player: PlayerId, colors: Vec<usize>, amount: u32 },
    UnlimitedLands { player: PlayerId, on: bool },
    FreeSpells { player: PlayerId, on: bool },
    /// 下一次掷骰掷出这个数
    RigRoll { result: i32 },
    /// 这位牌手（和队友）直接获胜：其余牌手全部出局
    Win { player: PlayerId },
    /// 洗牌库
    Shuffle { player: PlayerId },
    /// 摆一个局面（Forge 的 Setup Game State）：写到的区整个换掉，堆叠与战斗清空；给了回合与步骤就跳过去
    Setup(Box<StateSpec>),
    /// 加摆（故事模式的开局铺场）：写到的牌另外加进去，原有的牌、回合、步骤、堆叠都不动；生命等牌手数值照写的换
    Add(Box<StateSpec>),
}

/// 一份局面（sidecar 从 Forge 的局面文件读出来，牌名已换成定义）。
#[derive(Clone, Debug, Default)]
pub struct StateSpec {
    pub turn: Option<u32>,
    pub active: Option<PlayerId>,
    pub step: Option<crate::state::Step>,
    pub players: Vec<PlayerSpec>,
    /// 昼夜（726）：Some(true) 白天、Some(false) 夜晚；不写不动
    pub day: Option<bool>,
}

#[derive(Clone, Debug, Default)]
pub struct PlayerSpec {
    pub life: Option<i32>,
    pub lands_played: Option<u32>,
    /// 牌手指示物；给了就整个换掉
    pub counters: Option<Vec<(CounterKind, i32)>>,
    /// 法术力池（颜色下标）；给了就整个换掉
    pub mana: Option<Vec<usize>>,
    /// 写到的区：区里原有的牌移出对局，换成这些（牌库第一张是顶）
    pub zones: Vec<(Zone, Vec<CardSpec>)>,
    /// 给这位牌手放上这几张鹏洛客的徽记（114；按鹏洛客的牌找它异能里那条 Emblem 效果）
    pub emblems: Vec<Arc<CardDef>>,
    /// 开局就是君主（724）
    pub monarch: bool,
    /// 开局就有主动权（725；不会因此冒险进入地下城）
    pub initiative: bool,
    /// 开局就有城市的祝福（702.131）
    pub blessing: bool,
}

#[derive(Clone, Debug)]
pub struct CardSpec {
    pub def: Arc<CardDef>,
    pub token: bool,
    pub tapped: bool,
    /// 召唤失调（Forge 的 SummonSick；不写就不算失调）
    pub sick: bool,
    pub counters: Vec<(CounterKind, i32)>,
    pub damage: i32,
    /// 局面文件里的编号（`Id:`），结附用
    pub id: Option<u32>,
    /// 结附在哪个编号上（`AttachedTo:`）
    pub attached_to: Option<u32>,
    /// 摆复杂开局用的牵连（主人与操控者不同、挂在牌手身上、被谁放逐着），见 [`CardLinks`]
    pub links: CardLinks,
}

/// 面朝下怎么来的（708）
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FaceDownAs {
    /// 照这张牌自己的面朝下异能（变身、伪装）：有变身费用的照常付费翻回来
    Own,
    /// 显化（701.40）：是生物牌就能付法术力费用翻面
    Manifest,
}

/// 一张牌和别人的牵连、开局就带着的状态（故事铺场、残局）：「被对手偷走的生物」「挂在你身上的诅咒」
/// 「被放逐祭司扣着的牌」「扣着的变身牌」「已经转化的狼人」「被冻住、被激怒的生物」「指定了牌名的针」「克隆的复制品」。
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CardLinks {
    /// 主人（`Owner:`）：不写就是列在谁名下谁拥有。和列在的那一方不同时，这张牌归主人、由那一方永久操控（只在战场上）
    pub owner: Option<PlayerId>,
    /// 结附在这位牌手身上（`AttachedToPlayer:`，诅咒）
    pub attached_player: Option<PlayerId>,
    /// 被这个编号的永久物放逐着，它离场就回来（`ExiledBy:`，放逐祭司、遗忘之环那种；只在放逐区）
    pub exiled_by: Option<u32>,
    /// 主人可以从放逐区照费用施放、当地下（`CastFromExile`，冒险装备：不占手牌；只在放逐区）
    pub cast_from_exile: bool,
    /// 面朝下（`FaceDown`／`FaceDown:Manifest`；只在战场上）
    pub face_down: Option<FaceDownAs>,
    /// 双面牌背面朝上（`Transformed`；只在战场上）
    pub transformed: bool,
    /// 横置着、不会在下一个重置步骤重置（`Frozen`）
    pub frozen: bool,
    /// 被对手激怒（`Goaded`，一直有效：每次战斗都得攻击，可以的话不攻击激怒它的人）
    pub goaded: bool,
    /// 是这个编号的永久物的复制品（`CopyOf:`，克隆那种）
    pub copy_of: Option<u32>,
    /// 进场时说过的牌名（`Named:`，针锋相对、扼制那种）
    pub named: Vec<String>,
    /// 进场时选的颜色（`ChosenColor:`，护盾、天谴那种）
    pub chosen_colors: Vec<crate::mana::Color>,
    /// 进场时选的类别（`ChosenType:`，鲜明的类别领主那种）
    pub chosen_types: Vec<String>,
}

/// 这张牌多带一条「你可以从放逐区使用它」：和牌自带的区外许可走同一条路（施放清单、下地、区外可用牌的展示）
fn castable_from_exile(def: &Arc<CardDef>) -> Arc<CardDef> {
    use crate::card::statics::{restrictions::MayPlayExt, StaticAbility, StaticDef};
    let valid = crate::card::filter::valid::ValidExpr::parse("Card.Self").expect("Card.Self 总读得懂");
    let mut def = (**def).clone();
    def.statics.push(StaticAbility { def: StaticDef::MayPlay { valid, zones: vec![Zone::Exile], free: false, extra: None, ext: Box::new(MayPlayExt::default()) }, condition: None, anywhere: true });
    Arc::new(def)
}

impl Game {
    /// 执行一个开发者动作，之后照常推进到下一个待决问题。
    pub fn dev(&mut self, op: DevOp) -> Result<Vec<Event>, EngineError> {
        self.settled = false;
        if self.game_over.is_some() {
            return Err(EngineError::GameOver);
        }
        if self.mid_question().is_some() {
            return Err(EngineError::Illegal("事件做到一半在等人回答，先回答再用开发者工具".into()));
        }
        let base = self.clone();
        if let Err(e) = self.dev_apply(&op) {
            *self = base;
            return Err(e);
        }
        self.run();
        Ok(self.mid_settle(base, crate::suspend::Op::Dev(op)))
    }

    pub(crate) fn dev_apply(&mut self, op: &DevOp) -> Result<(), EngineError> {
        let bad = |why: &str| EngineError::Illegal(why.into());
        let check_player = |g: &Game, p: PlayerId| if p.index() < g.players.len() { Ok(()) } else { Err(bad("没有这位牌手")) };
        let check_card = |g: &Game, c: ObjectId| {
            if (c.0 as usize) < g.objects.len() && g.obj(c).zone != Zone::Gone {
                Ok(())
            } else {
                Err(bad("这张牌已经不在了"))
            }
        };
        match op {
            DevOp::Put { owner, def, zone, count, ready, bottom } => {
                check_player(self, *owner)?;
                for _ in 0..(*count).clamp(1, 60) {
                    match zone {
                        Zone::Battlefield => {
                            // 先放在游戏外的放逐区再换进战场：照常过进场的替代效果与触发
                            let staged = self.create_card(*owner, def.clone(), Zone::Exile);
                            if let Some(id) = self.move_object(staged, Zone::Battlefield, MoveOpts::default()) {
                                if *ready && self.obj(id).zone == Zone::Battlefield {
                                    self.obj_mut(id).controlled_since = 0;
                                }
                            }
                        }
                        Zone::Hand | Zone::Graveyard | Zone::Exile | Zone::Library => {
                            let id = self.create_card(*owner, def.clone(), *zone);
                            if *zone == Zone::Library && *bottom {
                                let library = &mut self.player_mut(*owner).library;
                                library.retain(|x| *x != id);
                                library.insert(0, id);
                            }
                        }
                        _ => return Err(bad("只能放进手牌、战场、坟墓场、放逐区或牌库")),
                    }
                }
            }
            DevOp::Token { owner, def, count } => {
                check_player(self, *owner)?;
                let batch = self.begin_token_batch();
                for _ in 0..(*count).clamp(1, 60) {
                    if self.create_token(*owner, def.clone(), false).is_none() { break }
                }
                self.end_token_batch(batch);
            }
            DevOp::Move { card, zone, bottom } => {
                check_card(self, *card)?;
                if !matches!(zone, Zone::Hand | Zone::Graveyard | Zone::Exile | Zone::Library | Zone::Battlefield) {
                    return Err(bad("只能移到手牌、战场、坟墓场、放逐区或牌库"));
                }
                if self.obj(*card).zone == Zone::Stack {
                    return Err(bad("堆叠上的牌不能直接移走"));
                }
                if self.obj(*card).zone == *zone && *zone != Zone::Library {
                    return Ok(());
                }
                let opts = MoveOpts { bottom: *bottom, ..MoveOpts::default() };
                self.move_object(*card, *zone, opts);
            }
            DevOp::Remove { card } => {
                check_card(self, *card)?;
                if self.obj(*card).zone == Zone::Stack {
                    return Err(bad("堆叠上的牌不能直接移走"));
                }
                self.remove_from_zone_list(*card);
                self.obj_mut(*card).zone = Zone::Gone;
                for other in self.battlefield.clone() {
                    if self.obj(other).attached_to == Some(*card) {
                        self.obj_mut(other).attached_to = None;
                    }
                }
            }
            DevOp::Tap { card, tapped } => {
                check_card(self, *card)?;
                if !self.is_on_battlefield(*card) {
                    return Err(bad("只有战场上的永久物能横置或重置"));
                }
                if *tapped {
                    self.tap(*card);
                } else {
                    self.untap(*card);
                }
            }
            DevOp::Counters { card, kind, delta } => {
                check_card(self, *card)?;
                if *delta > 0 {
                    self.add_counters(*card, kind.clone(), *delta);
                } else if *delta < 0 {
                    self.remove_counters(*card, kind.clone(), -delta);
                }
            }
            DevOp::PlayerCounters { player, kind, delta } => {
                check_player(self, *player)?;
                let now = self.player(*player).counters.get(kind).copied().unwrap_or(0);
                let next = (now + delta).max(0);
                if next == 0 {
                    self.player_mut(*player).counters.remove(kind);
                } else {
                    self.player_mut(*player).counters.insert(kind.clone(), next);
                }
            }
            DevOp::Life { player, life } => {
                check_player(self, *player)?;
                self.player_mut(*player).life = *life;
            }
            DevOp::Mana { player, colors, amount } => {
                check_player(self, *player)?;
                for &color in colors.iter().filter(|c| **c <= 5) {
                    self.player_mut(*player).pool.add_n(Mana::new(color, None, ManaVia::Effect), (*amount).min(100));
                }
            }
            DevOp::UnlimitedLands { player, on } => {
                check_player(self, *player)?;
                self.dev.unlimited_lands.retain(|p| p != player);
                if *on {
                    self.dev.unlimited_lands.push(*player);
                }
            }
            DevOp::FreeSpells { player, on } => {
                check_player(self, *player)?;
                self.dev.free_spells.retain(|p| p != player);
                if *on {
                    self.dev.free_spells.push(*player);
                }
            }
            DevOp::RigRoll { result } => {
                if *result < 1 {
                    return Err(bad("掷骰结果至少是 1"));
                }
                self.dev.rigged_rolls.push(*result);
            }
            DevOp::Win { player } => {
                check_player(self, *player)?;
                let winner = *player;
                for i in 0..self.players.len() {
                    let p = PlayerId(i as u8);
                    if p != winner && !self.same_team(p, winner) && !self.player(p).lost {
                        self.lose(p);
                    }
                }
            }
            DevOp::Shuffle { player } => {
                check_player(self, *player)?;
                self.shuffle_library(*player);
            }
            DevOp::Setup(spec) => self.dev_setup(spec, false)?,
            DevOp::Add(spec) => self.dev_setup(spec, true)?,
        }
        Ok(())
    }

    /// `keep`＝加摆：不清堆叠、不跳回合、不换掉区里原有的牌，优先权也留在原处
    fn dev_setup(&mut self, spec: &StateSpec, keep: bool) -> Result<(), EngineError> {
        if spec.players.len() > self.players.len() {
            return Err(EngineError::Illegal(format!("局面写了 {} 位牌手，这局只有 {} 位", spec.players.len(), self.players.len())));
        }
        if keep {
            self.dev_place(spec, true)?;
            self.refresh();
            return Ok(());
        }
        // 堆叠、战斗、待放的触发都清掉：摆好的局面从一个干净的优先权开始
        for item in std::mem::take(&mut self.stack) {
            if let Some(card) = item.card {
                if self.obj(card).zone == Zone::Stack {
                    self.obj_mut(card).zone = Zone::Gone;
                }
            }
        }
        self.pending_triggers.clear();
        self.placing = None;
        self.resolving = None;
        self.tail.peek_subjects.clear();
        self.awaiting = None;
        self.combat = None;
        // 先跳到写明的回合与步骤：召唤失调按新回合算
        if spec.turn.is_some() || spec.active.is_some() || spec.step.is_some() {
            let active = spec.active.unwrap_or(self.active);
            if active.index() >= self.players.len() {
                return Err(EngineError::Illegal("没有这位主动牌手".into()));
            }
            self.turn = spec.turn.unwrap_or(self.turn).max(1);
            self.active = active;
            self.step = spec.step.unwrap_or(self.step);
            for p in self.turn_team() {
                self.note_turn_began(p);
            }
            if matches!(self.step, crate::state::Step::BeginCombat | crate::state::Step::DeclareAttackers) {
                self.combat = Some(Default::default());
            }
        }
        self.dev_place(spec, false)?;
        self.priority = Some(self.active);
        self.passes = 0;
        self.refresh();
        Ok(())
    }

    /// 照局面放牌、改牌手数值；`keep` 时区里原有的牌留着
    fn dev_place(&mut self, spec: &StateSpec, keep: bool) -> Result<(), EngineError> {
        let mut by_id: Vec<(u32, ObjectId)> = Vec::new();
        let mut attach: Vec<(ObjectId, u32)> = Vec::new();
        let mut exiled: Vec<(ObjectId, u32)> = Vec::new();
        let mut copies: Vec<(ObjectId, u32)> = Vec::new();
        for (i, ps) in spec.players.iter().enumerate() {
            let p = PlayerId(i as u8);
            if let Some(life) = ps.life {
                self.player_mut(p).life = life;
            }
            if let Some(n) = ps.lands_played {
                self.player_mut(p).lands_played = n;
            }
            if let Some(counters) = &ps.counters {
                self.player_mut(p).counters = counters.iter().filter(|(_, n)| *n > 0).cloned().collect();
            }
            if let Some(mana) = &ps.mana {
                self.player_mut(p).pool = Default::default();
                for &color in mana.iter().filter(|c| **c <= 5) {
                    self.player_mut(p).pool.add(Mana::new(color, None, ManaVia::Effect));
                }
            }
            for (zone, cards) in &ps.zones {
                // 这一区原有的牌移出对局（加摆时留着）
                let old: Vec<ObjectId> = match zone {
                    _ if keep && matches!(zone, Zone::Battlefield | Zone::Hand | Zone::Graveyard | Zone::Exile | Zone::Library) => vec![],
                    Zone::Battlefield => self.battlefield.iter().copied().filter(|&o| self.obj(o).controller == p).collect(),
                    Zone::Hand => self.player(p).hand.clone(),
                    Zone::Graveyard => self.player(p).graveyard.clone(),
                    Zone::Exile => self.player(p).exile.clone(),
                    Zone::Library => self.player(p).library.clone(),
                    _ => return Err(EngineError::Illegal("局面只能摆手牌、战场、坟墓场、放逐区和牌库".into())),
                };
                for o in old {
                    self.remove_from_zone_list(o);
                    self.obj_mut(o).zone = Zone::Gone;
                }
                // 牌库：文件里第一张是顶，引擎里末尾是顶
                let ordered: Vec<&CardSpec> = if *zone == Zone::Library { cards.iter().rev().collect() } else { cards.iter().collect() };
                for c in ordered {
                    // 主人另有其人：归主人、由列在的这一方永久操控（只在战场上；别的区跟着主人走）
                    let owner = c.links.owner.filter(|o| o.index() < self.players.len()).unwrap_or(p);
                    if owner != p && *zone != Zone::Battlefield {
                        return Err(EngineError::Illegal("主人和操控者不同的牌只能摆在战场上".into()));
                    }
                    if c.links.cast_from_exile && *zone != Zone::Exile {
                        return Err(EngineError::Illegal("「可以从放逐区施放」只能写在放逐区的牌上".into()));
                    }
                    let id = if c.token && *zone == Zone::Battlefield {
                        self.create_token_object(owner, c.def.clone())
                    } else {
                        let def = if c.links.cast_from_exile { castable_from_exile(&c.def) } else { c.def.clone() };
                        let id = self.create_card(owner, def, *zone);
                        self.obj_mut(id).token = c.token;
                        id
                    };
                    if owner != p {
                        let timestamp = self.next_timestamp();
                        self.fx.control.push(crate::effects::objects::ControlFx { source: None, timestamp, target: id, controller: p, until: vec![], check: None });
                        self.obj_mut(id).controller = p;
                    }
                    if let Some(q) = c.links.attached_player.filter(|q| q.index() < self.players.len()) {
                        if *zone != Zone::Battlefield {
                            return Err(EngineError::Illegal("挂在牌手身上的灵气只能摆在战场上".into()));
                        }
                        self.attach_to_player(id, q);
                    }
                    if let Some(host) = c.links.exiled_by {
                        if *zone != Zone::Exile {
                            return Err(EngineError::Illegal("「被谁放逐着」只能写在放逐区的牌上".into()));
                        }
                        exiled.push((id, host));
                    }
                    let since = if c.sick { self.turn } else { 0 };
                    let o = self.obj_mut(id);
                    o.tapped = c.tapped && *zone == Zone::Battlefield;
                    o.controlled_since = since;
                    o.damage = c.damage.max(0);
                    for (kind, n) in &c.counters {
                        if *n > 0 {
                            // 文件里写的是终值（鹏洛客进场自带的忠诚不再往上加）
                            o.counters.insert(kind.clone(), *n);
                        }
                    }
                    if let Some(n) = c.id {
                        by_id.push((n, id));
                    }
                    if let Some(target) = c.attached_to {
                        attach.push((id, target));
                    }
                    self.dev_card_state(id, *zone, &c.links)?;
                    if let Some(target) = c.links.copy_of {
                        copies.push((id, target));
                    }
                }
            }
        }
        for (card, target) in attach {
            if let Some(&(_, host)) = by_id.iter().find(|(n, _)| *n == target) {
                self.obj_mut(card).attached_to = Some(host);
            }
        }
        // 复制品：照被复制的那张现在的样子（707.2），一直是它的复制品
        for (card, target) in copies {
            let Some(&(_, model)) = by_id.iter().find(|(n, _)| *n == target) else {
                return Err(EngineError::Illegal(format!("复制品写了照编号 {target} 复制，可局面里没有这个编号")));
            };
            if !self.is_on_battlefield(card) {
                return Err(EngineError::Illegal("复制品只能摆在战场上".into()));
            }
            let def = self.copiable(model, &Default::default());
            let looks = self.look_of(model);
            self.become_copy(card, def, looks, vec![]);
        }
        // 被放逐着：记成「以它放逐的牌」，它离场就回来（同放逐祭司结算时的 tail_link）
        for (card, target) in exiled {
            let Some(&(_, host)) = by_id.iter().find(|(n, _)| *n == target) else {
                return Err(EngineError::Illegal(format!("放逐区的牌写了被编号 {target} 放逐，可局面里没有这个编号")));
            };
            if !self.is_on_battlefield(host) {
                return Err(EngineError::Illegal(format!("放逐它的编号 {target} 不在战场上")));
            }
            self.track.exiled_with.insert(card, host);
            self.tail_link(host, card, None, None);
        }
        for (i, ps) in spec.players.iter().enumerate() {
            let p = PlayerId(i as u8);
            for walker in &ps.emblems {
                self.grant_emblem(p, walker)?;
            }
            // 开局就有的身份：君主、主动权（不冒险进入地下城）、城市的祝福
            if ps.monarch {
                self.fx.monarch = Some(p);
            }
            if ps.initiative {
                self.seat.initiative = Some(p);
            }
            if ps.blessing && !self.kw.blessed.contains(&p) {
                self.kw.blessed.push(p);
            }
        }
        if let Some(day) = spec.day {
            self.day_night.day = Some(day);
        }
        Ok(())
    }

    /// 一张刚摆上的牌开局就带着的状态：面朝下、转化、冻住、激怒、进场时的选择
    fn dev_card_state(&mut self, id: ObjectId, zone: Zone, links: &CardLinks) -> Result<(), EngineError> {
        let on_bf = zone == Zone::Battlefield;
        if (links.face_down.is_some() || links.transformed || links.frozen || links.goaded || links.copy_of.is_some()) && !on_bf {
            return Err(EngineError::Illegal("面朝下、转化、冻住、激怒、复制品只能摆在战场上".into()));
        }
        if links.transformed {
            let Some(back) = self.back_of(id) else {
                return Err(EngineError::Illegal(format!("「{}」不是双面牌，没有背面可转", self.obj(id).card.name)));
            };
            self.set_face(id, back);
        }
        if let Some(how) = links.face_down {
            if links.transformed {
                return Err(EngineError::Illegal("同一张牌不能既转化又面朝下".into()));
            }
            self.turn_face_down(id, None);
            if !self.obj(id).form.face_down {
                return Err(EngineError::Illegal(format!("「{}」不能面朝下（双面牌不行）", self.obj(id).card.name)));
            }
            self.obj_mut(id).form.manifested = how == FaceDownAs::Manifest;
        }
        if links.frozen {
            let o = self.obj_mut(id);
            o.tapped = true;
            o.ext.skip_untap = true;
        }
        if links.goaded {
            let ctl = self.obj(id).controller;
            if let Some(&by) = self.opponents(ctl).first() {
                self.fx.goaded.push(crate::effects::objects::state::Goaded { source: None, target: id, by, until: vec![] });
            }
        }
        if !links.named.is_empty() || !links.chosen_colors.is_empty() || !links.chosen_types.is_empty() {
            let m = self.memory_mut(id);
            m.named.extend(links.named.iter().cloned());
            m.chosen_colors.extend(links.chosen_colors.iter().copied());
            m.chosen_types.extend(links.chosen_types.iter().cloned());
        }
        Ok(())
    }

    /// 给牌手放上某张鹏洛客的徽记：找它异能里造「Emblem …」效果的那一条，照结算时的样子在命令区造出来。
    /// 徽记没有来源可依（114.1），宿主记成它自己、一直在。写的牌没有徽记就报错。
    pub fn grant_emblem(&mut self, p: PlayerId, walker: &CardDef) -> Result<ObjectId, EngineError> {
        let spec = emblem_spec(walker).ok_or_else(|| EngineError::Illegal(format!("「{}」没有徽记", walker.name)))?;
        let def = Arc::new(CardDef {
            name: spec.name.clone().unwrap_or_else(|| format!("Emblem - {}", walker.name)),
            mana_cost: Default::default(),
            types: Default::default(),
            colors: walker.colors.clone(),
            pt: None,
            keywords: vec![],
            spell: None,
            activated: vec![],
            mana_abilities: vec![],
            triggers: spec.triggers.clone(),
            statics: spec.statics.clone(),
            replacements: spec.replacements.clone(),
            ..walker.clone()
        });
        // 徽记里说到「这张鹏洛客」的（提伯特：可以使用以它放逐的牌）：这位牌手场上有这张鹏洛客就挂在它名下
        let walker_here = self.battlefield.iter().copied().find(|&o| self.obj(o).controller == p && self.obj(o).def.name == walker.name);
        let id = self.create_card(p, def, Zone::Command);
        self.mem.command.push(id);
        self.mem.effects.insert(id, crate::memory::EffectObj { host: walker_here.unwrap_or(id), until: vec![], exile_on_moved: None, forget_on_moved: None, follow_moves: false });
        self.refresh();
        Ok(id)
    }

    /// 掷一颗 `sides` 面骰：开发者预设了结果就用预设的。
    pub(crate) fn dev_roll(&mut self, sides: u32) -> i32 {
        if !self.dev.rigged_rolls.is_empty() {
            let r = self.dev.rigged_rolls.remove(0);
            return r.clamp(1, sides.max(1) as i32);
        }
        self.rng.below(sides.max(1) as u64) as i32 + 1
    }

    /// 这位牌手开着「放地不限次数」。
    pub(crate) fn dev_unlimited_lands(&self, p: PlayerId) -> bool {
        self.dev.unlimited_lands.contains(&p)
    }

    /// 这位牌手开着「施放咒语不付法术力」。
    pub(crate) fn dev_free_spells(&self, p: PlayerId) -> bool {
        self.dev.free_spells.contains(&p)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::Step;

    const BEAR: &str = "Name:Grizzly Bears\nManaCost:1 G\nTypes:Creature Bear\nPT:2/2\nOracle:\n";
    const ELVES: &str = "Name:Elvish Visionary\nManaCost:1 G\nTypes:Creature Elf Shaman\nPT:1/1\nT:Mode$ ChangesZone | Origin$ Any | Destination$ Battlefield | ValidCard$ Card.Self | Execute$ TrigDraw | TriggerDescription$ When CARDNAME enters, draw a card.\nSVar:TrigDraw:DB$ Draw | Defined$ You | NumCards$ 1\nOracle:\n";
    const FOREST: &str = "Name:Forest\nManaCost:no cost\nTypes:Basic Land Forest\nOracle:\n";

    fn game() -> (Game, CardDb) {
        let mut db = CardDb::from_texts([BEAR, ELVES, FOREST]);
        let mut g = Game::new(2, 7);
        for _ in 0..10 {
            g.create_card(PlayerId(0), db.get("Forest").unwrap(), Zone::Library);
            g.create_card(PlayerId(1), db.get("Forest").unwrap(), Zone::Library);
        }
        g.start_at(3, PlayerId(0), Step::Main1);
        (g, db)
    }

    use crate::db::CardDb;

    #[test]
    fn put_onto_battlefield_fires_enter_triggers_and_can_be_ready() {
        let (mut g, mut db) = game();
        let hand = g.player(PlayerId(0)).hand.len();
        g.dev(DevOp::Put { owner: PlayerId(0), def: db.get("Elvish Visionary").unwrap(), zone: Zone::Battlefield, count: 1, ready: true, bottom: false }).unwrap();
        // 进场触发上了堆叠，让过结算后抓一张
        assert_eq!(g.stack.len(), 1);
        g.submit(PlayerId(0), crate::decision::Action::Pass).unwrap();
        g.submit(PlayerId(1), crate::decision::Action::Pass).unwrap();
        assert_eq!(g.player(PlayerId(0)).hand.len(), hand + 1);
        let elf = g.permanents_of(PlayerId(0))[0];
        assert_eq!(g.obj(elf).controlled_since, 0);
    }

    #[test]
    fn life_mana_counters_and_win() {
        let (mut g, mut db) = game();
        g.dev(DevOp::Life { player: PlayerId(1), life: 3 }).unwrap();
        assert_eq!(g.player(PlayerId(1)).life, 3);
        g.dev(DevOp::Mana { player: PlayerId(0), colors: vec![4, 5], amount: 2 }).unwrap();
        assert_eq!(g.player(PlayerId(0)).pool.counts(), [0, 0, 0, 0, 2, 2]);
        g.dev(DevOp::Put { owner: PlayerId(0), def: db.get("Grizzly Bears").unwrap(), zone: Zone::Battlefield, count: 1, ready: true, bottom: false }).unwrap();
        let bear = g.permanents_of(PlayerId(0))[0];
        g.dev(DevOp::Counters { card: bear, kind: CounterKind::P1P1, delta: 2 }).unwrap();
        assert_eq!(g.obj(bear).counters.get(&CounterKind::P1P1), Some(&2));
        g.dev(DevOp::Tap { card: bear, tapped: true }).unwrap();
        assert!(g.obj(bear).tapped);
        g.dev(DevOp::Win { player: PlayerId(0) }).unwrap();
        assert_eq!(g.game_over, Some(vec![PlayerId(0)]));
    }

    #[test]
    fn unlimited_lands_free_spells_and_rigged_rolls() {
        let (mut g, mut db) = game();
        g.dev(DevOp::Put { owner: PlayerId(0), def: db.get("Forest").unwrap(), zone: Zone::Hand, count: 2, ready: false, bottom: false }).unwrap();
        g.dev(DevOp::UnlimitedLands { player: PlayerId(0), on: true }).unwrap();
        for _ in 0..2 {
            let land = *g.player(PlayerId(0)).hand.iter().find(|&&c| g.obj(c).def.name == "Forest").unwrap();
            g.submit(PlayerId(0), crate::decision::Action::PlayLand { card: land, back: false }).unwrap();
        }
        assert_eq!(g.permanents_of(PlayerId(0)).len(), 2);
        g.dev(DevOp::FreeSpells { player: PlayerId(0), on: true }).unwrap();
        g.dev(DevOp::Put { owner: PlayerId(0), def: db.get("Grizzly Bears").unwrap(), zone: Zone::Hand, count: 1, ready: false, bottom: false }).unwrap();
        let bear = *g.player(PlayerId(0)).hand.iter().find(|&&c| g.obj(c).def.name == "Grizzly Bears").unwrap();
        // 地全横着也能免费施放
        for land in g.permanents_of(PlayerId(0)) {
            g.dev(DevOp::Tap { card: land, tapped: true }).unwrap();
        }
        assert!(g.legal_actions(PlayerId(0)).iter().any(|a| matches!(a, crate::decision::Action::Cast { card, .. } if *card == bear)));
        g.dev(DevOp::RigRoll { result: 20 }).unwrap();
        assert_eq!(g.dev_roll(6), 6);
        assert!(g.dev.rigged_rolls.is_empty());
    }

    #[test]
    fn setup_replaces_written_zones_and_jumps_to_the_step() {
        let (mut g, mut db) = game();
        let bear_def = db.get("Grizzly Bears").unwrap();
        let bear = |tapped: bool| CardSpec { def: bear_def.clone(), token: false, tapped, sick: false, counters: vec![(CounterKind::P1P1, 1)], damage: 0, id: None, attached_to: None, links: Default::default() };
        let spec = StateSpec {
        day: None,
            turn: Some(5),
            active: Some(PlayerId(1)),
            step: Some(Step::Main2),
            players: vec![
                PlayerSpec { life: Some(7), zones: vec![(Zone::Battlefield, vec![bear(true), bear(false)]), (Zone::Hand, vec![])], ..PlayerSpec::default() },
                PlayerSpec { life: Some(2), ..PlayerSpec::default() },
            ],
        };
        g.dev(DevOp::Setup(Box::new(spec))).unwrap();
        assert_eq!((g.turn, g.active, g.step), (5, PlayerId(1), Step::Main2));
        assert_eq!(g.player(PlayerId(0)).life, 7);
        assert!(g.player(PlayerId(0)).hand.is_empty());
        let bears = g.permanents_of(PlayerId(0));
        assert_eq!(bears.len(), 2);
        assert!(g.obj(bears[0]).tapped && !g.obj(bears[1]).tapped);
        assert_eq!(g.obj(bears[1]).counters.get(&CounterKind::P1P1), Some(&1));
        // 对手的牌库没写，原样留着
        assert_eq!(g.player(PlayerId(1)).library.len(), 10);
        assert_eq!(g.pending().player(), Some(PlayerId(1)));
    }

    #[test]
    fn add_keeps_what_is_there_and_stays_on_the_same_step() {
        let (mut g, mut db) = game();
        let bear_def = db.get("Grizzly Bears").unwrap();
        g.dev(DevOp::Put { owner: PlayerId(0), def: bear_def.clone(), zone: Zone::Battlefield, count: 1, ready: true, bottom: false }).unwrap();
        let hand = g.player(PlayerId(1)).hand.len();
        let card = |def: Arc<CardDef>| CardSpec { def, token: false, tapped: false, sick: false, counters: vec![], damage: 0, id: None, attached_to: None, links: Default::default() };
        let spec = StateSpec {
        day: None,
            players: vec![
                PlayerSpec { zones: vec![(Zone::Battlefield, vec![card(bear_def.clone())])], ..PlayerSpec::default() },
                PlayerSpec { life: Some(30), zones: vec![(Zone::Battlefield, vec![card(db.get("Forest").unwrap())]), (Zone::Library, vec![card(bear_def)])], ..PlayerSpec::default() },
            ],
            ..StateSpec::default()
        };
        g.dev(DevOp::Add(Box::new(spec))).unwrap();
        assert_eq!((g.turn, g.active, g.step), (3, PlayerId(0), Step::Main1));
        assert_eq!(g.permanents_of(PlayerId(0)).len(), 2, "原有的熊留着，又加一只");
        let bears = g.permanents_of(PlayerId(0));
        assert!(bears.iter().all(|&b| g.obj(b).controlled_since == 0), "加摆的生物不算召唤失调");
        assert_eq!(g.permanents_of(PlayerId(1)).len(), 1);
        assert_eq!(g.player(PlayerId(1)).life, 30);
        assert_eq!(g.player(PlayerId(1)).hand.len(), hand);
        let library = &g.player(PlayerId(1)).library;
        assert_eq!(library.len(), 11);
        assert_eq!(g.obj(*library.last().unwrap()).def.name, "Grizzly Bears", "加进牌库的放在顶上");
    }

    /// 冒险装备：摆在放逐区的牌主人能照费用施放、能当地下，不进手牌；别人和没带这条的放逐牌都不行
    #[test]
    fn cast_from_exile_link_lets_the_owner_play_it_only() {
        use crate::decision::Action;
        let mut db = CardDb::from_texts([BEAR, FOREST]);
        let mut g = Game::new(2, 7);
        for _ in 0..10 {
            g.create_card(PlayerId(0), db.get("Forest").unwrap(), Zone::Library);
            g.create_card(PlayerId(1), db.get("Forest").unwrap(), Zone::Library);
        }
        g.start_at(3, PlayerId(0), Step::Main1);
        let you = PlayerId(0);
        let hand = g.player(you).hand.len();
        let mut spec = StateSpec { players: vec![PlayerSpec::default(); 2], ..StateSpec::default() };
        let mut gear = |name: &str, links: CardLinks| CardSpec { def: db.get(name).unwrap(), token: false, tapped: false, sick: false, counters: vec![], damage: 0, id: None, attached_to: None, links };
        let may = CardLinks { cast_from_exile: true, ..CardLinks::default() };
        let exile = vec![gear("Grizzly Bears", may.clone()), gear("Forest", may.clone()), gear("Grizzly Bears", CardLinks::default())];
        let lands = vec![gear("Forest", CardLinks::default()), gear("Forest", CardLinks::default())];
        spec.players[0].zones.push((Zone::Exile, exile));
        spec.players[0].zones.push((Zone::Battlefield, lands));
        g.dev(DevOp::Add(Box::new(spec))).unwrap();
        assert_eq!(g.player(you).hand.len(), hand, "不占手牌");
        let [bear, forest, plain] = g.player(you).exile[..] else { panic!("放逐区该有三张") };
        assert!(g.may_play_off_zone(you, bear) && g.may_play_off_zone(you, forest), "主人能用");
        assert!(!g.may_play_off_zone(PlayerId(1), bear), "对手不能用");
        assert!(!g.may_play_off_zone(you, plain), "普通放逐牌不能用");
        let acts = g.legal_actions_of(you, &|_| true);
        assert!(acts.iter().any(|a| matches!(a, Action::Cast { card, .. } if *card == bear)), "{acts:?}");
        assert!(acts.iter().any(|a| matches!(a, Action::PlayLand { card, .. } if *card == forest)), "{acts:?}");
        // 带错区就报错，别静静失效
        let mut wrong = StateSpec { players: vec![PlayerSpec::default(); 2], ..StateSpec::default() };
        wrong.players[0].zones.push((Zone::Hand, vec![gear("Forest", may)]));
        assert!(g.dev(DevOp::Add(Box::new(wrong))).is_err());
    }

    /// 故事铺场的复杂开局：对手的禁锢于月挂在你的生物上、控制魔法、被偷走的生物、挂在你身上的诅咒、被放逐祭司扣着的牌
    #[test]
    fn opening_board_links_steal_curse_and_exile_until_leaves() {
        use crate::card::CardType;
        const MOON: &str = "Name:Imprisoned in the Moon\nManaCost:2 U\nTypes:Enchantment Aura\nK:Enchant:Creature,Land,Planeswalker:creature, land, or planeswalker\nS:Mode$ Continuous | AffectedDefined$ Enchanted | SetColor$ Colorless | AddType$ Land | RemoveCardTypes$ True | RemoveAllAbilities$ True | AddAbility$ ABMana | Description$ x\nSVar:ABMana:AB$ Mana | Cost$ T | Produced$ C | SpellDescription$ Add {C}.\nOracle:\n";
        const CONTROL: &str = "Name:Control Magic\nManaCost:2 U U\nTypes:Enchantment Aura\nK:Enchant:Creature\nS:Mode$ Continuous | AffectedDefined$ Enchanted | GainControl$ You | Description$ x\nOracle:\n";
        const CURSE: &str = "Name:Curse of Quiet\nManaCost:1 B\nTypes:Enchantment Aura Curse\nK:Enchant:Player\nOracle:\n";
        const WARDEN: &str = "Name:Warden\nManaCost:1 W W\nTypes:Creature Human Cleric\nPT:2/2\nOracle:\n";
        let mut db = CardDb::from_texts([BEAR, ELVES, FOREST, MOON, CONTROL, CURSE, WARDEN]);
        let mut g = Game::new(2, 7);
        for _ in 0..10 {
            g.create_card(PlayerId(0), db.get("Forest").unwrap(), Zone::Library);
            g.create_card(PlayerId(1), db.get("Forest").unwrap(), Zone::Library);
        }
        g.start_at(3, PlayerId(0), Step::Main1);
        let (you, foe) = (PlayerId(0), PlayerId(1));
        let card = |db: &mut CardDb, name: &str, id: Option<u32>, attached_to: Option<u32>, links: CardLinks| CardSpec { def: db.get(name).unwrap(), token: false, tapped: false, sick: false, counters: vec![], damage: 0, id, attached_to, links };
        let mut spec = StateSpec { players: vec![PlayerSpec::default(); 2], ..StateSpec::default() };
        spec.players[0].zones.push((Zone::Battlefield, vec![
            card(&mut db, "Grizzly Bears", Some(1), None, CardLinks::default()),
            card(&mut db, "Elvish Visionary", Some(2), None, CardLinks::default()),
        ]));
        spec.players[0].zones.push((Zone::Exile, vec![card(&mut db, "Grizzly Bears", None, None, CardLinks { exiled_by: Some(9), ..CardLinks::default() })]));
        spec.players[1].zones.push((Zone::Battlefield, vec![
            card(&mut db, "Imprisoned in the Moon", None, Some(1), CardLinks::default()),
            card(&mut db, "Control Magic", None, Some(2), CardLinks::default()),
            card(&mut db, "Grizzly Bears", Some(3), None, CardLinks { owner: Some(you), ..CardLinks::default() }),
            card(&mut db, "Curse of Quiet", None, None, CardLinks { attached_player: Some(you), ..CardLinks::default() }),
            card(&mut db, "Warden", Some(9), None, CardLinks::default()),
        ]));
        g.dev(DevOp::Add(Box::new(spec))).unwrap();
        let named = |g: &Game, name: &str| g.battlefield.iter().copied().filter(|&o| g.obj(o).def.name == name).collect::<Vec<_>>();
        // 禁锢于月：你的熊还是你的，但成了地、不再是生物
        let bears = named(&g, "Grizzly Bears");
        let mooned = *bears.iter().find(|&&o| g.obj(o).controller == you).unwrap();
        assert!(g.chars(mooned).is(CardType::Land) && !g.chars(mooned).is(CardType::Creature));
        // 控制魔法：你的精灵归对手操控
        let elf = named(&g, "Elvish Visionary")[0];
        assert_eq!((g.obj(elf).owner, g.obj(elf).controller), (you, foe));
        // 被偷走的熊：主人是你、对手操控
        let stolen = *bears.iter().find(|&&o| g.obj(o).controller == foe).unwrap();
        assert_eq!(g.obj(stolen).owner, you);
        // 诅咒挂在你身上
        let curse = named(&g, "Curse of Quiet")[0];
        assert_eq!(g.curses_on(you), vec![curse]);
        // 放逐祭司那种：守卫离场，你的熊回到战场
        assert_eq!(g.player(you).exile.len(), 1);
        let warden = named(&g, "Warden")[0];
        g.dev(DevOp::Move { card: warden, zone: Zone::Graveyard, bottom: false }).unwrap();
        assert!(g.player(you).exile.is_empty(), "守卫离场后被扣的牌回来");
        assert_eq!(named(&g, "Grizzly Bears").iter().filter(|&&o| g.obj(o).controller == you).count(), 2);
    }

    /// 故事铺场：面朝下、转化、冻住、激怒、复制品、进场时的选择，加上君主、主动权、城市的祝福、昼夜
    #[test]
    fn opening_board_states_and_designations() {
        use crate::card::CardType;
        const WOLF: &str = "Name:Day Wolf\nManaCost:2 G\nTypes:Creature Human Werewolf\nPT:2/2\nAlternateMode:DoubleFaced\nOracle:\nALTERNATE\nName:Night Wolf\nTypes:Creature Werewolf\nPT:4/4\nOracle:\n";
        const MORPH: &str = "Name:Hidden Beast\nManaCost:4 G\nTypes:Creature Beast\nPT:5/5\nK:Morph:3 G\nOracle:\n";
        const NEEDLE: &str = "Name:Quiet Needle\nManaCost:1\nTypes:Artifact\nOracle:\n";
        let mut db = CardDb::from_texts([BEAR, ELVES, FOREST, WOLF, MORPH, NEEDLE]);
        let mut g = Game::new(2, 7);
        for _ in 0..10 {
            g.create_card(PlayerId(0), db.get("Forest").unwrap(), Zone::Library);
            g.create_card(PlayerId(1), db.get("Forest").unwrap(), Zone::Library);
        }
        g.start_at(3, PlayerId(0), Step::Main1);
        let (you, foe) = (PlayerId(0), PlayerId(1));
        let card = |db: &mut CardDb, name: &str, id: Option<u32>, links: CardLinks| CardSpec { def: db.get(name).unwrap(), token: false, tapped: false, sick: false, counters: vec![], damage: 0, id, attached_to: None, links };
        let mut spec = StateSpec { players: vec![PlayerSpec::default(); 2], day: Some(false), ..StateSpec::default() };
        spec.players[0].zones.push((Zone::Battlefield, vec![
            card(&mut db, "Hidden Beast", None, CardLinks { face_down: Some(FaceDownAs::Own), ..CardLinks::default() }),
            card(&mut db, "Grizzly Bears", None, CardLinks { face_down: Some(FaceDownAs::Manifest), ..CardLinks::default() }),
            card(&mut db, "Day Wolf", None, CardLinks { transformed: true, ..CardLinks::default() }),
            card(&mut db, "Elvish Visionary", Some(1), CardLinks { frozen: true, goaded: true, ..CardLinks::default() }),
        ]));
        spec.players[1].zones.push((Zone::Battlefield, vec![
            card(&mut db, "Grizzly Bears", None, CardLinks { copy_of: Some(1), ..CardLinks::default() }),
            card(&mut db, "Quiet Needle", None, CardLinks { named: vec!["Day Wolf".into()], chosen_colors: vec![crate::mana::Color::G], chosen_types: vec!["Elf".into()], ..CardLinks::default() }),
        ]));
        spec.players[0].monarch = true;
        spec.players[1].initiative = true;
        spec.players[0].blessing = true;
        g.dev(DevOp::Add(Box::new(spec))).unwrap();
        let mine = |g: &Game, name: &str| g.battlefield.iter().copied().find(|&o| g.obj(o).card.name == name && g.obj(o).controller == you).unwrap();
        // 变身牌扣着：2/2、没有名字；显化的记着是显化
        let beast = mine(&g, "Hidden Beast");
        assert!(g.obj(beast).form.face_down && !g.obj(beast).form.manifested);
        assert_eq!((g.chars(beast).power, g.chars(beast).toughness), (Some(2), Some(2)));
        let manifested = mine(&g, "Grizzly Bears");
        assert!(g.obj(manifested).form.face_down && g.obj(manifested).form.manifested);
        // 狼人已经是夜晚面
        let wolf = mine(&g, "Day Wolf");
        assert_eq!(g.chars(wolf).name, "Night Wolf");
        assert_eq!(g.chars(wolf).power, Some(4));
        // 冻住：横置、下一个重置步骤不重置；被对手激怒
        let elf = mine(&g, "Elvish Visionary");
        assert!(g.obj(elf).tapped && g.untap_prevented(elf, true));
        assert!(g.fx.goaded.iter().any(|x| x.target == elf && x.by == foe));
        // 对手的熊是你精灵的复制品
        let copy = g.battlefield.iter().copied().find(|&o| g.obj(o).controller == foe && g.chars(o).is(CardType::Creature)).unwrap();
        assert_eq!(g.chars(copy).name, "Elvish Visionary");
        // 针记着牌名、颜色、类别
        let needle = g.battlefield.iter().copied().find(|&o| g.obj(o).card.name == "Quiet Needle").unwrap();
        let m = g.memory(needle).unwrap();
        assert_eq!((m.named.clone(), m.chosen_colors.clone(), m.chosen_types.clone()), (vec!["Day Wolf".to_string()], vec![crate::mana::Color::G], vec!["Elf".to_string()]));
        // 身份与昼夜
        assert_eq!((g.fx.monarch, g.seat.initiative, g.has_city_blessing(you), g.day_night.day), (Some(you), Some(foe), true, Some(false)));
        // 只在战场上的状态写在手牌上：整份不摆
        let mut bad = StateSpec { players: vec![PlayerSpec::default(); 2], ..StateSpec::default() };
        bad.players[0].zones.push((Zone::Hand, vec![card(&mut db, "Grizzly Bears", None, CardLinks { frozen: true, ..CardLinks::default() })]));
        assert!(g.dev(DevOp::Add(Box::new(bad))).is_err());
        // 不是双面牌却写了转化
        let mut bad = StateSpec { players: vec![PlayerSpec::default(); 2], ..StateSpec::default() };
        bad.players[0].zones.push((Zone::Battlefield, vec![card(&mut db, "Grizzly Bears", None, CardLinks { transformed: true, ..CardLinks::default() })]));
        assert!(g.dev(DevOp::Add(Box::new(bad))).is_err());
    }
}
