//! 关键字给的起动式异能与特殊动作：类别循环、发掘、忍术、预示、谋划、延缓。

use crate::card::ability::{Node, TargetSlot};
use crate::card::keyword::additions::KwEffect;
use crate::card::filter::valid::ValidExpr;
use crate::card::{Ability, Activated, Amount, CardType, Cost, CostPart, Effect, Keyword};
use crate::ids::{ObjectId, PlayerId};
use crate::state::{Game, Zone};

fn act(cost: Cost, nodes: Vec<Effect>, zone: Zone, sorcery_speed: bool) -> Activated {
    Activated {
        cost,
        ability: Ability { slots: Vec::<TargetSlot>::new(), nodes: nodes.into_iter().map(|effect| Node { effect, condition: None, optional: false }).collect(), modes: None },
        sorcery_speed,
        zone,
        once_per_turn: false,
    }
}

impl Game {
    /// 关键字给的起动式异能（排在卡面的、装备、循环之后）。
    pub(crate) fn keyword_activated(&self, source: ObjectId) -> Vec<Activated> {
        let c = self.chars(source);
        let instant_speed = c.is(CardType::Instant) || c.has(&Keyword::Flash);
        let mut out = Vec::new();
        for k in &c.keywords {
            match k {
                Keyword::TypeCycling(valid, cost) => {
                    let mut cost = cost.clone();
                    cost.parts.push(CostPart::DiscardSelf);
                    let search = Effect::Search { from: Zone::Library, valid: valid.clone(), count: Amount::Fixed(1), to: Zone::Hand, tapped: false, reveal: true };
                    out.push(act(cost, vec![Effect::Keyword(KwEffect::Cycling), search], Zone::Hand, false));
                }
                Keyword::EquipTo(cost, valid) => {
                    let mut v = valid.clone();
                    // 只能装备你操控的、别的生物（702.6a）
                    for a in &mut v.alts {
                        a.props.push(crate::card::filter::valid::Prop::YouCtrl);
                        a.props.push(crate::card::filter::valid::Prop::Other);
                    }
                    out.push(Activated {
                        cost: cost.clone(),
                        ability: Ability {
                            slots: vec![TargetSlot { valid: v, zone: Zone::Battlefield, min: 1, max: 1, count: None }],
                            nodes: vec![Node { effect: Effect::Attach { who: crate::card::Who::Slot(0) }, condition: None, optional: false }],
                            modes: None,
                        },
                        sorcery_speed: true,
                        zone: Zone::Battlefield,
                        once_per_turn: false,
                    });
                }
                Keyword::Unearth(cost) => {
                    out.push(act(cost.clone(), vec![Effect::Keyword(KwEffect::Unearth)], Zone::Graveyard, true));
                    // 「你可以改付……来起动发掘」（Highway Reaver）：来源的操控者是这张牌的拥有者才算
                    let owner = self.obj(source).owner;
                    for (s, st) in self.stx_statics() {
                        if let crate::card::statics::restrictions::StxStatic::FreeUnearth { cost: alt } = st {
                            if self.obj(s).controller == owner {
                                out.push(act(alt, vec![Effect::Keyword(KwEffect::Unearth)], Zone::Graveyard, true));
                            }
                        }
                    }
                }
                Keyword::Ninjutsu(cost) | Keyword::CommanderNinjutsu(cost) => {
                    let mut cost = cost.clone();
                    cost.parts.push(CostPart::Return { n: 1, valid: ValidExpr::parse("Creature.attacking+unblocked").expect("固定写法") });
                    // 指挥官忍术（702.49d）：命令区里也能起动
                    if matches!(k, Keyword::CommanderNinjutsu(_)) {
                        out.push(act(cost.clone(), vec![Effect::Keyword(KwEffect::Ninjutsu)], Zone::Command, false));
                    }
                    out.push(act(cost, vec![Effect::Keyword(KwEffect::Ninjutsu)], Zone::Hand, false));
                }
                Keyword::Foretell(_) => out.push(act(Cost::parse("2").expect("固定写法"), vec![Effect::Keyword(KwEffect::Foretell)], Zone::Hand, false)),
                Keyword::AuraSwap(cost) => out.push(act(cost.clone(), vec![Effect::Keyword(KwEffect::AuraSwap)], Zone::Battlefield, false)),
                Keyword::Plot(cost) => out.push(act(cost.clone(), vec![Effect::Keyword(KwEffect::Plot)], Zone::Hand, true)),
                Keyword::Suspend(n, cost) => out.push(act(cost.clone(), vec![Effect::Keyword(KwEffect::Suspend(*n))], Zone::Hand, !instant_speed)),
                _ => {}
            }
        }
        // 从牌库顶谋划（crate::statics）
        if let Some(cost) = self.stx_library_plot_cost(source) {
            out.push(act(cost, vec![Effect::Keyword(KwEffect::Plot)], Zone::Library, true));
        }
        // 展示过的行侣：付 {3} 拿到手上（crate::keywords::companion）
        if self.is_waiting_companion(source) {
            out.push(act(Cost::parse("3").expect("固定写法"), vec![Effect::Keyword(KwEffect::Companion)], Zone::Command, true));
        }
        // 面朝上的时空：掷时空骰（crate::seat::planechase），这回合第 N 次掷付 {N-1}，只在主动牌手的主阶段、堆叠为空时
        if self.is_planechase() && self.obj(source).zone == Zone::Command && crate::seat::planechase::is_plane(&self.obj(source).def) && self.is_turn_of(self.obj(source).controller) {
            let n = self.planar_rolls_this_turn();
            let cost = if n == 0 { Cost::default() } else { Cost::parse(&n.to_string()).expect("固定写法") };
            out.push(act(cost, vec![Effect::Keyword(KwEffect::PlanarDie)], Zone::Command, true));
        }
        // 暗着的身份牌：付亮出费用翻开（crate::seat::identity），瞬间时机、拥有者起动
        if let Some(cost) = self.veiled_identity_cost(source) {
            out.push(act(cost, vec![Effect::Keyword(KwEffect::Unveil)], Zone::Command, false));
        }
        out.extend(self.kw_more_activated(source));
        out
    }

    /// 起动时机上关键字自带的限制：预示只能在你的回合；忍术要有未受阻挡的进攻生物（由费用保证）。
    pub(crate) fn keyword_timing_ok(&self, player: PlayerId, ab: &Ability) -> bool {
        match ab.nodes.first().map(|n| &n.effect) {
            // 预示只在你的回合，除非有「在任何牌手的回合预示」
            Some(Effect::Keyword(KwEffect::Foretell)) => self.is_turn_of(player) || self.player_keywords(player).contains(&Keyword::ForetellAnyTurn),
            // 卧底的身份牌：有别人攻击过主公、或有非主公的身份亮出过才行
            Some(Effect::Keyword(KwEffect::Unveil)) => self.unveil_timing_ok(player),
            _ => true,
        }
    }
}
