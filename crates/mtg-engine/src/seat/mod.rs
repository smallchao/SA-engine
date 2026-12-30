//! 牌手、指挥官、多人这一块在规则层的做法：命令区里的牌（指挥官、先锋化身、地城）、指挥官税与指挥官伤害、
//! 结附牌手的灵气（诅咒）、主动权与地城、魔戒诱惑、速度、投票与比点、牌手离开对局（800.4）。
//! 编译层的定义在 card::seat。
//!
//! 这里的状态都是「牌手身上的」或「命令区里的」，不挂在任何对象上：对象换区就是新编号（400.7），
//! 指挥官的身份要跟着那张实体牌走，所以按换区链（`moved_to`）从最初那个编号一路追下去。

pub mod attraction;
pub mod augment;
pub mod commander;
pub mod conspiracy;
pub mod contraption;
pub mod sticker;
pub(crate) mod control;
pub(crate) mod dungeon;
pub(crate) mod effects;
/// 军团：没有手牌和生命、自己翻牌出牌的牌库
pub mod horde;
/// 身份局：主公、忠臣、反贼、内奸
pub mod identity;
/// 先锋化身「把有色的牌当作基本地下」
pub(crate) mod land_variant;
/// 时空竞逐：时空牌库、时空骰、时空行走、混沌降临
pub mod planechase;
pub(crate) mod ring;
/// 魔王：阴谋牌库、启动与放弃阴谋
pub mod scheme;
pub(crate) mod team;



use std::collections::BTreeMap;
use std::sync::Arc;

use serde::Serialize;

use crate::card::seat::{PlayerSet, SeatDefined, SeatProp};
use crate::card::{CardDef, Who};
use crate::events::Event;
use crate::ids::{ObjectId, PlayerId};
use crate::statics::layers::Characteristics;
use crate::state::{Game, StackItem, Target, TriggerCtx, Zone};

pub use crate::seat::commander::CommanderRules;

/// 牌手走到地城的哪个房间。
#[derive(Clone, Debug)]
pub struct DungeonRun {
    pub dungeon: ObjectId,
    pub room: usize,
}

/// 魔戒：诱惑过几次、谁是持有者。
#[derive(Clone, Debug, Default)]
pub struct Ring {
    pub level: u32,
    pub bearer: Option<ObjectId>,
}

/// 一次投票进行到哪。
#[derive(Clone, Debug, Default)]
pub struct VoteRun {
    pub votes: Vec<(PlayerId, usize)>,
    /// 上一次投完的票（「投完票时，与你投得一样／不一样的对手」按它算）
    pub last: Vec<(PlayerId, usize)>,
}

#[derive(Clone, Debug, Default)]
pub struct SeatState {
    /// 正在当作某张牌的复制品下出的牌（crate::seat::land_variant）
    pub(crate) enter_as_copy: Option<(ObjectId, Arc<crate::card::CardDef>)>,
    /// 放进过命令区的牌（指挥官、先锋化身、地城）；离开后留着旧编号，读的时候按区过滤
    pub command: Vec<ObjectId>,
    /// 各牌手的指挥官：最初放进命令区的那个编号（之后按换区链追）
    pub commanders: Vec<(PlayerId, ObjectId)>,
    /// 指挥官赛制的规则；None＝不是指挥官对局
    pub rules: Option<CommanderRules>,
    /// 起手调度免费几次（103.5c）；None＝按人数（多人局第一次免费）。由游戏模式定
    pub free_mulligans: Option<u32>,
    /// 起手平滑（crate::opening_hand）；默认关，界面不露
    pub smooth_opening_hands: bool,
    /// 指定起手（故事模式，crate::opening_hand）：这几位牌手的起手一定有这几张牌（按牌名），且不调度
    pub fixed_opening_hands: BTreeMap<PlayerId, Vec<String>>,
    /// 「如果它是你的指挥官，开局前选一种颜色」选了什么（按指挥官最初的编号）
    pub commander_colors: BTreeMap<ObjectId, crate::mana::Color>,
    /// 每个指挥官从命令区施放过几次（指挥官税，903.8）
    pub tax: BTreeMap<ObjectId, u32>,
    /// 施放过的指挥官（不论从哪个区；决斗指挥官的搭档锁按它算）
    pub commander_cast: std::collections::BTreeSet<ObjectId>,
    /// 每个指挥官对每位牌手造成的战斗伤害（903.10a）
    pub commander_damage: BTreeMap<(ObjectId, PlayerId), i32>,
    /// 主人选了不放回命令区的指挥官（那一个对象）
    pub declined: Vec<ObjectId>,
    /// 正在问要不要放回命令区的那个指挥官
    pub asking: Option<ObjectId>,
    /// 结附牌手的灵气（诅咒）挂在谁身上
    pub curses: BTreeMap<ObjectId, PlayerId>,
    /// 主动权（725）
    pub initiative: Option<PlayerId>,
    pub dungeons: BTreeMap<PlayerId, DungeonRun>,
    /// 完成过的地城名
    pub completed: BTreeMap<PlayerId, Vec<String>>,
    /// 读到过的地城定义（冒险、主动权的效果带来的衍生物脚本）
    pub dungeon_defs: BTreeMap<String, Arc<CardDef>>,
    pub ring: BTreeMap<PlayerId, Ring>,
    /// 速度（702.179）与这回合是否已经提过
    pub speed: BTreeMap<PlayerId, u32>,
    pub speed_turn: BTreeMap<PlayerId, u32>,
    /// 先锋化身的手牌修正
    pub hand_mod: BTreeMap<PlayerId, i32>,
    /// 登临模式的遗物（命令区里的化身式脚本牌，见 add_relic）
    pub relics: Vec<ObjectId>,
    /// 说出的牌名还没公开的诡局（隐秘议程，crate::seat::conspiracy）
    pub(crate) hidden_agendas: Vec<ObjectId>,
    /// 忠诚数随场面走的鹏洛客上一次对齐时的忠诚
    pub(crate) loyalty_sync: BTreeMap<ObjectId, i32>,
    /// 开局时各牌手的起始生命（赛制、先锋化身、双头巨人都已算进去；103.4）
    pub starting_life: BTreeMap<PlayerId, i32>,
    /// 「由这些牌手各做一次」做到第几位
    pub(crate) as_idx: usize,
    /// 「这些牌手各自决定要不要做」：当前这位已经答了「是」，后面的回答交给他做的那一步
    pub(crate) may_yes: bool,
    pub(crate) vote: VoteRun,
    /// 比点的对手与各自亮出的牌
    pub(crate) clash: Option<(PlayerId, Option<ObjectId>, Option<ObjectId>)>,
    /// 驻站付费时横置的生物（按来源）
    pub(crate) station_tapped: BTreeMap<ObjectId, Vec<ObjectId>>,
    /// 队伍：第 i 位牌手的队伍编号；空＝各自为战
    pub teams: Vec<u8>,
    /// 同队共用生命与毒性（双头巨人）
    pub shared_life: bool,
    /// 同队各输各的（冒险的二打一：你和队友打一个首领，队友倒了你接着打；魔王对局本来就是这样）
    pub separate_losses: bool,
    /// 队伍回合里还没宣告进攻的队友，与已经宣告的进攻
    pub(crate) attack_queue: Vec<PlayerId>,
    pub(crate) attack_so_far: Vec<(ObjectId, Target)>,
    /// 等着生效的「操控某人的下一个回合」：(被操控, 操控者, 登记时的回合)
    pub control_next: Vec<(PlayerId, PlayerId, u32)>,
    /// 这个回合谁在操控谁：(被操控, 操控者)
    pub controlling: Option<(PlayerId, PlayerId)>,
    /// 等着生效的「操控某人的下一个战斗阶段」：(被操控, 操控者, 登记时的回合)
    pub control_combat: Vec<(PlayerId, PlayerId, u32)>,
    /// 此刻的操控只到这个战斗阶段结束
    pub controlling_combat_only: bool,
    /// 魔王（904）；None＝不是魔王对局
    pub archenemy: Option<PlayerId>,
    /// 各牌手的阴谋牌库（面朝下，0 是顶）
    pub scheme_decks: BTreeMap<PlayerId, Vec<Arc<CardDef>>>,
    /// 这个回合已经在行动阶段开始时启动过阴谋（记回合数）
    pub(crate) main1_set_in_motion: Option<u32>,
    /// 军团对局；None＝不是军团对局
    pub horde: Option<horde::Horde>,
    /// 身份局；None＝不是身份局
    pub identity: Option<Box<identity::Identities>>,
    /// 时空竞逐（901）；None＝不是时空竞逐对局
    pub planechase: Option<Box<planechase::Planechase>>,
    /// 游乐设施副牌库（0 是顶）、废品堆（717.6）、各在场游乐设施的亮灯数字
    pub attraction_decks: BTreeMap<PlayerId, Vec<Arc<CardDef>>>,
    pub junkyard: BTreeMap<PlayerId, Vec<Arc<CardDef>>>,
    pub attraction_lights: BTreeMap<ObjectId, Vec<u8>>,
    /// 本回合已在战斗前行动阶段掷过拜访骰（记回合数）
    pub(crate) main1_visited_attractions: Option<u32>,
    /// 本回合各牌手拜访过几次游乐设施
    pub(crate) attractions_visited_turn: BTreeMap<PlayerId, i32>,
    /// 正在掷「拜访游乐设施」的骰（给 RolledToVisitAttractions$ 触发认）
    pub(crate) rolling_to_visit: bool,
    /// 奇械副牌库（0 是顶）、废料堆、各奇械所在曲柄槽（1–3）、各牌手曲柄指示物（0–3）
    pub contraption_decks: BTreeMap<PlayerId, Vec<Arc<CardDef>>>,
    pub scrapyard: BTreeMap<PlayerId, Vec<Arc<CardDef>>>,
    pub sprockets: BTreeMap<ObjectId, u8>,
    pub crank_counter: BTreeMap<PlayerId, u8>,
    /// 本回合已在维持步骤推进过曲柄（记回合数）
    pub(crate) upkeep_cranked: Option<u32>,
    /// 正在结算的组装奇械还剩几张要选槽位
    pub(crate) assemble_left: Option<i32>,
    /// 贴纸页（每位牌手最多 3 张）、各对象身上已贴的贴纸、正在贴贴纸的目标对象
    pub sticker_sheets: BTreeMap<PlayerId, Vec<Vec<sticker::StickerEntry>>>,
    pub stickers: BTreeMap<ObjectId, Vec<sticker::AppliedSticker>>,
    pub(crate) sticker_target: Option<ObjectId>,
    /// 这一局 (谁, 对谁) 造成的伤害与让他失去的生命（公开信息，只记打到别人身上的）：
    /// 打牌手和他的鹏洛客、战役的伤害按来源操控者记，结算中让别人失去生命按结算那一项的操控者记。
    /// 不参与规则，AI 多人局挑「谁最凶」用（[`Game::harm_dealt`]）
    pub harm: BTreeMap<(PlayerId, PlayerId), i32>,
}

/// 视图里一位牌手身上这一块的标记。
#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SeatMarkers {
    /// 所在队伍（双头巨人）
    pub team: Option<u8>,
    pub initiative: bool,
    pub speed: u32,
    pub ring_level: u32,
    pub ring_bearer: Option<ObjectId>,
    /// 所在地城与房间名
    pub dungeon: Option<(String, String)>,
    /// 各指挥官对他造成的战斗伤害
    pub commander_damage: Vec<(ObjectId, i32)>,
    /// 他的指挥官已从命令区施放的次数（按指挥官）
    pub commander_tax: Vec<(ObjectId, u32)>,
}

/// 整张牌只待在命令区、异能都在那里起作用的：先锋化身、阴谋、时空、现象。
pub(crate) fn commandish(def: &CardDef) -> bool {
    def.types.has_subtype("Vanguard") || def.types.has_subtype("Conspiracy") || scheme::is_scheme(def) || planechase::is_planar(def) || identity::is_identity(def)
}

impl Game {
    /// 开局前把「不赌牌就拿出套牌」的牌移出牌库（放到对局外，也就是备牌）。
    pub(crate) fn seat_remove_ante_cards(&mut self) {
        for i in 0..self.players.len() {
            let lib = self.players[i].library.clone();
            for id in lib {
                if self.obj(id).def.ext.kw_names.iter().any(|k| k == crate::card::keyword::rare::ANTE_ONLY) {
                    self.players[i].library.retain(|&c| c != id);
                    self.players[i].sideboard.push(id);
                    self.obj_mut(id).zone = Zone::Sideboard;
                }
            }
        }
    }

    // ---------------- 命令区 ----------------

    /// 此刻在命令区里的牌（不含效果对象）。
    pub fn command_cards(&self) -> Vec<ObjectId> {
        let mut out: Vec<ObjectId> = Vec::new();
        for &id in &self.seat.command {
            if self.obj(id).zone == Zone::Command && !self.mem.effects.contains_key(&id) && !out.contains(&id) {
                out.push(id);
            }
        }
        out
    }

    pub fn command_cards_of(&self, p: PlayerId) -> Vec<ObjectId> {
        self.command_cards().into_iter().filter(|&id| self.obj(id).owner == p).collect()
    }

    /// 统帅区里这位牌手拥有的全部对象：效果对象（徽记、地城……，记在 mem.command）加上指挥官、化身等牌（记在 seat.command）。
    /// 「统帅区里的牌」一律从这里取，只取一半会找不到指挥官（龙骑残虐者）。
    pub(crate) fn command_zone_of(&self, p: PlayerId) -> Vec<ObjectId> {
        let mut out: Vec<ObjectId> = self.mem.command.iter().copied().filter(|&c| self.obj(c).owner == p && self.obj(c).zone == Zone::Command).collect();
        for c in self.command_cards_of(p) {
            if !out.contains(&c) {
                out.push(c);
            }
        }
        out
    }

    /// 凭空放一张牌进命令区。
    pub(crate) fn put_in_command(&mut self, owner: PlayerId, def: Arc<CardDef>) -> ObjectId {
        let id = self.create_card(owner, def, Zone::Command);
        self.seat.command.push(id);
        id
    }

    /// 在命令区起作用的牌：先锋化身、面朝上的阴谋、面朝上的时空与现象（它们的异能都在命令区）。
    pub(crate) fn seat_sources(&self) -> Vec<ObjectId> {
        self.command_cards().into_iter().filter(|&id| commandish(&self.obj(id).def)).collect()
    }

    /// 触发的额外来源：命令区里有「在命令区触发」的指挥官（显赫）。
    pub(crate) fn seat_trigger_sources(&self) -> Vec<ObjectId> {
        self.command_cards().into_iter().filter(|&id| !commandish(&self.obj(id).def) && self.obj(id).def.triggers.iter().any(|t| t.zones.contains(&Zone::Command))).collect()
    }

    /// 能从命令区起动的起动式异能的来源（先锋化身、命令区里的指挥官）。
    pub(crate) fn command_activation_sources(&self, player: PlayerId) -> Vec<ObjectId> {
        // 面朝上的时空由时空操控者操控，不看拥有者（时空骰挂在它上面）
        self.command_cards().into_iter().filter(|&id| if planechase::is_planar(&self.obj(id).def) { self.obj(id).controller == player } else { self.obj(id).owner == player }).collect()
    }

    /// 牌手视图里的命令区与标记。
    pub fn seat_markers(&self, p: PlayerId) -> SeatMarkers {
        let ring = self.seat.ring.get(&p).cloned().unwrap_or_default();
        SeatMarkers {
            team: self.team_of(p),
            initiative: self.seat.initiative == Some(p),
            speed: self.seat.speed.get(&p).copied().unwrap_or(0),
            ring_level: ring.level,
            ring_bearer: ring.bearer.filter(|&b| self.ring_bearer_ok(p, b)),
            dungeon: self.seat.dungeons.get(&p).map(|d| {
                let def = &self.obj(d.dungeon).def;
                (def.name.clone(), def.seat.rooms.get(d.room).map(|r| r.name.clone()).unwrap_or_default())
            }),
            commander_damage: self.seat.commander_damage.iter().filter(|((_, q), _)| *q == p).map(|((c, _), n)| (self.commander_now(*c), *n)).collect(),
            commander_tax: self.seat.commanders.iter().filter(|(o, _)| *o == p).map(|(_, c)| (self.commander_now(*c), self.seat.tax.get(c).copied().unwrap_or(0))).collect(),
        }
    }

    // ---------------- 事件 ----------------

    /// 发事件时顺带做的：命令区登记、指挥官税与伤害、主动权、速度、魔戒持有者的触发。
    pub(crate) fn seat_observe(&mut self, ev: &Event) {
        match ev {
            Event::ZoneChanged { to, to_zone: Zone::Command, .. } if !self.seat.command.contains(to) => self.seat.command.push(*to),
            _ => {}
        }
        self.team_observe(ev);
        self.horde_observe(ev);
        self.treachery_observe(ev);
        self.control_observe(ev);
        self.commander_observe(ev);
        self.dungeon_observe(ev);
        self.ring_observe(ev);
        self.speed_observe(ev);
        self.agenda_observe(ev);
        self.harm_observe(ev);
        // 混战、无数是生物自己的进攻触发：同样过「多触发一次」与「异能触发了」（crate::triggers::modes）
        let from = self.pending_triggers.len();
        self.melee_observe(ev);
        if self.pending_triggers.len() > from {
            let mut tail = self.pending_triggers.split_off(from);
            self.trx_side_triggers(ev, 0, &mut tail);
            self.pending_triggers.extend(tail);
        }
    }

    /// 混战（702.121）、无数（702.116）：有这两个关键字的生物攻击时触发；无数的复制品战斗结束时放逐走 ext.exile_end_combat（延迟触发）。
    fn melee_observe(&mut self, ev: &Event) {
        use crate::card::seat::SeatEffect;
        use crate::card::Keyword;
        match ev {
            Event::AttackersDeclared { attackers } => {
                for &(a, d) in attackers {
                    if !self.is_on_battlefield(a) || self.chars(a).abilities_removed {
                        continue;
                    }
                    // 防御牌手在触发时就定下（ctx.player）：结算前本体离场、退出战斗，繁影照样知道该跳过谁
                    let defender = self.defending_player(d);
                    for (k, e) in [(Keyword::Melee, SeatEffect::Melee), (Keyword::Myriad, SeatEffect::Myriad)] {
                        // 有几份就各触发一次（702.116b、702.121b）
                        for _ in 0..self.chars(a).count(&k) {
                            let ab = crate::card::Ability { slots: vec![], nodes: vec![crate::card::ability::Node { effect: crate::card::Effect::Seat(Box::new(e.clone())), condition: None, optional: false }], modes: None };
                            let ctl = self.obj(a).controller;
                            self.pending_triggers.push(crate::state::PendingTrigger { source: a, controller: ctl, ability: Arc::new(ab), optional: false, ctx: TriggerCtx { card: Some(a), attacker: Some(a), player: Some(defender), ..TriggerCtx::default() } });
                        }
                    }
                }
            }
            _ => {}
        }
    }

    fn speed_observe(&mut self, ev: &Event) {
        match ev {
            // 「启动引擎！」：没有速度的牌手操控它进场时速度变成 1
            Event::ZoneChanged { to, to_zone: Zone::Battlefield, .. } => {
                let o = self.obj(*to);
                if o.def.seat.engines && self.seat.speed.get(&o.controller).copied().unwrap_or(0) == 0 {
                    let p = o.controller;
                    self.seat.speed.insert(p, 1);
                }
            }
            // 你的回合里对手失去生命时速度加一，每回合一次，最多 4
            // 「对手」：队友（双头巨人、设了队伍的混战）失去生命不算
            Event::LifeChanged { player, delta, .. } if *delta < 0 && self.is_opponent(self.active, *player) => {
                let a = self.active;
                let s = self.seat.speed.get(&a).copied().unwrap_or(0);
                if s > 0 && s < 4 && self.seat.speed_turn.get(&a) != Some(&self.turn) {
                    self.seat.speed.insert(a, s + 1);
                    self.seat.speed_turn.insert(a, self.turn);
                }
            }
            _ => {}
        }
    }

    /// 伤害记账（[`SeatState::harm`]）：打到别的牌手、别人的鹏洛客和战役上的伤害。
    fn harm_observe(&mut self, ev: &Event) {
        let Event::Damage { source, target, amount, .. } = ev else { return };
        if *amount <= 0 {
            return;
        }
        let victim = match *target {
            Target::Player(p) => p,
            Target::Object(o) if self.chars(o).is(crate::card::CardType::Planeswalker) || self.chars(o).is(crate::card::CardType::Battle) => self.obj(o).controller,
            Target::Object(_) => return,
        };
        let by = self.obj(*source).controller;
        if by != victim {
            *self.seat.harm.entry((by, victim)).or_insert(0) += *amount;
        }
    }

    /// 结算中让别人失去生命（不是伤害）：记到正在结算那一项的操控者名下（付生命当费用不记）。
    pub(crate) fn harm_note_life_loss(&mut self, victim: PlayerId, n: i32) {
        let Some(by) = self.resolving.as_ref().map(|r| r.item.controller) else { return };
        if by != victim && n > 0 {
            *self.seat.harm.entry((by, victim)).or_insert(0) += n;
        }
    }

    /// 这一局 `by` 对 `victim` 造成的伤害与失去的生命（[`SeatState::harm`]）。
    pub fn harm_dealt(&self, by: PlayerId, victim: PlayerId) -> i32 {
        self.seat.harm.get(&(by, victim)).copied().unwrap_or(0)
    }

    pub fn speed(&self, p: PlayerId) -> u32 {
        self.seat.speed.get(&p).copied().unwrap_or(0)
    }

    // ---------------- 筛选条件 ----------------

    /// 在筛选条件里解析点名时用的「这一项」：正在结算的、正在放上堆叠的，或来源自己的空白上下文。
    pub(crate) fn seat_ctx_item(&self, source: ObjectId, you: PlayerId) -> StackItem {
        let mut item = self.seat_ctx_base(source, you);
        // 正在判这个来源的触发条件（「由触发它的牌手操控的……」）：触发信息用正在判的这一次的，
        // 不是同一来源正在结算、还在堆叠上的上一次的
        if let Some((_, ctx)) = crate::track::filter_ctx(source) {
            item.ctx = ctx;
        }
        item
    }

    fn seat_ctx_base(&self, source: ObjectId, you: PlayerId) -> StackItem {
        // 正在判触发条件（如 `ValidCard$ Card.!OwnedBy TriggeredActivator`）：优先使用当前事件的触发牌手
        if let Some(player) = crate::track::trigger_match_player(source) {
            return StackItem {
                card: None,
                source,
                controller: you,
                ability: None,
                targets: vec![],
                x: self.obj(source).x,
                kicked: self.obj(source).kicked,
                ctx: TriggerCtx { player: Some(player), ..TriggerCtx::default() },
                optional: false,
            };
        }
        // 正在依次选目标（601.2c；施放、起动、给复制品选新目标、换目标）：前面的目标位选好的看得到。
        // 排在最前：同一个来源可能正在结算（连锁闪电复制自己）、或还有上一次起动留在堆叠上
        if let Some(targets) = crate::track::choosing_targets(source) {
            let base = self.resolving.as_ref().map(|r| &r.item).filter(|i| i.source == source).or_else(|| self.stack.iter().rev().find(|s| s.source == source));
            return match base {
                Some(i) => StackItem { targets, ..i.clone() },
                None => StackItem { card: None, source, controller: you, ability: None, targets, x: self.obj(source).x, kicked: self.obj(source).kicked, ctx: TriggerCtx::default(), optional: false },
            };
        }
        if let Some(r) = self.resolving.as_ref().filter(|r| r.item.source == source) {
            return r.item.clone();
        }
        if let Some(p) = self.placing.as_ref().filter(|p| p.trigger.source == source) {
            return StackItem {
                card: None,
                source,
                controller: p.trigger.controller,
                ability: Some(p.trigger.ability.clone()),
                targets: p.targets.clone(),
                x: 0,
                kicked: false,
                ctx: p.trigger.ctx.clone(),
                optional: false,
            };
        }
        if let Some(s) = self.stack.iter().rev().find(|s| s.source == source) {
            return s.clone();
        }
        StackItem { card: None, source, controller: you, ability: None, targets: vec![], x: self.obj(source).x, kicked: self.obj(source).kicked, ctx: TriggerCtx::default(), optional: false }
    }

    fn player_set(&self, set: &PlayerSet, source: ObjectId, you: PlayerId) -> Vec<PlayerId> {
        match set {
            PlayerSet::Valid(v) => self.alive().into_iter().filter(|&p| self.player_matches_from(v, p, you, Some(source))).collect(),
            PlayerSet::Who(w) => {
                let item = self.seat_ctx_item(source, you);
                // 「记住的／印记的牌手」只认记住的牌手：一起记住的牌不算它的操控者（Forge addPlayer；Palace Jailer 记着你和被放逐的生物）
                let players_only = matches!(w, crate::card::Who::Defined(crate::card::Defined::Mem(crate::card::effects::flow::MemRef::Remembered | crate::card::effects::flow::MemRef::Imprinted)));
                let mut out = Vec::new();
                for t in self.who(w, &item) {
                    let p = match t {
                        Target::Player(p) => p,
                        Target::Object(_) if players_only => continue,
                        Target::Object(o) => self.obj(o).controller,
                    };
                    if !out.contains(&p) {
                        out.push(p);
                    }
                }
                out
            }
        }
    }

    /// 与来源相关的防御牌手：来源在进攻就是它攻击的那一方；否则是来源操控者进攻的那些牌手里的第一位。
    pub(crate) fn defender_for(&self, source: ObjectId) -> Option<PlayerId> {
        let c = self.combat.as_ref()?;
        if let Some((_, d)) = c.attackers.iter().find(|(a, _)| *a == source) {
            return Some(self.defending_player(*d));
        }
        let ctl = self.obj(source).controller;
        c.attackers.iter().find(|(a, _)| self.obj(*a).controller == ctl).map(|(_, d)| self.defending_player(*d))
    }

    /// 这个进攻生物攻击的是哪位牌手（攻击鹏洛客、战役算它的操控者／守护者）。
    fn attacked_player(&self, id: ObjectId) -> Option<PlayerId> {
        let c = self.combat.as_ref()?;
        c.attackers.iter().find(|(a, _)| *a == id).map(|(_, d)| self.defending_player(*d))
    }

    /// 牌手是不是指挥官……（牌的属性）。
    pub(crate) fn seat_prop_card(&self, p: &SeatProp, id: ObjectId, c: &Characteristics, source: ObjectId, you: PlayerId) -> bool {
        let o = self.obj(id);
        match p {
            SeatProp::IsCommander => self.is_commander(id),
            SeatProp::Emblem => self.mem.effects.contains_key(&id) && c.name.starts_with("Emblem"),
            SeatProp::TargetedPlayerCtrl => {
                let item = self.seat_ctx_item(source, you);
                item.targets.iter().flatten().any(|t| *t == Target::Player(o.controller))
            }
            SeatProp::TargetedPlayerCtrlAt(i) => {
                let item = self.seat_ctx_item(source, you);
                item.targets.get(*i).is_some_and(|ts| ts.contains(&Target::Player(o.controller)))
            }
            SeatProp::ActivePlayerCtrl => o.controller == self.active,
            SeatProp::DefenderCtrl => self.defender_for(source) == Some(o.controller),
            SeatProp::EnchantedControllerCtrl => self.attached_to_or_was(source).is_some_and(|a| self.obj(a).controller == o.controller),
            SeatProp::EnchantedPlayerCtrl => self.seat.curses.get(&source) == Some(&o.controller),
            SeatProp::ControlledBy(set) => self.player_set(set, source, you).contains(&o.controller),
            SeatProp::Named(n) => self.has_name(c, n) || o.card.name == *n,
            SeatProp::RingBearer => self.seat.ring.get(&o.controller).is_some_and(|r| r.bearer == Some(id)),
            SeatProp::OwnedBy(set) => self.player_set(set, source, you).contains(&o.owner),
            SeatProp::YourTeamCtrl => self.same_team(you, o.controller),
            SeatProp::RememberedPlayerOwn => self.memory(source).is_some_and(|m| m.remembered.contains(&Target::Player(o.owner))),
            SeatProp::Stickered(kind) => {
                let stks = self.stickers_on(o.id);
                match kind {
                    None => !stks.is_empty(),
                    Some(k) => stks.iter().any(|s| s.spec.kind == *k),
                }
            }
            SeatProp::NumCreatureTypes(cmp, n) => {
                let ch = self.chars(o.id);
                let cnt = if ch.has(&crate::card::Keyword::Changeling) {
                    200
                } else {
                    ch.types.subtypes.iter().filter(|st| crate::filter::valid::is_creature_type(st)).count() as i32
                };
                cmp.test(cnt, *n)
            }
            SeatProp::Host => self.chars(o.id).types.has_subtype("Host") || o.def.types.has_subtype("Host"),
            SeatProp::TargetedPlayerOwn => {
                let item = self.seat_ctx_item(source, you);
                item.targets.iter().flatten().any(|t| *t == Target::Player(o.owner))
            }
            SeatProp::AttackingYou => self.attacked_player(id) == Some(you),
            SeatProp::AttackingPlayers(set) => self.attacked_player(id).is_some_and(|p| self.player_set(set, source, you).contains(&p)),
            _ => false,
        }
    }

    /// 牌手的属性。
    pub(crate) fn seat_prop_player(&self, p: &SeatProp, q: PlayerId, you: PlayerId, source: Option<ObjectId>) -> bool {
        match p {
            SeatProp::PlayerActive => q == self.active,
            SeatProp::PlayerOther => q != you,
            SeatProp::PlayerYourTeam => self.same_team(you, q),
            SeatProp::PlayerMonarch => self.fx.monarch == Some(q),
            SeatProp::PlayerLeader => self.treachery_leader() == Some(q),
            SeatProp::PlayerMaxSpeed => self.speed(q) >= 4,
            SeatProp::PlayerMostLife => self.alive().iter().all(|&o| self.player(o).life <= self.player(q).life),
            SeatProp::PlayerIn(set) => source.is_some_and(|s| self.player_set(set, s, you).contains(&q)),
            SeatProp::PlayerNonActive => q != self.active,
            SeatProp::PlayerOpponentToActive => self.is_opponent(self.active, q),
            SeatProp::PlayerOpponentOf(set) => source.is_some_and(|s| self.opponent_of_each(&self.player_set(set, s, you), q)),
            SeatProp::PlayerLostLife => self.mem.turn.life_lost.get(&q).copied().unwrap_or(0) > 0,
            SeatProp::PlayerDescended => self.descended(q),
            SeatProp::PlayerTargeted => source.is_some_and(|s| self.seat_ctx_item(s, you).targets.iter().flatten().any(|t| *t == Target::Player(q))),
            SeatProp::PlayerMoreLandsThanYou => {
                let lands = |p: PlayerId| self.permanents_of(p).into_iter().filter(|&l| self.chars(l).is(crate::card::CardType::Land)).count();
                lands(q) > lands(you)
            }
            SeatProp::PlayerHasInitiative => self.seat.initiative == Some(q),
            SeatProp::PlayerEnchantedController => source.and_then(|s| self.attached_to_or_was(s)).is_some_and(|a| self.obj(a).controller == q),
            SeatProp::PlayerEnchantedBy => source.is_some_and(|s| self.seat.curses.get(&s) == Some(&q)),
            SeatProp::PlayerDefending => match source.and_then(|s| self.defender_for(s)) {
                Some(d) => d == q,
                None => self.combat.as_ref().is_some_and(|c| c.attackers.iter().any(|(_, d)| self.defending_player(*d) == q)),
            },
            _ => false,
        }
    }

    // ---------------- 点名 ----------------

    pub(crate) fn seat_defined(&self, d: &SeatDefined, item: &StackItem) -> Vec<Target> {
        let ply = |p: Option<PlayerId>| p.map(Target::Player).into_iter().collect::<Vec<_>>();
        let src = item.source;
        match d {
            SeatDefined::DefendingPlayer => {
                let attacker = item.ctx.attacker.or(item.ctx.card);
                let from_combat = attacker.and_then(|a| self.combat.as_ref().and_then(|c| c.attackers.iter().find(|(x, _)| *x == a).map(|(_, d)| self.defending_player(*d))));
                ply(from_combat.or(item.ctx.player).or_else(|| self.defender_for(src)))
            }
            // 被攻击的那一方本身：攻击鹏洛客／战役时是那个永久物（Hellrider 打到被攻击的鹏洛客）
            SeatDefined::AttackedTarget => {
                let attacker = item.ctx.attacker.or(item.ctx.card);
                match attacker.and_then(|a| self.combat.as_ref().and_then(|c| c.attackers.iter().find(|(x, _)| *x == a).map(|(_, d)| *d))) {
                    Some(d) => vec![d],
                    None => self.seat_defined(&SeatDefined::DefendingPlayer, item),
                }
            }
            SeatDefined::AttackingPlayer => ply(Some(item.ctx.attacker.or(item.ctx.card).map_or(self.active, |a| self.obj(a).controller))),
            // 来源已离场（灵气被拆、作费用牺牲）按离场那一刻结附着谁（608.2h）
            SeatDefined::EnchantedController => match self.attached_to_or_was(src) {
                Some(a) => ply(Some(self.obj(a).controller)),
                None => ply(self.seat.curses.get(&src).copied()),
            },
            SeatDefined::EnchantedOwner => ply(self.attached_to_or_was(src).map(|a| self.obj(a).owner)),
            SeatDefined::EnchantedPlayer => ply(self.seat.curses.get(&src).copied()),
            SeatDefined::OpponentsVoted { same } => self.opponents_voted(item.controller, *same).into_iter().map(Target::Player).collect(),
            SeatDefined::TargetedOrController(slot) => {
                let ts: Vec<Target> = match slot {
                    Some(i) => self.who(&Who::Slot(*i), item),
                    None => item.targets.iter().flatten().copied().collect(),
                };
                let mut out = Vec::new();
                for t in ts {
                    let p = match t {
                        Target::Player(p) => p,
                        Target::Object(o) => self.obj(o).controller,
                    };
                    if !out.contains(&Target::Player(p)) {
                        out.push(Target::Player(p));
                    }
                }
                out
            }
            SeatDefined::TargetedAndYou(slot) => {
                let mut out = self.seat_defined(&SeatDefined::TargetedOrController(*slot), item);
                if !out.contains(&Target::Player(item.controller)) {
                    out.push(Target::Player(item.controller));
                }
                out
            }
            SeatDefined::TriggeredTargetController => ply(item.ctx.target.map(|t| match t {
                Target::Player(p) => p,
                Target::Object(o) => self.obj(o).controller,
            })),
            SeatDefined::TriggeredCardOwner => ply(item.ctx.card.map(|c| self.obj(c).owner)),
            SeatDefined::TriggeredAttackerController => ply(item.ctx.attacker.map(|c| self.obj(c).controller)),
            SeatDefined::TriggeredSourceController => ply(item.ctx.card.map(|c| self.obj(c).controller)),
            SeatDefined::TriggeredBlockerController => ply(item.ctx.blocker.map(|c| self.obj(c).controller)),
            // 宣告进攻触发记着是哪一批（只收符合条件的）；没记的按被攻击的对象找
            SeatDefined::TriggeredAttackers if !item.ctx.remembered.is_empty() => item.ctx.remembered.clone(),
            SeatDefined::TriggeredAttackers => match (item.ctx.target, self.combat.as_ref()) {
                (Some(t), Some(c)) => c.attackers.iter().filter(|(_, d)| *d == t).map(|(a, _)| Target::Object(*a)).collect(),
                _ => vec![],
            },
            SeatDefined::TriggeredSpellTargetsOrController => self.spell_target_players(item).into_iter().map(Target::Player).collect(),
            SeatDefined::CombatDefenders => {
                let mut out: Vec<Target> = Vec::new();
                for (_, d) in self.combat.iter().flat_map(|c| c.attackers.iter()) {
                    if !out.contains(d) {
                        out.push(*d);
                    }
                }
                out
            }
            SeatDefined::OppsNotTargetedBySpell => {
                let hit = self.spell_target_players(item);
                self.opponents(item.controller).into_iter().filter(|p| !hit.contains(p)).map(Target::Player).collect()
            }
            SeatDefined::InitiativeHolder => ply(self.seat.initiative),
        }
    }

    /// 触发这条异能的那个咒语的目标所指的牌手：目标是牌手就是他，是牌就是它的操控者。
    fn spell_target_players(&self, item: &StackItem) -> Vec<PlayerId> {
        let mut out = Vec::new();
        let Some(spell) = item.ctx.card else { return out };
        let Some(pos) = self.stack_pos(spell) else { return out };
        for t in self.stack[pos].targets.iter().flatten() {
            let p = match *t {
                Target::Player(p) => p,
                Target::Object(o) => self.obj(o).controller,
            };
            if !out.contains(&p) {
                out.push(p);
            }
        }
        out
    }

    /// 别人的重置步骤里，照「在每位其他牌手的重置步骤重置」重置自己的永久物。
    pub(crate) fn untap_during_others(&mut self, active: PlayerId) {
        let mut todo: Vec<ObjectId> = Vec::new();
        for s in self.ability_sources() {
            if self.chars(s).abilities_removed || self.obj(s).def.seat.untap_other.is_empty() {
                continue;
            }
            let ctl = self.obj(s).controller;
            if self.same_team(ctl, active) {
                continue;
            }
            let (x, kicked) = (self.obj(s).x, self.obj(s).kicked);
            for (valid, cond) in self.obj(s).def.seat.untap_other.clone() {
                if cond.as_ref().is_some_and(|c| !self.condition_at(c, s, ctl, kicked, x, &TriggerCtx::default())) {
                    continue;
                }
                todo.extend(self.battlefield.iter().copied().filter(|&id| self.card_matches(&valid, id, s, ctl)));
            }
        }
        for id in todo {
            if !self.untap_prevented(id, false) {
                self.untap(id);
            }
        }
    }

    /// 降临（700.14）：本回合有永久物牌进了他的坟场（后来又离开的也算）。
    fn descended(&self, p: PlayerId) -> bool {
        let first = self.track.turn_first;
        let permanent_card = |id: ObjectId| {
            let o = self.obj(id);
            !o.token && o.owner == p && o.card.types.is_permanent() && id.0 >= first
        };
        self.player(p).graveyard.iter().any(|&c| permanent_card(c)) || self.track.left_graveyard.iter().any(|&c| permanent_card(c))
    }

    // ---------------- 计数与条件 ----------------

    /// 上一次投票里与 `you` 投了同一项（`same`）／投了 `you` 没投的一项的对手。
    fn opponents_voted(&self, you: PlayerId, same: bool) -> Vec<PlayerId> {
        let last = &self.seat.vote.last;
        let mine: Vec<usize> = last.iter().filter(|(p, _)| *p == you).map(|(_, c)| *c).collect();
        let mut out: Vec<PlayerId> = Vec::new();
        for &(p, c) in last {
            if p != you && self.is_opponent(you, p) && mine.contains(&c) == same && !out.contains(&p) {
                out.push(p);
            }
        }
        out
    }

    pub(crate) fn seat_count(&self, c: &crate::card::seat::SeatCount, source: ObjectId, you: PlayerId) -> i32 {
        use crate::card::seat::SeatCount::*;
        match c {
            OpponentsVoted(same) => self.opponents_voted(you, *same).len() as i32,
            DungeonsCompleted => self.dungeons_completed(you) as i32,
            DungeonsCompletedNames => {
                let mut v = self.seat.completed.get(&you).cloned().unwrap_or_default();
                v.sort();
                v.dedup();
                v.len() as i32
            }
            CommanderCastsTotal => self.seat.commanders.iter().filter(|(p, _)| *p == you).map(|(_, r)| self.seat.tax.get(r).copied().unwrap_or(0) as i32).sum(),
            IdentityColors => self.color_identity(you).len() as i32,
            CommanderCastsThis => self.commander_root(source).and_then(|r| self.seat.tax.get(&r)).copied().unwrap_or(0) as i32,
            YourSpeed => self.speed(you) as i32,
            Initiative => (self.seat.initiative == Some(you)) as i32,
            HighestSpeed => self.players.iter().map(|p| self.speed(p.id)).max().unwrap_or(0) as i32,
            PlaneswalkedTo(name) => self.planeswalked_to_this_turn(you, name.as_deref()),
            ExploredThisTurn => self.mem.turn.explored.get(&you).copied().unwrap_or(0),
            AttractionsVisitedThisTurn => self.seat.attractions_visited_turn.get(&you).copied().unwrap_or(0),
            CardStickers(q) => self.count_card_stickers(source, q),
            Monarch => (self.fx.monarch == Some(you)) as i32,
            PlayersWith(v) => self.alive().into_iter().filter(|&p| self.player_matches_from(v, p, you, Some(source))).count() as i32,
            Cond(c, a, b) => {
                if self.seat_condition(c, source, you, &TriggerCtx::default()) {
                    *a
                } else {
                    *b
                }
            }
            StartingPlayer(a, b) => {
                if self.first_player == you {
                    *a
                } else {
                    *b
                }
            }
        }
    }

    pub(crate) fn seat_condition(&self, c: &crate::card::seat::SeatCond, source: ObjectId, you: PlayerId, ctx: &TriggerCtx) -> bool {
        use crate::card::seat::SeatCond::*;
        let attacked_target = |a: ObjectId| self.combat.as_ref().and_then(|c| c.attackers.iter().find(|(x, _)| *x == a).map(|(_, d)| *d));
        match c {
            MaxSpeed => self.speed(you) >= 4,
            Initiative => self.seat.initiative == Some(you),
            Monarch => self.fx.monarch == Some(you),
            AnyPlayer(v) => self.alive().into_iter().any(|p| self.player_matches_from(v, p, you, Some(source))),
            AttackedIs(v) => ctx.attacker.or(ctx.card).and_then(attacked_target).is_some_and(|t| self.target_matches(v, t, source, you)),
            AnyAttacked(v) => self.combat.as_ref().is_some_and(|c| c.attackers.iter().any(|(_, d)| self.target_matches(v, *d, source, you))),
            NoOpponentHasMoreLifeThanAttacked => {
                let attacked = ctx.player.or_else(|| ctx.attacker.and_then(attacked_target).map(|t| self.defending_player(t)));
                attacked.is_some_and(|a| self.opponents(you).iter().all(|&o| self.player(o).life <= self.player(a).life))
            }
        }
    }

    // ---------------- 诅咒 ----------------

    /// 结附牌手的灵气挂到牌手身上。
    pub(crate) fn attach_to_player(&mut self, aura: ObjectId, p: PlayerId) {
        self.seat.curses.insert(aura, p);
    }

    /// 挂在牌手身上的灵气还合法（704.5m）：那位牌手还在对局里，灵气还能结附他。
    pub(crate) fn aura_on_player_ok(&self, aura: ObjectId) -> bool {
        let Some(&p) = self.seat.curses.get(&aura) else { return false };
        let o = self.obj(aura);
        o.zone == Zone::Battlefield && !self.player(p).lost && o.def.enchant().is_some_and(|v| self.player_matches_from(v, p, o.controller, Some(aura)))
    }

    /// 结附在这位牌手身上的灵气。
    pub fn curses_on(&self, p: PlayerId) -> Vec<ObjectId> {
        self.seat.curses.iter().filter(|(a, q)| **q == p && self.obj(**a).zone == Zone::Battlefield).map(|(a, _)| *a).collect()
    }

    // ---------------- 多人：牌手离开对局（800.4a） ----------------

    /// 牌手输了、对局还在继续：他拥有的牌全部离开对局，他操控的别人的东西放逐，堆叠上他的咒语与异能消失。
    pub(crate) fn player_leaves(&mut self, p: PlayerId) {
        // 进攻他（或他的鹏洛客、他守护的战役）的生物移出战斗（506.4a 之外，800.4a）
        if let Some(c) = self.combat.as_mut() {
            let gone: Vec<ObjectId> = c.attackers.iter().filter(|(_, d)| matches!(d, Target::Player(q) if *q == p)).map(|(a, _)| *a).collect();
            c.attackers.retain(|(a, _)| !gone.contains(a));
            c.defenders_to_ask.retain(|q| *q != p);
        }
        // 堆叠上他操控的咒语、异能不再存在
        let mine: Vec<Option<ObjectId>> = self.stack.iter().filter(|s| s.controller == p).map(|s| s.card).collect();
        self.stack.retain(|s| s.controller != p);
        for c in mine.into_iter().flatten() {
            if self.obj(c).owner != p {
                self.move_object(c, Zone::Exile, crate::pipeline::MoveOpts::default());
            } else {
                self.vanish(c);
            }
        }
        // 他拥有的对象离开对局。在场的那些照样触发离场异能（603.6c）：别人偷来的 Thragtusk 给操控者野兽、
        // 别人操控的巫妖掌控让操控者输掉。这些对象同时离开，先都在场上收完触发再让它们消失（603.10a 回头看）
        let owned: Vec<ObjectId> = self.objects.iter().filter(|o| o.owner == p && !matches!(o.zone, crate::state::Zone::Gone)).map(|o| o.id).collect();
        for &id in &owned {
            if self.obj(id).zone == Zone::Battlefield {
                let card = self.visible_name(id, id);
                self.collect_triggers(&Event::ZoneChanged { from: id, to: id, card, from_zone: Zone::Battlefield, to_zone: Zone::Gone });
            }
        }
        for id in owned {
            self.vanish(id);
        }
        // 还由他操控的（别人的）永久物放逐
        for id in self.battlefield.clone() {
            if self.obj(id).controller == p {
                self.move_object(id, Zone::Exile, crate::pipeline::MoveOpts::default());
            }
        }
        // 他操控的触发不再存在（含刚收进来的：他自己的离场触发、他操控的那些被放逐时的触发）
        self.pending_triggers.retain(|t| t.controller != p);
        if self.seat.initiative == Some(p) {
            // 离开的牌手有主动权：主动牌手取得（725.5）；是他自己的回合就给下一位
            let next = if self.active == p { self.next_alive_after(p) } else { self.active };
            self.seat.initiative = None;
            if next != p {
                self.take_initiative(next, None);
            }
        }
        self.seat.dungeons.remove(&p);
    }

    /// 对象直接离开对局（不是换区，不触发）。
    fn vanish(&mut self, id: ObjectId) {
        if self.obj(id).zone == Zone::Gone {
            return;
        }
        self.remove_from_zone_list(id);
        self.mem.command.retain(|&x| x != id);
        self.mem.effects.remove(&id);
        self.obj_mut(id).zone = Zone::Gone;
    }
}
