//! 给某一位牌手看的局面。看不到的东西在这里就不存在：别人的手牌只有张数，牌库只有张数；
//! 看过的（被亮出、被摆出来挑过的）按知识模型（knowledge 模块）另列。

use serde::Serialize;

use crate::card::{CounterKind, Keyword};
use crate::decision::{Action, Decision};
use crate::ids::{ObjectId, PlayerId};
use crate::state::{Game, Step, Target};

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CardView {
    pub id: ObjectId,
    pub name: String,
    pub owner: PlayerId,
    pub controller: PlayerId,
    pub tapped: bool,
    pub damage: i32,
    pub power: Option<i32>,
    pub toughness: Option<i32>,
    pub keywords: Vec<Keyword>,
    pub counters: Vec<(CounterKind, i32)>,
    pub attached_to: Option<ObjectId>,
    pub token: bool,
    /// 面朝下（708）：名字、类别等都是面朝下的样子
    pub face_down: bool,
    /// 面朝下的牌它的操控者可以看（708.5）；别人的视图里没有这一项
    #[serde(skip_serializing_if = "Option::is_none")]
    pub real_name: Option<String>,
    /// 多面牌背面朝上（转化后、模态双面牌的背面、已翻转）
    pub back_face: bool,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SeatView {
    pub id: PlayerId,
    pub life: i32,
    pub lost: bool,
    pub hand_count: usize,
    pub library_count: usize,
    /// 只有看的人自己的手牌才有内容。
    pub hand: Option<Vec<CardView>>,
    /// 看不到整手时，他知道的那几张（被亮出过、看过）
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub known_hand: Vec<CardView>,
    /// 他知道的牌库里的牌，带从顶往下数的位置（0＝顶）
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub known_library: Vec<(usize, CardView)>,
    pub graveyard: Vec<CardView>,
    pub exile: Vec<CardView>,
    pub mana_pool: [u32; 6],
    /// 看的人可以看这位牌手的牌库顶时（「展示着牌库顶」「你可以随时检视」）才有
    #[serde(skip_serializing_if = "Option::is_none")]
    pub library_top: Option<CardView>,
    /// 命令区里他的牌（指挥官、先锋化身、地城），公开信息
    pub command: Vec<CardView>,
    /// 主动权、速度、魔戒、地城、指挥官伤害与税
    pub markers: crate::seat::SeatMarkers,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StackView {
    /// 咒语是那张牌；异能是它的来源
    pub source: CardView,
    pub is_spell: bool,
    pub controller: PlayerId,
    pub targets: Vec<Vec<Target>>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GameView {
    pub viewer: PlayerId,
    pub turn: u32,
    pub step: Step,
    pub active: PlayerId,
    pub seats: Vec<SeatView>,
    pub battlefield: Vec<CardView>,
    pub stack: Vec<StackView>,
    pub pending: Decision,
    /// 看的人此刻能做的动作（不是他在决定就为空）。
    pub legal_actions: Vec<Action>,
}

impl Game {
    pub fn card_view(&self, id: ObjectId) -> CardView {
        let o = self.obj(id);
        let c = self.chars(id);
        CardView {
            id,
            name: c.name.clone(),
            owner: o.owner,
            controller: o.controller,
            tapped: o.tapped,
            damage: o.damage,
            power: c.power,
            toughness: c.toughness,
            keywords: c.keywords.clone(),
            counters: o.counters.iter().map(|(k, n)| (k.clone(), *n)).collect(),
            attached_to: o.attached_to,
            token: o.token,
            face_down: o.form.face_down,
            real_name: None,
            back_face: self.shows_back(id),
        }
    }

    /// 给某位牌手看的一张牌：面朝下的只有它的操控者看得到真名（708.5）。
    pub fn card_view_for(&self, id: ObjectId, viewer: PlayerId) -> CardView {
        let mut v = self.card_view(id);
        let o = self.obj(id);
        if o.form.face_down && (self.knows(viewer, id) || self.stx_may_look(id, viewer)) {
            v.real_name = Some(o.card.name.clone());
        }
        v
    }

    /// 放逐区的一张牌：预示的牌面朝下，只有它的主人看得到是什么（702.143a）。
    pub fn exile_card_view(&self, id: ObjectId, viewer: PlayerId) -> CardView {
        let o = self.obj(id);
        let mut v = self.card_view(id);
        let tail_hidden = self.tail_exile_hidden(id, viewer);
        if o.ext.foretold_turn.is_some() || tail_hidden.is_some() {
            v.face_down = true;
            if o.owner == viewer && tail_hidden.is_none() || tail_hidden == Some(true) || self.knows(viewer, id) || self.stx_may_look(id, viewer) {
                v.real_name = Some(v.name.clone());
            }
            v.name = String::new();
            v.power = None;
            v.toughness = None;
            v.keywords.clear();
        }
        v
    }

    pub fn view_for(&self, viewer: PlayerId) -> GameView {
        let seats = self
            .players
            .iter()
            .map(|p| SeatView {
                id: p.id,
                life: p.life,
                lost: p.lost,
                hand_count: p.hand.len(),
                library_count: p.library.len(),
                // 操控着他的回合的人也看得到他的手牌
                hand: (p.id == viewer || self.controls_player(viewer, p.id) || self.stx_hand_visible(p.id, viewer)).then(|| p.hand.iter().map(|&c| self.card_view(c)).collect()),
                known_hand: if p.id == viewer || self.controls_player(viewer, p.id) || self.stx_hand_visible(p.id, viewer) {
                    vec![]
                } else {
                    self.known_hand(viewer, p.id).into_iter().map(|c| self.card_view(c)).collect()
                },
                known_library: self.known_library(viewer, p.id).into_iter().map(|(i, c)| (i, self.card_view(c))).collect(),
                graveyard: p.graveyard.iter().map(|&c| self.card_view(c)).collect(),
                exile: p.exile.iter().map(|&c| self.exile_card_view(c, viewer)).collect(),
                mana_pool: p.pool.counts(),
                library_top: p.library.last().copied().filter(|_| self.may_look_at_top(p.id, viewer)).map(|c| self.card_view(c)),
                command: self.command_cards_of(p.id).into_iter().map(|c| self.card_view(c)).collect(),
                markers: self.seat_markers(p.id),
            })
            .collect();
        GameView {
            viewer,
            turn: self.turn,
            step: self.step,
            active: self.active,
            seats,
            battlefield: self.battlefield.iter().map(|&c| self.card_view_for(c, viewer)).collect(),
            stack: self
                .stack
                .iter()
                .map(|s| StackView { source: self.card_view_for(s.source, viewer), is_spell: s.is_spell(), controller: s.controller, targets: s.targets.clone() })
                .collect(),
            pending: self.pending_for(viewer),
            legal_actions: self.legal_actions(viewer),
        }
    }
}

/// 界面要显示的几样桌面状态（君王、手牌上限、下地次数），引擎内部字段不外露，这里给只读口。
impl Game {
    /// 现在的君王
    pub fn monarch(&self) -> Option<PlayerId> {
        self.fx.monarch
    }

    /// 手牌上限；None＝没有上限
    pub fn hand_size_limit(&self, p: PlayerId) -> Option<usize> {
        self.max_hand_size(p)
    }

    /// 本回合可以下几块地；u32::MAX＝不限
    pub fn land_plays_limit(&self, p: PlayerId) -> u32 {
        self.land_plays_allowed(p)
    }
}

impl Game {
    /// 本回合一共施放过几个咒语（风暴计数）
    pub fn spells_cast_this_turn(&self) -> u32 {
        self.kw.spells_cast.values().sum()
    }

    /// 这位牌手本回合抓了几张
    pub fn cards_drawn_this_turn(&self, p: PlayerId) -> u32 {
        self.kw.draws.get(&p).copied().unwrap_or(0)
    }
}

impl Game {
    /// 堆叠项上按局面算出来的量（X、「等于你的生命」之类）：界面在堆叠栏标「3 点伤害」「+2 生命」。
    /// 写死的数不标（牌文里就有）；和 Java 的 StackAmounts 同一套种类。
    pub fn stack_amounts(&self, item: &crate::state::StackItem) -> Vec<(&'static str, i32)> {
        use crate::card::ability::{Amount, Effect};
        let Some(ab) = item.ability.as_ref() else { return vec![] };
        let mut out: Vec<(&'static str, Amount)> = vec![];
        for node in &ab.nodes {
            let (kind, amount) = match &node.effect {
                Effect::Draw { amount, .. } => ("draw", amount),
                Effect::Mill { amount, .. } => ("mill", amount),
                Effect::Discard { amount, .. } => ("discard", amount),
                Effect::DealDamage { amount, .. } => ("damage", amount),
                Effect::GainLife { amount, .. } => ("gainLife", amount),
                Effect::LoseLife { amount, .. } => ("loseLife", amount),
                Effect::Token { amount, .. } => ("token", amount),
                Effect::PutCounter { amount, .. } => ("counter", amount),
                Effect::Scry { amount, .. } => ("scry", amount),
                Effect::Surveil { amount, .. } => ("surveil", amount),
                _ => continue,
            };
            if matches!(amount, Amount::Fixed(_)) {
                continue;
            }
            out.push((kind, amount.clone()));
        }
        if out.is_empty() {
            return vec![];
        }
        // 「等于目标生物的力量」这类要看这一项的目标：在副本上把它当成正在结算的那一项来算，原局面不动
        let mut probe = self.clone();
        probe.resolving = Some(crate::state::Resolving { item: item.clone(), next: 0, optional_answered: false, lki_targets: None, intervening: None, gate_held: None });
        out.into_iter().map(|(k, a)| (k, probe.amount(&a, item))).filter(|(_, v)| *v > 0).collect()
    }
}
