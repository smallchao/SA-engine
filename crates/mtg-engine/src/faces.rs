//! 牌的形态在规则层：施放多面牌的哪一面、转化与翻转、面朝下（变身、显化）、神授、重组、章节、职业、搭乘、昼夜。
//!
//! 做法是换「朝上那一面的定义」（`Obj.def`），实体牌（`Obj.card`）不动，换区时回到实体牌（711.8、708.10）。
//! 面朝下的 2/2、神授中的灵气、升了级的职业、重组后的装备，都是由实体牌派生出的一份定义：
//! 特征值、异能、触发、静态能力自然跟着走，层系统、触发收集、合法动作都不用另外认它们。

use std::sync::{Arc, OnceLock};

use crate::casting::actions::combos;
use crate::card::ability::{Effect, Modes, Node, TargetSlot};
use crate::card::faces::{FormEffect, FormTrigger, Layout, MorphKind};
use crate::card::statics::Mod;
use crate::card::{Ability, Activated, CardDef, CardType, Cost, CounterKind, Keyword, ValidExpr, Who};
use crate::decision::{Action, Choices, Decision, EngineError, Purpose};
use crate::events::Event;
use crate::ids::{ObjectId, PlayerId};
use crate::statics::layers::Characteristics;
use crate::mana::ManaCost;
use crate::pipeline::MoveOpts;
use crate::resolve::NodeResult;
use crate::state::{ContinuousEffect, Game, PendingTrigger, StackItem, Target, TriggerCtx, Zone};

/// 一个对象在形态上的状态。换区即新对象，全部归零（400.7）。
#[derive(Clone, Debug, Default)]
pub struct Form {
    /// 面朝下（708）
    pub face_down: bool,
    /// 由显化面朝下的（701.40c：是生物牌就能付法术力费用翻面）
    pub manifested: bool,
    /// 在冒险中（715.4）：主人可以从放逐区施放生物那一面
    pub on_adventure: bool,
    /// 职业等级（716），0 当 1 级
    pub class_level: u32,
    /// 以神授结附着（702.103）
    pub bestowed: bool,
    /// 以重组结附着（702.151）
    pub reconfigured: bool,
    /// 战役的守护者（310.8）
    pub protector: Option<PlayerId>,
    /// 房间开着的门（709.5）
    pub unlocked: [bool; 2],
    /// 最近一次转化时取的时间戳（0＝没转化过）：701.28f 判「放上堆叠后转化过没有」
    pub transformed_at: u64,
}

/// 昼夜（726）。
#[derive(Clone, Debug, Default)]
pub struct DayNight {
    /// None＝既非昼也非夜，Some(true)＝昼
    pub day: Option<bool>,
    /// 本回合主动牌手施放的咒语数（726.3a）
    pub spells_this_turn: u32,
    /// 本回合、上回合各位牌手施放的咒语数（老狼人）
    pub this_turn: Vec<u32>,
    pub last_turn: Vec<u32>,
}

/// 进战场时哪一面朝上。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum EnterAs {
    #[default]
    Front,
    /// 背面朝上：模态双面牌施放的背面、惊扰、以转化状态进场
    Back,
    FaceDown,
    Bestowed,
    /// 房间开着这扇门进场
    Door(usize),
}

fn is_room(card: &CardDef) -> bool {
    card.layout == Layout::Split && card.types.has_subtype("Room") && card.faces.len() == 2
}

/// 房间的可复制值里「门都锁着」的那份底子：开着的门并进来的异能去掉（锁／开不是可复制值，709.5）。不是房间为 None。
pub(crate) fn room_shell(def: &Arc<CardDef>) -> Option<Arc<CardDef>> {
    if !is_room(def) {
        return None;
    }
    if def.keywords.is_empty() && def.activated.is_empty() && def.mana_abilities.is_empty() && def.statics.is_empty() && def.replacements.is_empty() && def.triggers.is_empty() && def.seat.untap_other.is_empty() {
        return Some(def.clone());
    }
    let mut d = (**def).clone();
    d.keywords.clear();
    d.activated.clear();
    d.mana_abilities.clear();
    d.statics.clear();
    d.replacements.clear();
    d.triggers.clear();
    d.seat.untap_other.clear();
    Some(Arc::new(d))
}

/// 门开成这样时的定义（给复制效果用，见 crate::effects::objects::copy）。
pub(crate) fn room_with_doors(shell: &CardDef, unlocked: [bool; 2]) -> Arc<CardDef> {
    room_def(shell, unlocked)
}

/// 房间在战场上的样子：只有开着的门的特征与异能（709.5）。「这扇门开了」的触发记下是哪扇门。
fn room_def(card: &CardDef, unlocked: [bool; 2]) -> Arc<CardDef> {
    let mut d = card.clone();
    let open: Vec<(usize, &Arc<CardDef>)> = card.faces.iter().enumerate().filter(|(i, _)| unlocked[*i]).collect();
    d.name = open.iter().map(|(_, f)| f.name.as_str()).collect::<Vec<_>>().join(" // ");
    d.mana_cost = open.iter().fold(ManaCost::default(), |acc, (_, f)| acc.plus(&f.mana_cost));
    d.colors = vec![];
    d.faces = card.faces.clone();
    d.seat.untap_other.clear();
    for (i, f) in open {
        for c in &f.colors {
            if !d.colors.contains(c) {
                d.colors.push(*c);
            }
        }
        d.keywords.extend(f.keywords.iter().cloned());
        d.activated.extend(f.activated.iter().cloned());
        d.mana_abilities.extend(f.mana_abilities.iter().cloned());
        d.statics.extend(f.statics.iter().cloned());
        d.replacements.extend(f.replacements.iter().cloned());
        d.seat.untap_other.extend(f.seat.untap_other.iter().cloned());
        for t in &f.triggers {
            let mut t = t.clone();
            if let crate::card::TriggerMode::Form(FormTrigger::UnlockDoor { door, .. }) = &mut t.mode {
                *door = Some(i);
            }
            d.triggers.push(t);
        }
    }
    Arc::new(d)
}

/// 面朝下的样子：没有名字、颜色、类别以外的一切，2/2 生物（708.2a）。
fn face_down_def() -> Arc<CardDef> {
    static DEF: OnceLock<Arc<CardDef>> = OnceLock::new();
    DEF.get_or_init(|| Arc::new(CardDef::parse_face("Name:\nManaCost:no cost\nTypes:Creature\nPT:2/2").expect("固定写法"))).clone()
}

/// 伪装、斗篷面朝下的样子：有结界守护 {2} 的 2/2（702.168a、701.58a）。
fn face_down_ward_def() -> Arc<CardDef> {
    static DEF: OnceLock<Arc<CardDef>> = OnceLock::new();
    DEF.get_or_init(|| Arc::new(CardDef::parse_face("Name:\nManaCost:no cost\nTypes:Creature\nPT:2/2\nK:Ward:2").expect("固定写法"))).clone()
}

/// 这张牌面朝下时的样子。
/// 普通的面朝下 2/2（不带守护）。
pub(crate) fn face_down_def_of(card: &CardDef) -> Arc<CardDef> {
    face_down_of(card, false)
}

fn face_down_of(card: &CardDef, cloaked: bool) -> Arc<CardDef> {
    if cloaked || matches!(card.extra.morph, Some((MorphKind::Disguise, _))) {
        face_down_ward_def()
    } else {
        face_down_def()
    }
}

/// 神授中的样子：不是生物、是灵气、结附生物（702.103b）。
fn bestowed_def(card: &CardDef) -> Arc<CardDef> {
    let mut d = card.clone();
    d.types.types.retain(|t| *t != CardType::Creature);
    d.types.subtypes.retain(|s| !crate::filter::valid::is_creature_type(s));
    if !d.types.has_subtype("Aura") {
        d.types.subtypes.push("Aura".into());
    }
    d.keywords.push(Keyword::Enchant(ValidExpr::parse("Creature").expect("固定写法")));
    Arc::new(d)
}

/// 重组后结附着的样子：不是生物（702.151b）。
fn reconfigured_def(card: &CardDef) -> Arc<CardDef> {
    let mut d = card.clone();
    d.types.types.retain(|t| *t != CardType::Creature);
    d.types.subtypes.retain(|s| !crate::filter::valid::is_creature_type(s));
    Arc::new(d)
}

/// 连体：两半合成一个咒语，费用相加、异能按左右顺序拼起来（702.102c）。
fn fused_def(left: &CardDef, right: &CardDef) -> Arc<CardDef> {
    let mut d = left.clone();
    d.mana_cost = left.mana_cost.plus(&right.mana_cost);
    // 借模式的拼法：两半当成两个都选了的模式，目标位接着排
    let halves = vec![left.spell.clone().unwrap_or_default(), right.spell.clone().unwrap_or_default()];
    let both = Ability { slots: vec![], nodes: vec![], modes: Some(Box::new(Modes { choices: halves, min: 2, max: 2, count: None, ext: None })) };
    d.spell = Some(both.with_modes(&[0, 1]));
    d.colors = left.colors.clone();
    for c in &right.colors {
        if !d.colors.contains(c) {
            d.colors.push(*c);
        }
    }
    Arc::new(d)
}

/// 升到某一级的职业：卡面加上到这一级为止各级的异能（716.2）。
fn class_def(card: &CardDef, level: u32) -> Arc<CardDef> {
    let mut d = card.clone();
    for lv in card.extra.class_levels.iter().filter(|l| l.level <= level) {
        d.triggers.extend(lv.triggers.iter().cloned());
        d.statics.extend(lv.statics.iter().cloned());
        d.replacements.extend(lv.replacements.iter().cloned());
    }
    Arc::new(d)
}

fn single(effect: FormEffect) -> Ability {
    Ability { slots: vec![], nodes: vec![Node { effect: Effect::Form(effect), condition: None, optional: false }], modes: None }
}

fn form_effect(act: &Activated) -> Option<&FormEffect> {
    match act.ability.nodes.first().map(|n| &n.effect) {
        Some(Effect::Form(f)) => Some(f),
        _ => None,
    }
}

impl Game {
    /// 换朝上的那一面。特征值先按这一面的印刷值，在战场上的由下一次 refresh 再套持续效果。
    pub(crate) fn set_face(&mut self, id: ObjectId, def: Arc<CardDef>) {
        self.chars[id.index()] = Arc::new(Characteristics::printed(&def));
        self.obj_mut(id).def = def;
    }

    /// 选目标时牌还在手上（601.2c 在规则里已经上了堆叠）：分体牌在手上算两半合起来的颜色，
    /// 拿它去比「反某色」的辟邪、保护，红色那一半也会被反蓝的挡住。颜色或类别对不上、局面上又真有这类异能时，
    /// 给一份已翻到施放那一面的副本来判目标；否则不用（None），平时不多一次克隆。
    pub(crate) fn face_target_view(&self, card: ObjectId, def: &Arc<CardDef>) -> Option<Game> {
        use crate::card::Keyword as K;
        let o = self.obj(card);
        let c = self.chars(card);
        if Arc::ptr_eq(&o.def, def) || (c.colors == def.colors && c.types == def.types) {
            return None;
        }
        let matters = |k: &K| matches!(k, K::Protection(_) | K::ProtectionFrom(..) | K::HexproofFrom(_));
        let present = !self.fx.player_prot.is_empty() || self.battlefield.iter().any(|&b| self.chars(b).keywords.iter().any(matters)) || self.alive().into_iter().any(|p| self.player_keywords(p).iter().any(matters));
        present.then(|| {
            let mut view = self.clone();
            view.set_face(card, def.clone());
            view
        })
    }

    pub(crate) fn back_of(&self, id: ObjectId) -> Option<Arc<CardDef>> {
        let card = &self.obj(id).card;
        matches!(card.layout, Layout::Transform | Layout::Modal | Layout::Flip | Layout::Meld).then(|| card.faces.first().cloned()).flatten()
    }

    /// 对象的法术力值：转化双面牌与翻转牌背面朝上时按正面的法术力费用算（712.8e、710.4b）；
    /// 模态双面牌背面朝上用背面自己的费用（712.8e 只管转化双面牌）。
    pub fn mana_value_of(&self, id: ObjectId) -> u32 {
        let o = self.obj(id);
        if !o.form.face_down && matches!(o.card.layout, Layout::Transform | Layout::Flip) && self.shows_back(id) {
            return o.card.mana_cost.mana_value();
        }
        // 堆叠上的咒语：费用里的每个 {X} 按施放时定的值算；别处 X 算 0（202.3e）
        let x = match o.zone {
            crate::state::Zone::Stack if o.def.mana_cost.x > 0 => {
                let on_stack = self.stack.iter().chain(self.resolving.as_ref().map(|r| &r.item)).find(|s| s.card == Some(id));
                on_stack.map_or(0, |s| s.x) * o.def.mana_cost.x
            }
            // 正在按某个 X 校验施放（还没上堆叠）：许可里「法术力值 ≥4 的咒语」按上了堆叠的样子看（CastingX）
            _ if o.def.mana_cost.x > 0 => casting_x(id).map_or(0, |x| x * o.def.mana_cost.x),
            _ => 0,
        };
        o.def.mana_cost.mana_value() + x
    }

    /// 背面朝上（或已翻转）。
    pub fn shows_back(&self, id: ObjectId) -> bool {
        let o = self.obj(id);
        !o.form.face_down && self.back_of(id).is_some_and(|b| Arc::ptr_eq(&b, &o.def))
    }

    // ---------- 施放哪一面 ----------

    /// 这张牌此刻能怎么施放：每种办法给一份施放选择的底子（哪一面、面朝下、神授、返照……）。
    pub(crate) fn cast_ways(&self, player: PlayerId, card: ObjectId) -> Vec<Choices> {
        // 备法咒语的复制品：归来源永久物的操控者施放，牌是谁的不管（722.3c）
        if self.prepared_source(card).is_some() {
            return if self.prepared_caster(card) == Some(player) { vec![Choices::default()] } else { vec![] };
        }
        let o = self.obj(card);
        // 神授也是一种替代费用：有许可从别的区施放时照样能选，许可认不认按神授的样子（灵气）判
        let bestow = Choices { bestow: true, ..Choices::default() };
        let permit_bestow = o.card.extra.bestow.is_some() && self.stx_any_permit_for(card) && self.stx_select_way(player, card, &bestow).is_some();
        if o.owner != player && !self.trance_card(player, card) {
            return if permit_bestow { vec![bestow] } else { vec![] };
        }
        let def = o.card.clone();
        fn way(f: impl FnOnce(&mut Choices)) -> Choices {
            let mut c = Choices::default();
            f(&mut c);
            c
        }
        let face = |i: usize| way(|c| c.face = Some(i));
        let mut out = Vec::new();
        // 命令区里的指挥官照手里的办法施放
        match self.cast_zone(card) {
            Zone::Hand => {
                match def.layout {
                    Layout::Split => {
                        out.push(face(0));
                        if !def.faces.get(1).is_some_and(|r| r.extra.aftermath) {
                            out.push(face(1));
                        }
                        if def.faces.iter().any(|f| f.extra.fuse) {
                            out.push(face(2));
                        }
                    }
                    Layout::Modal | Layout::Adventure | Layout::Omen => {
                        out.push(Choices::default());
                        out.push(face(0));
                    }
                    Layout::Transform if def.extra.converted_cost.is_some() => {
                        out.push(Choices::default());
                        out.push(face(0));
                    }
                    _ => out.push(Choices::default()),
                }
                if self.morph_of(card).is_some() {
                    out.push(way(|c| c.face_down = true));
                }
                if def.extra.bestow.is_some() {
                    out.push(way(|c| c.bestow = true));
                }
            }
            Zone::Graveyard => {
                if self.flashback_cost(card).is_some() {
                    // 709.3a / 702.34a：分体牌从坟场返照时必须选定其中一半施放，只付那一半的法术力费用；融咒只在手牌生效（702.102a）
                    if def.layout == Layout::Split {
                        for f in self.permit_faces(card) {
                            out.push(way(|c| {
                                c.flashback = true;
                                c.face = Some(f);
                            }));
                        }
                    } else {
                        out.push(way(|c| c.flashback = true));
                        // 712.11b：模态双面牌以返照从坟场施放时也可以选背面
                        if def.layout == Layout::Modal {
                            for f in self.permit_faces(card) {
                                out.push(way(|c| {
                                    c.flashback = true;
                                    c.face = Some(f);
                                }));
                            }
                        }
                    }
                }
                // 「你可以用它的神授异能从坟场施放它」（crate::statics）
                if def.extra.bestow.is_some() && self.stx_way_permitted(card, crate::card::statics::restrictions::PermitWay::Bestow) {
                    out.push(way(|c| c.bestow = true));
                }
                if def.extra.disturb.is_some() && def.layout == Layout::Transform {
                    out.push(face(0));
                }
                if def.layout == Layout::Split && def.faces.get(1).is_some_and(|r| r.extra.aftermath) {
                    out.push(face(1));
                }
                // 复仇那一面只能从坟场施放
                if def.layout == Layout::Vengeance && !def.faces.is_empty() {
                    out.push(face(0));
                }
            }
            Zone::Exile if o.form.on_adventure => out.push(Choices::default()),
            _ => {}
        }
        if permit_bestow && !out.contains(&bestow) {
            out.push(bestow);
        }
        // 地不能施放（305.9）
        out.retain(|w| !self.cast_def(card, w).types.has(CardType::Land));
        out
    }

    /// 这种施放办法合不合法（哪一面、从哪个区）。
    pub(crate) fn cast_way_ok(&self, player: PlayerId, card: ObjectId, c: &Choices) -> bool {
        self.cast_ways(player, card).iter().any(|w| w.face == c.face && w.face_down == c.face_down && w.bestow == c.bestow && w.flashback == c.flashback)
    }

    /// 这张牌的变身类异能：卡面的，或持续效果给的伪装（Disguise Agent：费用＝它的法术力费用）。
    pub(crate) fn morph_of(&self, id: ObjectId) -> Option<(MorphKind, Cost)> {
        let o = self.obj(id);
        if let Some(m) = &o.card.extra.morph {
            return Some(m.clone());
        }
        self.granted_disguise(id).then(|| (MorphKind::Disguise, Cost { mana: o.card.mana_cost.clone(), ..Cost::default() }))
    }

    /// 持续效果给了它伪装。面朝下的、刚换区还没重算特征值的也要认，所以直接对着静态能力的作用对象判。
    fn granted_disguise(&self, id: ObjectId) -> bool {
        if self.chars(id).keywords.contains(&Keyword::DisguiseManaCost) {
            return true;
        }
        let grants = |def: &crate::card::StaticDef| match def {
            crate::card::StaticDef::Continuous { affected, mods, .. } if mods.contains(&Mod::AddKeyword(Keyword::DisguiseManaCost)) => affected.valid.clone(),
            _ => None,
        };
        let mut all: Vec<(ObjectId, crate::card::StaticDef)> = self.active_statics();
        for (s, st) in self.stx_statics() {
            if let crate::card::statics::restrictions::StxStatic::InZones { inner, .. } = st {
                all.push((s, inner.def.clone()));
            }
        }
        all.iter().any(|(s, def)| grants(def).is_some_and(|v| self.card_matches(&v, id, *s, self.obj(*s).controller)))
    }

    /// 以这种办法施放时，咒语是哪一面（709.3、712.11、715.3、708.4）。
    pub(crate) fn cast_def(&self, card: ObjectId, c: &Choices) -> Arc<CardDef> {
        if let Some(d) = self.kw_cast_def(card, c) {
            return d;
        }
        let o = self.obj(card);
        if c.face_down {
            return face_down_of(&o.card, self.granted_disguise(card));
        }
        if c.bestow {
            return bestowed_def(&o.card);
        }
        match c.face {
            Some(2) if o.card.layout == Layout::Split && o.card.faces.len() == 2 => fused_def(&o.card.faces[0], &o.card.faces[1]),
            Some(i) => o.card.faces.get(i).cloned().unwrap_or_else(|| o.def.clone()),
            None => o.def.clone(),
        }
    }

    /// 按施放的那一面看的局面：施放历险、预兆、备法、模态双面牌背面、惊扰、神授、面朝下、原型……时，
    /// 咒语只有那一面的特征（601.3e、709.3、712.11、715.3、708.4），费用改变、用途受限的法术力、
    /// 「如同有闪现」这些都按那一面判，不看牌在手里（坟场、放逐区）的样子。
    /// 施放的就是朝上那一面时不用换，原样借出去。
    pub(crate) fn cast_view(&self, card: ObjectId, way: &Choices) -> std::borrow::Cow<'_, Game> {
        if self.kw.cast_view == Some(card) {
            return std::borrow::Cow::Borrowed(self);
        }
        let def = self.cast_def(card, way);
        if Arc::ptr_eq(&def, &self.obj(card).def) {
            return std::borrow::Cow::Borrowed(self);
        }
        let mut view = self.clone();
        view.set_face(card, def);
        // 给这张牌本身的许可与区外施放关键字（返照、逃脱、谐颂、重溯）跟着牌走，不随分体／多面切换丢掉
        let granted = self.chars(card).granted.clone();
        let kept_kws: Vec<Keyword> = self
            .chars(card)
            .keywords
            .iter()
            .filter(|k| matches!(k, Keyword::Flashback(_) | Keyword::FlashbackOwnCost | Keyword::Escape(_) | Keyword::JumpStart | Keyword::Retrace))
            .cloned()
            .collect();
        if !granted.is_empty() || !kept_kws.is_empty() {
            let ch = Arc::make_mut(&mut view.chars[card.index()]);
            if !granted.is_empty() {
                ch.granted = granted;
            }
            for k in kept_kws {
                if !ch.keywords.contains(&k) {
                    ch.keywords.push(k);
                }
            }
        }
        view.kw.cast_view = Some(card);
        std::borrow::Cow::Owned(view)
    }

    /// 靠许可施放（「你可以从放逐区使用它」「你可以不付费施放咒语」）时，除了朝上那一面还能选的面：
    /// 历险、预兆、模态双面牌的另一面，分体牌的两半（709.3a、712.11b、715.3a：只按选的那一面判能不能施放）。
    /// 分体牌没有「整张施放」，融咒只在手里（702.102a）；余波那一半只能照它自己的办法从坟场施放。
    pub(crate) fn permit_faces(&self, card: ObjectId) -> Vec<usize> {
        let def = &self.obj(card).card;
        let mut out = match def.layout {
            Layout::Split => {
                let mut v = vec![0];
                if !def.faces.get(1).is_some_and(|r| r.extra.aftermath) {
                    v.push(1);
                }
                if self.cast_zone(card) == Zone::Hand && def.faces.iter().any(|f| f.extra.fuse) {
                    v.push(2);
                }
                v
            }
            Layout::Modal | Layout::Adventure | Layout::Omen => vec![0],
            _ => vec![],
        };
        out.retain(|&i| !self.cast_def(card, &Choices { face: Some(i), ..Choices::default() }).types.has(CardType::Land));
        out
    }

    /// 这种办法不是照卡面付费时的费用：面朝下 {3}、神授费用、惊扰费用（替代费用，601.2b）。
    /// 整份费用都带上：法术力之外的那几项也是这种办法的费用（「神授—{R}，搜集证据 6」）。
    pub(crate) fn way_cost(&self, card: ObjectId, c: &Choices) -> Option<Cost> {
        let o = self.obj(card);
        if c.face_down {
            return Some(Cost { mana: ManaCost { generic: 3, ..ManaCost::default() }, ..Cost::default() });
        }
        if c.bestow {
            return o.card.extra.bestow.clone();
        }
        if o.zone == Zone::Graveyard && c.face == Some(0) && o.card.layout == Layout::Transform {
            return o.card.extra.disturb.clone();
        }
        // 命令区里的指挥官照手里的办法施放（cast_zone）
        if self.cast_zone(card) == Zone::Hand && c.face == Some(0) && o.card.layout == Layout::Transform {
            return o.card.extra.converted_cost.clone();
        }
        None
    }

    /// 移上堆叠之后：堆叠上的咒语只有施放的那一面（或面朝下的样子）。
    pub(crate) fn cast_as(&mut self, on_stack: ObjectId, def: Arc<CardDef>, c: &Choices) {
        // 复仇咒语和余波那一半一样：离开堆叠时放逐
        let aftermath = def.extra.aftermath || (def.layout == Layout::Vengeance && !def.types.is_permanent());
        if !Arc::ptr_eq(&def, &self.obj(on_stack).def) {
            self.set_face(on_stack, def);
        }
        let o = self.obj_mut(on_stack);
        o.form.face_down = c.face_down;
        o.form.bestowed = c.bestow;
        if aftermath {
            // 余波那一半离开堆叠时放逐（702.127a），和返照同一个出口
            o.flashback = true;
        }
    }

    /// 堆叠上的永久物咒语结算后以哪一面进场。
    pub(crate) fn enter_as_from_stack(&self, card: ObjectId) -> EnterAs {
        let o = self.obj(card);
        if o.form.face_down {
            EnterAs::FaceDown
        } else if o.form.bestowed {
            EnterAs::Bestowed
        } else if !Arc::ptr_eq(&o.def, &o.card) && matches!(o.card.layout, Layout::Transform | Layout::Modal) {
            EnterAs::Back
        } else if let Some(i) = o.card.faces.iter().position(|f| o.card.layout == Layout::Split && Arc::ptr_eq(f, &o.def)) {
            // 施放了房间的一半：那扇门开着进场（709.5e）
            EnterAs::Door(i)
        } else {
            EnterAs::Front
        }
    }

    /// 刚进战场的对象定下朝上的那一面。
    pub(crate) fn apply_enter_as(&mut self, id: ObjectId, how: EnterAs) {
        let card = self.obj(id).card.clone();
        let how = match how {
            // 夜里昼出的牌以转化状态进场（702.145d）
            EnterAs::Front if self.day_night.day == Some(false) && card.extra.daybound => EnterAs::Back,
            h => h,
        };
        match how {
            EnterAs::Front if is_room(&card) => self.set_face(id, room_def(&card, [false, false])),
            EnterAs::Front => {}
            EnterAs::Door(i) => {
                if is_room(&card) {
                    self.unlock_door(id, i);
                }
            }
            EnterAs::Back => {
                if let Some(b) = self.back_of(id) {
                    self.set_face(id, b);
                }
            }
            EnterAs::FaceDown => {
                self.set_face(id, face_down_of(&card, self.granted_disguise(id)));
                self.obj_mut(id).form.face_down = true;
            }
            EnterAs::Bestowed => {
                self.set_face(id, bestowed_def(&card));
                self.obj_mut(id).form.bestowed = true;
            }
        }
    }

    /// 进场以后：忠诚、防御指示物（306.5b、310.4b），章节第一个传说指示物（714.3a），职业从 1 级起。
    pub(crate) fn form_entered(&mut self, id: ObjectId) {
        let def = self.obj(id).def.clone();
        if let Some(n) = def.loyalty.filter(|&n| n > 0) {
            self.add_entering_counters(id, CounterKind::loyalty(), n);
        }
        if let Some(n) = def.defense.filter(|&n| n > 0) {
            self.add_entering_counters(id, defense(), n);
        }
        if def.types.has(CardType::Battle) {
            // 守护者只能是操控者的对手（310.11a）。这里先取座次上离得最近的一位（预摆进场、只有一位对手的局就是它），
            // 真正进场的路径接着问人（Game::choose_battle_protector）；双头巨人里座次上的下一位可能是队友，不能直接拿
            let ctl = self.obj(id).controller;
            let n = self.players.len();
            let foes = self.opponents(ctl);
            self.obj_mut(id).form.protector = foes.into_iter().min_by_key(|p| (p.index() + n - ctl.index()) % n);
        }
        if !def.extra.class_levels.is_empty() {
            self.obj_mut(id).form.class_level = 1;
        }
        if !def.extra.chapters.is_empty() {
            // 效果给的预读也算（进场时 crate::keywords::etb_more 已按将有的特征值重算过）；
            // 血月下进场的萨加地没有章节异能，也就没有预读（305.7）
            let lost = self.entry_lost_now(id);
            if !lost && (def.extra.read_ahead || self.chars(id).has(&crate::card::Keyword::ReadAhead)) && def.extra.chapters.len() > 1 {
                // 预读本是进场时选（替代效果）；这里改成紧接着的一个异能来问，传说指示物那时再放（简化）
                let ctl = self.obj(id).controller;
                self.pending_triggers.push(PendingTrigger { source: id, controller: ctl, ability: Arc::new(single(FormEffect::ReadAhead)), optional: false, ctx: TriggerCtx::default() });
            } else {
                self.add_counters(id, lore(), 1);
            }
        }
    }

    /// 战役进场时操控者选守护者（310.11a）：只有一位对手不问；多人局在进场途中就问（crate::suspend），选定了才算进场。
    pub(crate) fn choose_battle_protector(&mut self, id: ObjectId) {
        if !self.obj(id).def.types.has(CardType::Battle) {
            return;
        }
        let ctl = self.obj(id).controller;
        let foes = self.opponents(ctl);
        if foes.len() < 2 {
            return;
        }
        let d = Decision::PickOptions { player: ctl, source: Some(id), purpose: Purpose::BattleProtector, options: foes.iter().map(|&p| crate::decision::Opt::Player(p)).collect(), min: 1, max: 1 };
        if let Some(Action::PickOptions { picks }) = self.mid_ask(d) {
            if let Some(&p) = picks.first().and_then(|&i| foes.get(i)) {
                self.obj_mut(id).form.protector = Some(p);
            }
        }
    }

    /// 冒险、预兆的咒语结算完不进坟场：冒险放逐待施放（715.4），预兆洗回牌库。处理了返回 true。
    pub(crate) fn face_spell_resolved(&mut self, card: ObjectId) -> bool {
        let o = self.obj(card);
        if o.flashback || Arc::ptr_eq(&o.def, &o.card) {
            return false;
        }
        match o.card.layout {
            Layout::Adventure => {
                if let Some(n) = self.move_object(card, Zone::Exile, MoveOpts::default()) {
                    if self.obj(n).zone == Zone::Exile {
                        self.obj_mut(n).form.on_adventure = true;
                    }
                }
                true
            }
            Layout::Omen => {
                let owner = self.obj(card).owner;
                self.move_object(card, Zone::Library, MoveOpts::default());
                self.shuffle_library(owner);
                self.emit(Event::Shuffled { player: owner });
                true
            }
            _ => false,
        }
    }

    /// 神授的咒语结算时目标已不合法：不会失效，改为以生物结算（702.103e）。
    pub(crate) fn bestow_fallback(&mut self, item: &mut StackItem) {
        let Some(card) = item.card else { return };
        if !self.obj(card).form.bestowed {
            return;
        }
        let legal = item.ability.as_ref().is_some_and(|ab| {
            ab.slots.first().is_some_and(|s| item.targets.first().is_some_and(|ts| ts.iter().any(|t| self.target_still_legal(s, *t, item.source, item.controller))))
        });
        if !legal {
            let def = self.obj(card).card.clone();
            self.set_face(card, def);
            self.obj_mut(card).form.bestowed = false;
            item.ability = None;
            item.targets.clear();
        }
    }

    /// 模态双面牌背面是地时，下地就是下背面（712.12）。两面都是地的（通路）默认下正面，背面另列一个动作（[`Self::land_back_choosable`]）。
    pub(crate) fn land_face(&self, card: ObjectId) -> EnterAs {
        let o = self.obj(card);
        let front_land = o.card.types.has(CardType::Land);
        match (o.card.layout, self.back_of(card)) {
            (Layout::Modal, Some(b)) if !front_land && b.types.has(CardType::Land) => EnterAs::Back,
            _ => EnterAs::Front,
        }
    }

    /// 两面都是地的模态双面牌（通路）：下地时可以选下背面。
    pub(crate) fn land_back_choosable(&self, card: ObjectId) -> bool {
        let o = self.obj(card);
        o.zone != Zone::Battlefield && o.card.layout == Layout::Modal && o.card.types.has(CardType::Land) && self.back_of(card).is_some_and(|b| b.types.has(CardType::Land))
    }

    pub(crate) fn is_land_card(&self, card: ObjectId) -> bool {
        // 背面是地的模态双面牌在哪个区都能当地下，只要有下地的许可（牌库顶、坟场、放逐区；许可按地那一面判，stx_may_play_land）
        self.chars(card).is(CardType::Land) || (self.obj(card).zone != Zone::Battlefield && self.land_face(card) == EnterAs::Back)
    }

    // ---------- 起动：搭乘、职业升级、重组、翻面特殊行动 ----------

    /// 这一块给永久物带出的起动式异能，接在卡面与关键字给的之后。
    pub(crate) fn form_activations(&self, source: ObjectId) -> Vec<Activated> {
        let o = self.obj(source);
        let mut out = Vec::new();
        if o.zone != Zone::Battlefield {
            return out;
        }
        let act = |cost: Cost, ability: Ability, sorcery_speed: bool| Activated { cost, ability, sorcery_speed, zone: Zone::Battlefield, once_per_turn: false };
        if o.form.face_down {
            // 翻面是特殊行动，任何有优先权的时候都行（116.2b）；「不能被翻成正面」（Karlov Watchdog）时不给，免得白付费用
            if self.trx_face_up_prevented(source) {
                return out;
            }
            if let Some((_, cost)) = self.morph_of(source) {
                out.push(act(cost, single(FormEffect::TurnUpSpecial), false));
            }
            if o.form.manifested && o.card.types.has(CardType::Creature) {
                out.push(act(Cost { mana: o.card.mana_cost.clone(), ..Cost::default() }, single(FormEffect::TurnUpSpecial), false));
            }
            return out;
        }
        if self.chars(source).abilities_removed {
            return out;
        }
        if let Some(room) = self.room_base(source) {
            // 开锁着的门：法术时机的特殊行动（709.5f）。成了房间复制品的（变幻林地）一样能开
            for (i, f) in room.faces.iter().enumerate() {
                if !o.form.unlocked[i] {
                    out.push(act(Cost { mana: f.mana_cost.clone(), ..Cost::default() }, single(FormEffect::UnlockDoor(i)), true));
                }
            }
        }
        // 卡面的搭乘，或持续效果给的（crate::casting::variable_costs）
        if self.crew_need(source).is_some() {
            out.push(Activated { once_per_turn: o.card.extra.crew_once, ..act(Cost::default(), single(FormEffect::Crewed), false) });
            // 「可以改为……而不付搭乘费用」
            if let Some(alt) = &o.card.extra.crew_alt {
                out.push(Activated { once_per_turn: o.card.extra.crew_once, ..act(alt.clone(), single(FormEffect::Crewed), false) });
            }
        }
        let level = o.form.class_level.max(1);
        if let Some(next) = o.card.extra.class_levels.iter().find(|l| l.level == level + 1) {
            out.push(act(next.cost.clone(), single(FormEffect::ClassLevel(next.level)), true));
        }
        if let Some(cost) = &o.card.extra.reconfigure {
            let attach = Ability {
                slots: vec![TargetSlot { valid: ValidExpr::parse("Creature.YouCtrl+Other").expect("固定写法"), zone: Zone::Battlefield, min: 1, max: 1, count: None }],
                nodes: vec![Node { effect: Effect::Form(FormEffect::ReconfigureAttach(Who::Slot(0))), condition: None, optional: false }],
                modes: None,
            };
            out.push(act(cost.clone(), attach, true));
            if o.attached_to.is_some() {
                out.push(act(cost.clone(), single(FormEffect::ReconfigureUnattach), true));
            }
        }
        out
    }

    /// 起动的选法底子：搭乘要选横置哪些生物，其余一份空的。
    pub(crate) fn activation_bases(&self, player: PlayerId, source: ObjectId, index: usize, act: &Activated) -> Vec<Choices> {
        // 忠诚 −X：X 取 0 到现有的数
        if let Some(kind) = act.cost.parts.iter().find_map(|p| if let crate::card::CostPart::SubCounterX { kind } = p { Some(kind) } else { None }) {
            let have = self.obj(source).counters.get(kind).copied().unwrap_or(0).clamp(0, 20) as u32;
            return (0..=have).map(|x| Choices { x, ..Choices::default() }).collect();
        }
        if let Some(b) = self.kw_activation_bases(player, source, index, act) {
            return b;
        }
        if let Some(b) = self.cost_x_bases(player, source, index, act) {
            return b;
        }
        // 改付别的费用搭乘的（克朗心脏：移去鹏洛客的忠诚指示物）不用横置生物
        let Some(FormEffect::Crewed) = form_effect(act).filter(|_| act.cost.parts.is_empty()) else { return vec![Choices::default()] };
        let need = self.crew_need(source).unwrap_or(0) as i32;
        let crew: Vec<ObjectId> = self.crew_candidates(player, source);
        let power = |set: &[usize]| set.iter().map(|&i| self.tap_power(crew[i], true)).sum::<i32>();
        // 只列「少一个就不够」的组合，免得选法爆炸
        let mut out = Vec::new();
        for set in combos(crew.len(), 1, crew.len().min(6)) {
            if power(&set) >= need && set.iter().all(|&skip| power(&set.iter().copied().filter(|&i| i != skip).collect::<Vec<_>>()) < need) {
                out.push(Choices { tap: set.iter().map(|&i| crew[i]).collect(), ..Choices::default() });
                if out.len() >= 8 {
                    break;
                }
            }
        }
        // 界面只能点列出来的组合里的生物：前 8 种被别的生物占满时，给每个还没露面的生物补一种含它的组合
        // （从小的往上凑够，再把多余的大个子去掉）
        let mut by_power: Vec<usize> = (0..crew.len()).collect();
        by_power.sort_by_key(|&i| (self.tap_power(crew[i], true), crew[i]));
        for c in 0..crew.len() {
            if out.iter().any(|ch| ch.tap.contains(&crew[c])) {
                continue;
            }
            let mut set = vec![c];
            for &i in by_power.iter().filter(|&&i| i != c) {
                if power(&set) >= need {
                    break;
                }
                set.push(i);
            }
            if power(&set) < need {
                continue;
            }
            for &i in by_power.iter().rev().filter(|&&i| i != c) {
                if let Some(at) = set.iter().position(|&s| s == i) {
                    let rest: Vec<usize> = set.iter().copied().filter(|&s| s != i).collect();
                    if power(&rest) >= need {
                        set.remove(at);
                    }
                }
            }
            let mut tap: Vec<ObjectId> = set.iter().map(|&i| crew[i]).collect();
            tap.sort();
            if !out.iter().any(|ch| {
                let mut t = ch.tap.clone();
                t.sort();
                t == tap
            }) {
                out.push(Choices { tap, ..Choices::default() });
            }
        }
        out
    }

    fn crew_candidates(&self, player: PlayerId, source: ObjectId) -> Vec<ObjectId> {
        self.permanents_of(player).into_iter().filter(|&id| id != source && !self.obj(id).tapped && self.is_creature(id) && !self.stx_cant_crew(id)).collect()
    }

    /// 这一块对起动的额外限制：忠诚异能（606.3）、搭乘横置的生物（702.122）。
    pub(crate) fn form_activation_check(&self, player: PlayerId, source: ObjectId, act: &Activated, c: &Choices) -> Result<(), EngineError> {
        let bad = |s: &str| Err(EngineError::Illegal(s.into()));
        if act.is_loyalty() {
            if !(self.is_turn_of(player) && self.step.is_main() && self.stack.is_empty()) && !self.stx_ability_flash(player, source, act) {
                return bad("忠诚异能只能在法术时机起动");
            }
            // 每回合每个永久物只能起动一次忠诚异能（606.3）
            let acts = self.activated_of(source);
            let done: u32 = self.obj(source).activations.iter().filter(|(&i, _)| acts.get(i).is_some_and(|a| a.is_loyalty())).map(|(_, &n)| n).sum();
            if done > self.stx_extra_loyalty_acts(source) {
                return bad("这个鹏洛客本回合已经起动过忠诚异能");
            }
        }
        if let Some(FormEffect::Crewed) = form_effect(act).filter(|_| act.cost.parts.is_empty()) {
            let need = self.crew_need(source).unwrap_or(0) as i32;
            let ok_set = self.crew_candidates(player, source);
            let mut u = c.tap.clone();
            u.sort();
            u.dedup();
            let power: i32 = c.tap.iter().map(|&id| self.tap_power(id, true)).sum();
            if u.len() != c.tap.len() || !c.tap.iter().all(|t| ok_set.contains(t)) || power < need {
                return bad("搭乘要横置总力量够的未横置生物");
            }
        } else if let Some(ok) = self.kw_activation_taps_ok(player, source, act, c) {
            if !ok {
                return bad("横置的生物不合规");
            }
        } else if !c.tap.is_empty() {
            return bad("这条异能不横置生物作费用");
        }
        if let Some(FormEffect::ClassLevel(n)) = form_effect(act) {
            if self.obj(source).form.class_level.max(1) + 1 != *n {
                return bad("职业只能升到下一级");
            }
        }
        Ok(())
    }

    /// 付这一块的额外费用（搭乘横置的生物）。
    pub(crate) fn pay_form_costs(&mut self, c: &Choices) {
        for &id in &c.tap {
            self.tap(id);
        }
    }

    /// 翻面这类特殊行动不用堆叠（116.2b）。
    pub(crate) fn is_special_action(act: &Activated) -> bool {
        matches!(form_effect(act), Some(FormEffect::TurnUpSpecial | FormEffect::UnlockDoor(_)))
    }

    /// 做这件事的是这条特殊行动（由它的操控者），触发与替代里的「由你操控的咒语或异能」认得到
    /// （恐惧滋长 `ValidCause$ SpellAbility.YouCtrl`：用显化规则付费翻面也算你翻的）。
    pub(crate) fn do_special_action(&mut self, source: ObjectId, act: &Activated) {
        self.track.acting.push(source);
        self.special_action_body(source, act);
        self.track.acting.pop();
    }

    fn special_action_body(&mut self, source: ObjectId, act: &Activated) {
        if let Some(FormEffect::UnlockDoor(i)) = form_effect(act) {
            self.unlock_door(source, *i);
        }
        if let Some(FormEffect::TurnUpSpecial) = form_effect(act) {
            let megamorph = matches!(self.obj(source).card.extra.morph, Some((MorphKind::Megamorph, _))) && !self.obj(source).form.manifested;
            self.turn_face_up(source);
            if megamorph && !self.obj(source).form.face_down {
                self.add_counters(source, CounterKind::P1P1, 1);
            }
        }
    }

    // ---------- 效果 ----------

    fn form_targets(&self, w: &Who, item: &StackItem) -> Vec<ObjectId> {
        match w {
            Who::Defined(crate::card::Defined::Itself) => vec![item.source],
            _ => self.who_objects(w, item),
        }
        .into_iter()
        .filter(|&id| self.is_on_battlefield(id))
        .collect()
    }

    pub(crate) fn exec_form(&mut self, f: &FormEffect, item: &StackItem, _answer: Option<Action>) -> Result<NodeResult, EngineError> {
        let src = item.source;
        match f {
            FormEffect::Transform(w) | FormEffect::Flip(w) | FormEffect::TurnFaceUp(w) | FormEffect::TurnFaceDown { who: w, .. } => {
                for id in self.form_targets(w, item) {
                    if matches!(f, FormEffect::Transform(_)) && self.transformed_since(id, item) {
                        continue;
                    }
                    self.state_on(f, id);
                }
            }
            FormEffect::Unspecialize { who, remember } => {
                for id in self.who_objects(who, item) {
                    if self.unspecialize(id) && *remember {
                        self.remember(src, [Target::Object(id)]);
                    }
                }
            }
            FormEffect::ChooseThen { valid, min, max, then } => {
                let options: Vec<ObjectId> = self.battlefield.iter().copied().filter(|&c| self.card_matches(valid, c, src, item.controller)).collect();
                let max = (self.amount(max, item).max(0) as usize).min(options.len());
                let min = min.as_ref().map_or(max, |m| self.amount(m, item).max(0) as usize).min(max);
                let picked = match _answer {
                    Some(Action::PickCards { cards }) => {
                        if cards.len() < min || cards.len() > max || cards.iter().any(|c| !options.contains(c)) {
                            return Err(EngineError::Illegal("选的牌不合要求".into()));
                        }
                        cards
                    }
                    Some(a) => return Err(EngineError::Illegal(format!("要选牌，不能 {a:?}"))),
                    None if max == 0 => vec![],
                    None if min == max && max == options.len() => options,
                    None => return Ok(NodeResult::Need(Decision::PickCards { player: item.controller, source: Some(src), purpose: Purpose::ChooseCard, options, min, max })),
                };
                for id in picked {
                    self.state_on(then, id);
                }
            }
            FormEffect::RevealTurnUp { who, valid } => {
                let Some(id) = self.form_targets(who, item).into_iter().find(|&c| self.obj(c).form.face_down) else { return Ok(NodeResult::Done) };
                // 亮出的是实体牌；是那类牌才问要不要翻上来
                if _answer.is_none() {
                    self.emit(Event::Revealed { player: item.controller, cards: vec![id] });
                }
                let card = self.obj(id).card.clone();
                let fits = valid.alts.iter().any(|a| match &a.base {
                    crate::card::filter::valid::Base::Type(t) => card.types.has(*t),
                    crate::card::filter::valid::Base::Card => true,
                    _ => false,
                });
                if !fits {
                    return Ok(NodeResult::Done);
                }
                match _answer {
                    Some(Action::PickOptions { picks }) if picks == [0] => self.turn_face_up(id),
                    Some(Action::PickOptions { .. }) => {}
                    Some(a) => return Err(EngineError::Illegal(format!("要回答是否，不能 {a:?}"))),
                    None => {
                        return Ok(NodeResult::Need(Decision::PickOptions { player: item.controller, source: Some(src), purpose: Purpose::Optional, options: vec![crate::decision::Opt::Yes, crate::decision::Opt::No], min: 1, max: 1 }));
                    }
                }
            }
            FormEffect::Manifest(m) => return self.manifest(m, item, _answer),
            FormEffect::Crewed => {
                if self.is_on_battlefield(src) {
                    let timestamp = self.next_timestamp();
                    self.effects.push(ContinuousEffect { source: self.resolving_source(), timestamp, affected: vec![src], mods: vec![Mod::AddType(CardType::Artifact), Mod::AddType(CardType::Creature)], until_end_of_turn: true });
                    self.emit(Event::BecameCrewed { vehicle: src });
                }
            }
            FormEffect::ClassLevel(n) => {
                if self.is_on_battlefield(src) && self.obj(src).form.class_level.max(1) + 1 == *n {
                    let def = class_def(&self.obj(src).card, *n);
                    self.set_face(src, def);
                    self.obj_mut(src).form.class_level = *n;
                    self.refresh();
                    self.emit(Event::ClassLevelGained { card: src, level: *n });
                }
            }
            FormEffect::TurnUpSpecial => self.turn_face_up(src),
            FormEffect::SiegeDefeated => return self.siege_defeated(item, _answer),
            FormEffect::UnlockDoor(i) => self.unlock_door(src, *i),
            FormEffect::ReadAhead => {
                if !self.is_on_battlefield(src) {
                    return Ok(NodeResult::Done);
                }
                let n = self.obj(src).def.extra.chapters.len() as i32;
                let pick = match _answer {
                    Some(Action::PickNumber { n }) => n,
                    Some(a) => return Err(EngineError::Illegal(format!("要选第几章，不能 {a:?}"))),
                    None => return Ok(NodeResult::Need(Decision::PickNumber { player: item.controller, source: Some(src), purpose: Purpose::ReadAhead, min: 1, max: n })),
                };
                // 比选的那章小的章节不触发（714.3c）：先悄悄放到前一章，再放一个触发选的那章
                if pick > 1 {
                    *self.obj_mut(src).counters.entry(lore()).or_insert(0) += pick - 1;
                }
                self.add_counters(src, lore(), 1);
            }
            FormEffect::EnterTransformed { who, tapped } => {
                for id in self.who_to_move(who, item, None) {
                    let o = self.obj(id);
                    if o.zone == Zone::Battlefield || o.zone == Zone::Gone || o.card.layout != Layout::Transform {
                        continue;
                    }
                    let owner = o.owner;
                    self.move_object(id, Zone::Battlefield, MoveOpts { controller: Some(owner), tapped: *tapped, face: EnterAs::Back, ..MoveOpts::default() });
                }
            }
            FormEffect::ReconfigureAttach(w) => {
                if let Some(t) = self.form_targets(w, item).into_iter().next() {
                    if self.is_on_battlefield(src) && src != t {
                        let def = reconfigured_def(&self.obj(src).card);
                        self.set_face(src, def);
                        self.obj_mut(src).form.reconfigured = true;
                        self.obj_mut(src).attached_to = Some(t);
                        let ts = self.next_timestamp();
                        self.obj_mut(src).timestamp = ts;
                        self.emit(Event::Attached { card: src, to: t });
                    }
                }
            }
            FormEffect::ReconfigureUnattach => {
                if self.is_on_battlefield(src) {
                    self.obj_mut(src).attached_to = None;
                    self.end_reconfigure(src);
                }
            }
        }
        Ok(NodeResult::Done)
    }

    /// 701.28f：永久物自己的异能要转化它，而它在这条异能放上堆叠后（延迟触发：造出这条延迟触发后）已转化过，就不再转化。
    /// 大天使艾维欣连死几只生物排了几条「下一个维持开始时转化」：只翻一次，后面几条不会翻回来。
    fn transformed_since(&self, id: ObjectId, item: &StackItem) -> bool {
        if item.is_spell() || id != item.source {
            return false;
        }
        let since = item.ctx.more.as_ref().and_then(|m| m.delayed_since).unwrap_or(item.ctx.serial);
        since != 0 && self.obj(id).form.transformed_at > since
    }

    /// 对一个永久物做转化、翻转、翻成面朝上／面朝下（`f` 的作用对象不看）。
    fn state_on(&mut self, f: &FormEffect, id: ObjectId) {
        if !self.is_on_battlefield(id) {
            return;
        }
        match f {
            FormEffect::Transform(_) => {
                let dn = &self.obj(id).card.extra;
                // 昼出夜出的只随昼夜转化（702.145c）
                if !(dn.daybound || self.obj(id).def.extra.nightbound) {
                    self.transform(id);
                }
            }
            FormEffect::Flip(_) => {
                if self.obj(id).card.layout == Layout::Flip && !self.shows_back(id) {
                    if let Some(b) = self.back_of(id) {
                        self.set_face(id, b);
                    }
                }
            }
            FormEffect::TurnFaceUp(_) => self.turn_face_up(id),
            FormEffect::TurnFaceDown { as_, .. } => self.turn_face_down(id, as_.as_ref()),
            _ => {}
        }
    }

    /// 翻成面朝下：变成没有名字与异能的 2/2 生物（或效果说的样子）；双面牌不会被翻成面朝下（711.? ／ 712.?）。
    /// 还是同一个对象，作用于它的持续效果照旧；有变身的能照常付费翻回来。
    pub(crate) fn turn_face_down(&mut self, id: ObjectId, as_: Option<&(String, i32, i32)>) {
        let o = self.obj(id);
        if !self.is_on_battlefield(id) || o.form.face_down || matches!(o.card.layout, Layout::Transform | Layout::Modal | Layout::Meld) {
            return;
        }
        let def = match as_ {
            Some((types, pw, th)) => match CardDef::parse_face(&format!("Name:\nManaCost:no cost\nTypes:{types}\nPT:{pw}/{th}")) {
                Ok(d) => Arc::new(d),
                Err(_) => face_down_def(),
            },
            None => face_down_of(&o.card, false),
        };
        self.set_face(id, def);
        let o = self.obj_mut(id);
        o.form.face_down = true;
        o.form.manifested = false;
        self.refresh();
    }

    /// 显化／斗篷（701.40、701.58）：一张张面朝下放进战场，由显化者操控。
    fn manifest(&mut self, m: &crate::card::faces::ManifestSpec, item: &StackItem, answer: Option<Action>) -> Result<NodeResult, EngineError> {
        use crate::card::faces::ManifestFrom;
        let src = item.source;
        let players = match &m.player {
            Some(w) => self.who_players(w, item),
            None => vec![item.controller],
        };
        let n = self.eval_amount(&m.amount, src, item.controller, item.x, &item.ctx).max(0) as usize;
        let mut answer = answer;
        // 从手上选的：一位一位问（`progress` 记到第几位）
        while self.progress < players.len() {
            let p = players[self.progress];
            let cards: Vec<ObjectId> = match &m.from {
                ManifestFrom::Top => self.player(p).library.iter().rev().take(n).copied().collect(),
                ManifestFrom::TopOf(w) => self.who_players(w, item).into_iter().filter_map(|q| self.player(q).library.last().copied()).take(1).collect(),
                ManifestFrom::Cards(w) => {
                    let objs: Vec<ObjectId> = self.who_objects(w, item).into_iter().filter(|&c| !matches!(self.obj(c).zone, Zone::Battlefield | Zone::Gone | Zone::Stack)).collect();
                    if !objs.is_empty() {
                        objs
                    } else {
                        // 兼容脚本把 Defined$ 写成牌手（如 TriggeredTarget）的写法：改取该牌手牌库顶 N 张
                        self.who_players(w, item).into_iter().flat_map(|q| self.player(q).library.iter().rev().take(n).copied().collect::<Vec<_>>()).collect()
                    }
                }
                ManifestFrom::Choose { valid, zone } => {
                    let pool: Vec<ObjectId> = match zone {
                        Zone::Hand => self.player(p).hand.clone(),
                        _ => vec![],
                    };
                    let options: Vec<ObjectId> = pool.into_iter().filter(|&c| self.card_matches(valid, c, src, p)).collect();
                    let k = n.min(options.len());
                    match answer.take() {
                        Some(Action::PickCards { cards }) => {
                            if cards.len() != k || cards.iter().any(|c| !options.contains(c)) {
                                return Err(EngineError::Illegal("选的牌不合要求".into()));
                            }
                            cards
                        }
                        Some(a) => return Err(EngineError::Illegal(format!("要选显化哪几张，不能 {a:?}"))),
                        None if k == options.len() => options,
                        None => return Ok(NodeResult::Need(Decision::PickCards { player: p, source: Some(src), purpose: Purpose::ChooseCard, options, min: k, max: k })),
                    }
                }
            };
            for c in cards {
                // 牌库顶的一张张拿：前一张进场触发的替代可能动过牌库
                if let Some(new) = self.move_object(c, Zone::Battlefield, MoveOpts { controller: Some(p), tapped: m.tapped, face: EnterAs::FaceDown, ..MoveOpts::default() }) {
                    if self.obj(new).form.face_down {
                        self.obj_mut(new).form.manifested = true;
                        if m.cloak {
                            self.set_face(new, face_down_ward_def());
                        }
                        if m.remember {
                            self.remember(src, [Target::Object(new)]);
                        }
                    }
                }
            }
            self.progress += 1;
        }
        Ok(NodeResult::Done)
    }

    /// 打开房间的一扇门：换成开着这些门的样子，发事件（「这扇门开了」「门全开了」据此触发）。
    pub(crate) fn unlock_door(&mut self, id: ObjectId, door: usize) {
        let o = self.obj(id);
        if door > 1 || o.form.unlocked[door] {
            return;
        }
        let mut unlocked = o.form.unlocked;
        unlocked[door] = true;
        if !self.set_doors(id, unlocked) {
            return;
        }
        self.emit(Event::DoorUnlocked { card: id, door, fully: unlocked == [true, true] });
    }

    /// 这个永久物此刻是哪张房间：实体牌是房间，或成了房间的复制品（变幻林地变成坟场里的房间）。
    /// 返回门都锁着时的那份定义（两扇门在 `faces` 里）；不是房间为 None。
    pub fn room_base(&self, id: ObjectId) -> Option<Arc<CardDef>> {
        let o = self.obj(id);
        if o.form.face_down {
            return None;
        }
        // 复制品照时间戳最新的那份复制效果算（第 1 层）：复制的不是房间，它此刻就不是房间
        if let Some(c) = self.fx.copies.iter().filter(|c| c.target == id).max_by_key(|c| c.timestamp) {
            return c.room.clone();
        }
        is_room(&o.card).then(|| o.card.clone())
    }

    /// 把房间的门设成这样（开门、锁门都走这里）：换成只带开着的门的定义。复制品连复制效果那一份一起换，
    /// 不然下一次刷新第 1 层又盖回门都锁着的样子。不是房间返回 false。
    pub(crate) fn set_doors(&mut self, id: ObjectId, unlocked: [bool; 2]) -> bool {
        let Some(room) = self.room_base(id) else { return false };
        let def = room_def(&room, unlocked);
        if let Some(c) = self.fx.copies.iter_mut().filter(|c| c.target == id).max_by_key(|c| c.timestamp) {
            c.def = def.clone();
        }
        self.set_face(id, def);
        self.obj_mut(id).form.unlocked = unlocked;
        self.refresh();
        true
    }

    /// 一个对象后来换区成了哪个对象（一路跟到现在的编号）。
    fn current_of(&self, mut id: ObjectId) -> ObjectId {
        while let Some(n) = self.obj(id).moved_to {
            id = n;
        }
        id
    }

    /// 攻城战被击败：放逐，然后可以不付费施放转化后的那一面（310.11b）。
    /// 施放走通用的免费施放窗口（指定背面）：几个目标位、分配指示物、模式这些都照常施放那样选；让过就留在放逐区。
    fn siege_defeated(&mut self, item: &StackItem, _answer: Option<Action>) -> Result<NodeResult, EngineError> {
        let you = item.controller;
        if self.is_on_battlefield(item.source) {
            self.move_object(item.source, Zone::Exile, MoveOpts::default());
        }
        let card = self.current_of(item.source);
        if self.obj(card).zone != Zone::Exile || self.back_of(card).is_none() {
            return Ok(NodeResult::Done);
        }
        self.open_cast_window(crate::keywords::CastWindow { player: you, card, alt: crate::decision::AltCast::Free, decline_to: None, face: Some(0) });
        Ok(NodeResult::Done)
    }

    /// 转化（701.28）：同一个对象翻到另一面。不是双面牌的不理会（701.28c）；模态双面牌也能转化（Layout::transforms）。
    pub(crate) fn transform(&mut self, id: ObjectId) {
        if !self.is_on_battlefield(id) || self.obj(id).form.face_down || !self.obj(id).card.layout.transforms() || self.stx_cant_transform(id) {
            return;
        }
        let Some(back) = self.back_of(id) else { return };
        let next = if self.shows_back(id) { self.obj(id).card.clone() } else { back };
        self.set_face(id, next);
        let ts = self.next_timestamp();
        self.obj_mut(id).form.transformed_at = ts;
        self.refresh();
        // 「转化成此面时……」（crate::replacement::events）
        self.trx_transform_updates(id);
        self.emit(Event::Transformed { card: id });
    }

    /// 翻成面朝上（708.8）：不算进场，不触发进场异能。
    pub(crate) fn turn_face_up(&mut self, id: ObjectId) {
        if !self.is_on_battlefield(id) || !self.obj(id).form.face_down || self.trx_face_up_prevented(id) {
            return;
        }
        // 显化的瞬间、法术牌：亮出来给大家看，仍面朝下（701.40e）
        let o = self.obj(id);
        if o.form.manifested && (o.card.types.has(CardType::Instant) || o.card.types.has(CardType::Sorcery)) {
            let player = o.controller;
            self.emit(Event::Revealed { player, cards: vec![id] });
            return;
        }
        let card = self.obj(id).card.clone();
        self.set_face(id, card);
        let o = self.obj_mut(id);
        o.form.face_down = false;
        o.form.manifested = false;
        self.refresh();
        // 「翻成面朝上时……」的替代（crate::triggers::params）
        self.trx_face_up_updates(id);
        self.emit(Event::TurnedFaceUp { card: id });
    }

    /// 有重配的武具被任何效果结附到生物上：和重配一样变成不是生物（301.5c 的例外、702.151b），
    /// 否则状态动作会当「武具是生物」把它摘下来（704.5p）。重配异能自己结附的已经变过了。
    pub(crate) fn reconfigure_on_attach(&mut self, id: ObjectId, to: ObjectId) {
        let o = self.obj(id);
        if o.form.reconfigured || o.form.face_down || o.card.extra.reconfigure.is_none() || o.attached_to != Some(to) || !self.is_on_battlefield(id) || !self.is_on_battlefield(to) {
            return;
        }
        if !self.chars(id).types.has_subtype("Equipment") || !self.is_creature(to) {
            return;
        }
        let def = reconfigured_def(&self.obj(id).card);
        self.set_face(id, def);
        self.obj_mut(id).form.reconfigured = true;
    }

    fn end_reconfigure(&mut self, id: ObjectId) {
        if self.obj(id).form.reconfigured {
            let card = self.obj(id).card.clone();
            self.set_face(id, card);
            self.obj_mut(id).form.reconfigured = false;
        }
    }

    // ---------- 触发 ----------

    pub(crate) fn form_trigger_matches(&self, f: &FormTrigger, ev: &Event, src: ObjectId, you: PlayerId) -> Vec<TriggerCtx> {
        let one = |card: ObjectId| vec![TriggerCtx { card: Some(card), ..TriggerCtx::default() }];
        let fits = |v: &Option<ValidExpr>, card: ObjectId| v.as_ref().map_or(true, |v| self.card_matches(v, card, src, you));
        match (f, ev) {
            (FormTrigger::TurnFaceUp { valid }, Event::TurnedFaceUp { card }) if fits(valid, *card) => one(*card),
            (FormTrigger::Transformed { valid }, Event::Transformed { card }) if fits(valid, *card) => one(*card),
            (FormTrigger::ClassLevelGained { level }, Event::ClassLevelGained { card, level: l }) if *card == src && level == l => one(*card),
            (FormTrigger::UnlockDoor { door }, Event::DoorUnlocked { card, door: d, .. }) if *card == src && *door == Some(*d) => one(*card),
            (FormTrigger::FullyUnlock { valid }, Event::DoorUnlocked { card, fully: true, .. }) if self.obj(*card).controller == you && fits(valid, *card) => one(*card),
            (FormTrigger::Werewolf { steps, untransform }, Event::StepBegan { step, active, .. }) if steps.contains(step) => {
                let last = &self.day_night.last_turn;
                let ok = if *untransform { last.iter().any(|&n| n >= 2) } else { last.iter().all(|&n| n == 0) };
                if ok && self.turn > 1 {
                    vec![TriggerCtx { player: Some(*active), ..TriggerCtx::default() }]
                } else {
                    vec![]
                }
            }
            _ => vec![],
        }
    }

    /// 规则本身带出的触发：章节异能（714.2b）。顺便数咒语定昼夜（726.3a）。
    pub(crate) fn form_triggers(&mut self, ev: &Event) -> Vec<PendingTrigger> {
        let mut out = Vec::new();
        match ev {
            Event::CountersAdded { card, kind, amount } if *kind == lore() && self.is_on_battlefield(*card) => {
                let o = self.obj(*card);
                // 刚进场的这张层还没重算：按它在战场上会不会失去异能看（血月下进场的克撒传奇，305.7）
                if !self.has_chapter_abilities(*card) {
                    return out;
                }
                let after = o.counters.get(kind).copied().unwrap_or(0);
                let before = after - amount;
                let last = o.def.extra.chapters.len() as i32;
                for (i, ab) in o.def.extra.chapters.iter().enumerate() {
                    let ch = i as i32 + 1;
                    if before < ch && ch <= after {
                        out.push(PendingTrigger { source: *card, controller: o.controller, ability: Arc::new(ab.clone()), optional: false, ctx: TriggerCtx::default() });
                    }
                }
                // 「萨加的最后一章触发时」（crate::triggers::modes 的 AbilityTriggered）
                if before < last && last <= after {
                    self.trx.batch.triggered.push((*card, "LastChapter".to_string(), None, false));
                }
            }
            // 攻城战最后一个防御指示物被移走时：放逐它，然后可以不付费施放它转化后的那一面（310.11b）
            Event::CountersRemoved { card, kind, .. } if *kind == defense() && self.is_on_battlefield(*card) => {
                let o = self.obj(*card);
                if o.counters.get(kind).copied().unwrap_or(0) == 0 && self.chars(*card).types.has_subtype("Siege") {
                    out.push(PendingTrigger { source: *card, controller: o.controller, ability: Arc::new(single(FormEffect::SiegeDefeated)), optional: false, ctx: TriggerCtx::default() });
                }
            }
            Event::SpellCast { player, .. } => {
                let dn = &mut self.day_night;
                if dn.this_turn.len() <= player.index() {
                    dn.this_turn.resize(player.index() + 1, 0);
                }
                dn.this_turn[player.index()] += 1;
                if *player == self.active {
                    dn.spells_this_turn += 1;
                }
            }
            _ => {}
        }
        out
    }

    /// 这个萨加此刻有没有章节异能（714.2d）：失去了异能（血月、谦卑类）就没有；刚进场、层还没重算的按将有的特征值看。
    pub(crate) fn has_chapter_abilities(&self, id: ObjectId) -> bool {
        let c = self.chars(id);
        !self.obj(id).def.extra.chapters.is_empty() && c.types.has_subtype("Saga") && !c.abilities_removed && !self.entry_lost_now(id)
    }

    // ---------- 回合动作与状态动作 ----------

    /// 换回合：各人施放了几个咒语的账结到「上一回合」，返回上一回合主动牌手施放了几个。
    pub(crate) fn roll_day_night_counts(&mut self) -> u32 {
        self.day_night.last_turn = std::mem::take(&mut self.day_night.this_turn);
        std::mem::take(&mut self.day_night.spells_this_turn)
    }

    /// 步骤开始时这一块的回合动作：重置步骤定昼夜（726.3a），行动前主阶段给章节加传说指示物（714.3b）。
    pub(crate) fn form_step_actions(&mut self, step: crate::state::Step) {
        match step {
            crate::state::Step::Untap => {
                let spells = self.roll_day_night_counts();
                match self.day_night.day {
                    Some(true) if spells == 0 && self.turn > 1 => self.set_day(false),
                    Some(false) if spells >= 2 => self.set_day(true),
                    _ => {}
                }
            }
            crate::state::Step::Main1 => {
                // 双头巨人共用回合：队友的行动前主阶段也是这一个（810.6）
                for id in self.turn_team().into_iter().flat_map(|p| self.permanents_of(p)).collect::<Vec<_>>() {
                    if self.has_chapter_abilities(id) {
                        self.add_counters(id, lore(), 1);
                    }
                }
            }
            _ => {}
        }
    }

    /// 变成昼或夜：昼出的在入夜时、夜出的在天亮时转化（702.145d、702.145g）。
    pub(crate) fn set_day(&mut self, day: bool) {
        // 「不能变成夜晚」（crate::statics）
        if self.stx_cant_become_time(!day) {
            return;
        }
        let before = self.day_night.day;
        self.day_night.day = Some(day);
        // 昼夜交替才算（第一次变成昼不算，726.2）
        if before.is_some_and(|b| b != day) {
            self.emit(Event::DayNightChanged { day });
        }
        for id in self.battlefield.clone() {
            let o = self.obj(id);
            let flip = if day { o.def.extra.nightbound } else { o.def.extra.daybound };
            if flip && !o.form.face_down && o.card.layout == Layout::Transform && !self.stx_cant_transform(id) {
                let back = self.back_of(id);
                let next = if self.shows_back(id) { Some(self.obj(id).card.clone()) } else { back };
                if let Some(n) = next {
                    self.set_face(id, n);
                    self.emit(Event::Transformed { card: id });
                }
            }
        }
        self.refresh();
    }

    /// 这一块的状态动作，做了什么返回 true。
    pub(crate) fn form_state_actions(&mut self) -> bool {
        let mut acted = false;
        // 726.2：还没有昼夜时，场上出现昼出的就成了昼、出现夜出的就成了夜
        if self.day_night.day.is_none() {
            if self.battlefield.iter().any(|&id| self.obj(id).def.extra.daybound) {
                self.day_night.day = Some(true);
            } else if self.battlefield.iter().any(|&id| self.obj(id).def.extra.nightbound) {
                self.set_day(false);
                acted = true;
            }
        }
        let mut to_graveyard = Vec::new();
        let mut sacrifice = Vec::new();
        for &id in &self.battlefield {
            let o = self.obj(id);
            let c = self.chars(id);
            // 704.5i 忠诚为 0 的鹏洛客、704.5v 防御为 0 的战役
            if c.is(CardType::Planeswalker) && o.counters.get(&CounterKind::loyalty()).copied().unwrap_or(0) <= 0 && !self.stx_ignores_zero_loyalty(id) {
                to_graveyard.push(id);
            }
            if c.is(CardType::Battle) && o.counters.get(&defense()).copied().unwrap_or(0) <= 0 && !self.has_pending_ability_from(id) {
                to_graveyard.push(id);
            }
            // 714.4：传说指示物够了最后一章、章节异能也都离开了堆叠；没有章节异能的萨加不牺牲（714.2d，血月下的克撒传奇）
            let chapters = o.def.extra.chapters.len() as i32;
            if chapters > 0 && c.types.has_subtype("Saga") && !c.abilities_removed && o.counters.get(&lore()).copied().unwrap_or(0) >= chapters && !self.has_pending_ability_from(id) {
                sacrifice.push(id);
            }
        }
        // 神授的灵气没结附在合法的生物上，就变回生物（702.103f）；重组的装备没结附就变回生物（702.151b）
        let mut revert = Vec::new();
        for &id in &self.battlefield {
            let o = self.obj(id);
            let attached_ok = o.attached_to.is_some_and(|t| self.is_on_battlefield(t) && self.is_creature(t));
            if (o.form.bestowed || o.form.reconfigured) && !attached_ok {
                revert.push(id);
            }
        }
        for id in revert {
            let card = self.obj(id).card.clone();
            self.set_face(id, card);
            let o = self.obj_mut(id);
            o.form.bestowed = false;
            o.form.reconfigured = false;
            o.attached_to = None;
            acted = true;
        }
        for id in to_graveyard {
            if self.is_on_battlefield(id) {
                self.move_object(id, Zone::Graveyard, MoveOpts::default());
                acted = true;
            }
        }
        for id in sacrifice {
            self.sacrifice(id);
            acted = true;
        }
        acted
    }

    fn has_pending_ability_from(&self, id: ObjectId) -> bool {
        self.stack.iter().any(|s| s.source == id && !s.is_spell())
            || self.pending_triggers.iter().any(|t| t.source == id)
            || self.placing.as_ref().is_some_and(|p| p.trigger.source == id)
            || self.resolving.as_ref().is_some_and(|r| r.item.source == id && !r.item.is_spell())
    }

    /// 伤害打在鹏洛客上扣忠诚、打在战役上扣防御（120.3c、120.3h）。
    pub(crate) fn damage_to_form(&mut self, id: ObjectId, amount: i32) {
        let c = self.chars(id);
        if c.is(CardType::Planeswalker) {
            // 「伤害将移去全部忠诚指示物时，改为留下一个」（crate::replacement::midway）
            let n = self.midway_damage_counters(id, &CounterKind::loyalty(), amount);
            self.remove_counters(id, CounterKind::loyalty(), n);
        }
        if self.chars(id).is(CardType::Battle) {
            self.remove_counters(id, defense(), amount);
        }
    }

    /// 换区事件里显示的牌名：面朝下进场的不报名字（708.5）。
    pub(crate) fn visible_name(&self, old: ObjectId, new: ObjectId) -> String {
        if self.obj(new).form.face_down || self.obj(old).form.face_down && self.obj(new).zone == Zone::Stack {
            String::new()
        } else {
            self.obj(old).def.name.clone()
        }
    }

    // ---------- 进攻鹏洛客与战役 ----------

    /// 主动牌手能攻击的：对手、对手操控的鹏洛客、守护者不是自己的战役（506.3、508.1b）。
    pub fn attack_defenders(&self, attacker: PlayerId) -> Vec<Target> {
        let mut out: Vec<Target> = self.opponents(attacker).into_iter().map(Target::Player).collect();
        for &id in &self.battlefield {
            let o = self.obj(id);
            let c = self.chars(id);
            let pw = c.is(CardType::Planeswalker) && self.is_opponent(attacker, o.controller);
            let battle = c.is(CardType::Battle) && o.form.protector.is_some_and(|p| self.is_opponent(attacker, p) && !self.player(p).lost);
            if pw || battle {
                out.push(Target::Object(id));
            }
        }
        out
    }

    /// 被攻击的那一方是哪位牌手：鹏洛客算它的操控者，战役算它的守护者（506.2）。
    pub fn defending_player(&self, t: Target) -> PlayerId {
        match t {
            Target::Player(p) => p,
            Target::Object(id) => {
                let o = self.obj(id);
                if self.chars(id).is(CardType::Battle) {
                    o.form.protector.unwrap_or(o.controller)
                } else {
                    o.controller
                }
            }
        }
    }

    pub fn is_face_down(&self, id: ObjectId) -> bool {
        self.obj(id).form.face_down
    }
}

fn lore() -> CounterKind {
    CounterKind::Named("LORE".into())
}

fn defense() -> CounterKind {
    CounterKind::Named("DEFENSE".into())
}

/// 正在考虑、还没放上堆叠的那次施放。
#[derive(Clone, Debug)]
pub(crate) enum CastTry {
    /// 只问「有没有可能」（列哪些牌能施放）：看目标、X、付没付附加费用的要求都先当成能满足。
    Listing,
    /// 选法已经定了：照选的判。
    With { targets: Vec<Vec<crate::Target>>, paid: u16, x: u32 },
}

thread_local! {
    static CASTING_TRY: std::cell::RefCell<Option<(ObjectId, CastTry)>> = const { std::cell::RefCell::new(None) };
}

/// 这张牌正在考虑的那次施放；已经在堆叠上的、没在施放的都是 None。
pub(crate) fn casting_try(id: ObjectId) -> Option<CastTry> {
    CASTING_TRY.with(|c| c.borrow().as_ref().filter(|(c, _)| *c == id).map(|(_, t)| t.clone()))
}

/// 「按这种选法施放这张牌」的作用域，离开时还原。
pub(crate) struct CastingTry(Option<(ObjectId, CastTry)>);

impl CastingTry {
    pub(crate) fn enter(card: ObjectId, how: CastTry) -> CastingTry {
        CastingTry(CASTING_TRY.with(|c| c.replace(Some((card, how)))))
    }

    /// 选法还没定的先按「有可能」看；已经在按某种选法校验的不动。
    pub(crate) fn listing(card: ObjectId) -> Option<CastingTry> {
        casting_try(card).is_none().then(|| CastingTry::enter(card, CastTry::Listing))
    }
}

impl Drop for CastingTry {
    fn drop(&mut self) {
        CASTING_TRY.with(|c| *c.borrow_mut() = self.0.take());
    }
}

thread_local! {
    static CASTING_X: std::cell::Cell<Option<(ObjectId, u32)>> = const { std::cell::Cell::new(None) };
}

/// 正在按这个 X 校验施放的那张牌（还在手里、牌库顶……）：它的法术力值按 X 算，和放上堆叠后一样（601.2b 之后、ValidAfterStack$）。
pub(crate) fn casting_x(id: ObjectId) -> Option<u32> {
    CASTING_X.with(|c| c.get()).filter(|(c, _)| *c == id).map(|(_, x)| x)
}

/// 「按这个 X 施放这张牌」的作用域，离开时还原。
pub(crate) struct CastingX(Option<(ObjectId, u32)>);

impl CastingX {
    pub(crate) fn enter(card: ObjectId, x: u32) -> CastingX {
        CastingX(CASTING_X.with(|c| c.replace(Some((card, x)))))
    }
}

impl Drop for CastingX {
    fn drop(&mut self) {
        CASTING_X.with(|c| c.set(self.0));
    }
}
