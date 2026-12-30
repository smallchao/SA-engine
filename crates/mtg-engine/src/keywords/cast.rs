//! 施放（601）：从哪个区、用什么费用施放（法术力费用、返照、替代费用），附加费用、可选费用、增幅，
//! 以及施放窗口（疯狂、延缓、奔流……在结算中途给的「你可以施放它」）。

use std::sync::Arc;

use crate::casting::actions::enum_cap;
use crate::card::{Ability, CardType, Cost, CostPart, Keyword, StaticDef};
use crate::casting::costs::{picks_from_choices, picks_into_choices, PayOpts, Payment};
use crate::decision::{AltCast, Choices, EngineError};
use crate::events::Event;
use crate::ids::{ObjectId, PlayerId};
use crate::mana::ManaCost;
use crate::state::{Game, StackItem, Target, TriggerCtx, Zone};

fn err(s: impl Into<String>) -> EngineError {
    EngineError::Illegal(s.into())
}

/// 没有法术力费用的牌（盛开莲花、先祖幻视）只能用替代费用或「不付法术力费用」施放（118.6）：
/// 照法术力费用付的那几种办法（手里照常施放、许可从别的区照费用施放、跃迁之后）都不行。
/// 背面本来就不印法术力费用：拆解、多于表面施放背面时付的是关键字给的费用（`has_way_cost`），不算这一类。
fn unpayable_mana_cost(def: &crate::card::CardDef, way: &Choices, has_way_cost: bool) -> bool {
    def.ext.no_mana_cost && !has_way_cost && !way.face_down && !way.bestow && !way.flashback && matches!(way.alt, None | Some(AltCast::Permitted | AltCast::FromWarp))
}

fn alt_way(a: AltCast) -> Choices {
    Choices { alt: Some(a), ..Choices::default() }
}

/// 结算中途给的施放机会：这位牌手现在可以用这种方式施放这张牌（不管时机），或让过放弃。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CastWindow {
    pub player: PlayerId,
    pub card: ObjectId,
    pub alt: AltCast,
    /// 放弃施放时这张牌去哪（疯狂进坟场、奔流放牌库底……）；None 就留在原处
    pub decline_to: Option<Zone>,
    /// 施放哪一面（下标进 `faces`）：攻城战被击败后施放转化后的那一面（310.11b）；None＝正面
    pub face: Option<usize>,
}

impl CastWindow {
    /// 窗口给的施放办法：替代费用＋哪一面。
    pub(crate) fn way(&self) -> Choices {
        Choices { face: self.face, ..alt_way(self.alt) }
    }
}

/// 可选附加费用的种类。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OptKind {
    Buyback,
    Optional,
    // 关键字长尾（见 cast_more.rs）
    Entwine,
    Offspring,
    Bargain,
    Casualty,
    Gift,
    Conspire,
    Teamwork,
    FlashCost,
    Kicker2,
    /// 别的永久物给的可选费用（第 n 条可选的费用改变，crate::casting::cost_change）
    CostMod(u8),
}

/// 一次施放要付的全部费用（601.2f）。
pub(crate) struct CastCost {
    pub from: Zone,
    pub mana: ManaCost,
    pub parts: Vec<CostPart>,
    pub opts: PayOpts,
    /// 这种施放方式的法术力费用里有没有 X
    pub has_x: bool,
    /// 费用里有「挑 X 张」（`Sac<X/…>`）时，X 最多到挑得出的牌数
    pub x_picks: Option<u32>,
    /// 通用部分一共加减了几点（负数是减）
    pub delta: i32,
}

impl Game {
    pub(crate) fn sorcery_timing_now(&self, player: PlayerId) -> bool {
        self.is_turn_of(player) && self.step.is_main() && self.stack.is_empty()
    }

    /// 能施放的牌与施放办法（哪一面、返照、替代费用……）。施放窗口开着时只有那一张。
    pub(crate) fn cast_candidates(&self, player: PlayerId) -> Vec<(ObjectId, Choices)> {
        if let Some(w) = &self.kw.cast_window {
            return if w.player == player { vec![(w.card, w.way())] } else { vec![] };
        }
        let p = self.player(player);
        let mut out: Vec<(ObjectId, Choices)> = Vec::new();
        let top = p.library.last().map(|c| (*c, Zone::Library));
        // 命令区里的指挥官照手里的办法施放（903.8）
        let command: Vec<(ObjectId, Zone)> = self.command_castables(player).into_iter().map(|c| (c, Zone::Command)).collect();
        let zoned = p.hand.iter().map(|c| (*c, Zone::Hand)).chain(p.graveyard.iter().map(|c| (*c, Zone::Graveyard))).chain(p.exile.iter().map(|c| (*c, Zone::Exile))).chain(self.outside_playables(player).into_iter().map(|c| (c, Zone::Sideboard))).chain(top).chain(command).chain(self.stx_foreign_zoned(player)).chain(self.trance_zoned(player));
        for (c, zone) in zoned {
            out.extend(self.cast_ways_in(player, c, zone).into_iter().map(|w| (c, w)));
        }
        out.extend(self.prepared_casts(player));
        out.retain(|(c, w)| self.cast_way_allowed(player, *c, w) && (self.way_timing_ok(player, *c, w) || self.kw_flash_timing(*c, w, false)));
        out
    }

    /// 游戏外（备牌）里此刻有许可让这位牌手使用的牌（Wish：「本回合你可以从游戏外使用一张由你拥有的牌」）。
    /// 没有这类许可时是空的：备牌平时不在任何可用区里，不必每次都扫。
    pub(crate) fn outside_playables(&self, player: PlayerId) -> Vec<ObjectId> {
        self.player(player).sideboard.iter().copied().filter(|&c| self.may_play_outside(player, c)).collect()
    }

    /// 这张待在游戏外（备牌）的牌，此刻有没有许可让这位牌手使用：界面据此提醒「可以去备牌里挑」；不看时机与付不付得起。
    pub fn may_play_outside(&self, player: PlayerId, card: ObjectId) -> bool {
        self.obj(card).zone == Zone::Sideboard && self.stx_may_play(player, card, false).is_some()
    }

    /// 这张牌在这个区的全部施放办法（还没看谁能施放、时机、费用）。
    fn cast_ways_in(&self, player: PlayerId, c: ObjectId, zone: Zone) -> Vec<Choices> {
        // 从头就记着是谁在施放：许可、赋予的关键字都看施放者
        let _casting = crate::track::CastingGuard::enter(c, player, self.obj(c).zone);
        let mut out = self.cast_ways(player, c);
        let layout = self.obj(c).card.layout;
        let split = layout == crate::card::Layout::Split;
        let modal = layout == crate::card::Layout::Modal;
        for a in self.alt_casts_from(c, zone) {
            if matches!(a, AltCast::Permitted | AltCast::PermitCost) {
                // 分体牌没有「整张施放」，只有下面按半列的
                if !split {
                    self.permit_ways(player, c, a, None, &mut out);
                }
                continue;
            }
            if split {
                // 709.3a：逃脱（冥界裂隙）、谐颂、重溯等区外施放分体牌同样必须择半施放
                for f in self.permit_faces(c) {
                    out.push(Choices { face: Some(f), ..alt_way(a) });
                }
            } else {
                out.push(alt_way(a));
            }
        }
        // 712.11b：模态双面牌用替代费用或区外关键字费用（全知全能、逃脱、重溯、谐颂……）施放时，也可以先选背面再套用该替代费用
        if modal {
            for f in self.permit_faces(c) {
                let view = self.cast_view(c, &Choices { face: Some(f), ..Choices::default() });
                for a in view.alt_casts_from(c, zone) {
                    if !matches!(a, AltCast::Permitted | AltCast::PermitCost) {
                        out.push(Choices { face: Some(f), ..alt_way(a) });
                    }
                }
            }
        }
        // 许可施放也能选另一面（历险、预兆、模态双面牌背面、分体牌的一半）：许可认不认，按那一面判
        let faces = if self.stx_any_permit_for(c) { self.permit_faces(c) } else { Vec::new() };
        for f in faces {
            let view = self.cast_view(c, &Choices { face: Some(f), ..Choices::default() });
            for a in view.alt_casts_from(c, zone) {
                if matches!(a, AltCast::Permitted | AltCast::PermitCost) {
                    view.permit_ways(player, c, a, Some(f), &mut out);
                }
            }
        }
        out
    }

    /// 一种许可施放方式的各条出法：好几条许可都能用时每条各列一种，由施放者选（crate::statics）。
    fn permit_ways(&self, player: PlayerId, c: ObjectId, a: AltCast, face: Option<usize>, out: &mut Vec<Choices>) {
        // 许可是给特定牌手的：勒格文放逐了你的牌，许可在对手手里，你自己的放逐区里也不许用
        let srcs: Vec<ObjectId> = self.stx_permit_sources(c, a).into_iter().filter(|&s| self.stx_select(player, c, Some(a), Some(s)).is_some()).collect();
        match srcs.len() {
            0 => {}
            1 => out.push(Choices { face, ..alt_way(a) }),
            _ => out.extend(srcs.into_iter().map(|s| Choices { alt: Some(a), permit: Some(s), face, ..Choices::default() })),
        }
    }

    /// 不看时机和费用，这种办法这位牌手能不能施放（谁的牌、许可给了谁、地、禁止施放）。
    fn cast_way_allowed(&self, player: PlayerId, c: ObjectId, w: &Choices) -> bool {
        self.cast_permission_ok(player, c, w) && !self.cast_face_is_land(c, w) && !unpayable_mana_cost(&self.cast_def(c, w), w, self.way_cost(c, w).is_some()) && !self.cast_forbidden_way(player, c, w)
    }

    /// 区外这张牌的许可施放办法全都要付生命（波拉斯尊殿），而有效果不让付（卡恩的同兆）：返回那个效果的来源。
    /// 界面拿它给亮着却点不动的牌写缘由；有不付生命的办法（未来视照付法术力）就不算。
    pub fn life_barred_permit(&self, player: PlayerId, card: ObjectId) -> Option<ObjectId> {
        let alts = self.stx_permit_alts(card);
        let needs_life = |a: AltCast| self.stx_permit_cost(card, a, None).is_some_and(|(_, c)| c.parts.iter().any(|p| matches!(p, CostPart::PayLife(n) if *n > 0)));
        if alts.is_empty() || !alts.into_iter().all(needs_life) {
            return None;
        }
        self.stx_cant_pay_life_source(player)
    }

    /// 坟场、放逐区、牌库顶、别人手里的这张牌这位牌手有没有办法使用（许可、返照、预示、历险、三胞仙……），不管此刻时机与付不付得起。
    /// 界面拿它给手边常驻的牌亮光（Java 的 mayPlay）：付不起时也该看见它在那儿。
    pub fn may_play_off_zone(&self, player: PlayerId, card: ObjectId) -> bool {
        if self.prepared_source(card).is_some() {
            return self.prepared_caster(card) == Some(player);
        }
        let zone = self.obj(card).zone;
        // 牌库里只有顶上那张谈得上（神秘熔炉、预见未来、克罗芬斯的领路人）
        let top = zone == Zone::Library && self.player(self.obj(card).owner).library.last() == Some(&card);
        // 自己的手牌本来就摆着，不归这里；别人手里的只有靠许可才谈得上（下面 foreign 那条把关）
        let foreign_hand = zone == Zone::Hand && self.obj(card).owner != player;
        if !matches!(zone, Zone::Graveyard | Zone::Exile) && !top && !foreign_hand {
            return false;
        }
        // 背面是地的模态双面牌也算（慕达雅先知下牌库顶的赫嘎巢坑），不然界面不把它摆到手边、点不到
        if self.is_land_card(card) {
            // 带历险的地（吉多尔）：历险放逐后能当地下（715.4）
            if self.stx_may_play_land(player, card) || self.adventure_land_playable(player, card) {
                return true;
            }
        }
        let foreign = self.obj(card).owner != player;
        // 放逐区里被赋予了在放逐区起动的异能（暗中做牌的Q）：也算有办法使用，界面常驻摆在手边
        if zone == Zone::Exile && !foreign && self.chars(card).granted.iter().any(|g| matches!(g, crate::card::activated::Granted::Activated(a) if a.zone == Zone::Exile)) {
            return true;
        }
        if foreign && !self.trance_card(player, card) && !self.stx_permits(player, card, true).iter().any(|p| !p.ext.no_zone) {
            return false;
        }
        self.cast_ways_in(player, card, zone).iter().any(|w| self.cast_way_allowed(player, card, w))
    }

    /// 用这种办法施放的那一面是不是地（地不能施放，305.9）。整张照卡面施放时看当前特征值（被变成地的也算）；
    /// 换了面的看那一面：带历险的地（吉多尔，贵族之都）正面是地，历险那面照样能施放。
    fn cast_face_is_land(&self, card: ObjectId, way: &Choices) -> bool {
        let def = self.cast_def(card, way);
        if std::sync::Arc::ptr_eq(&def, &self.obj(card).def) {
            self.chars(card).is(CardType::Land)
        } else {
            def.types.has(CardType::Land)
        }
    }

    /// 这位牌手能不能用这种办法施放这张牌（谁的牌、许可给了谁）。施放清单和提交校验共用这一处，
    /// 免得清单里亮着、点了被拒，或者反过来清单漏判、提交照样放行。
    /// - 许可施放：许可得是给这位牌手的，牌是不是他的都一样（实录：对手的勒格文放逐了我的肢解，我也能施放）
    /// - 别人的牌：只能靠许可施放，或 Shaman's Trance 当作自己坟场里的；逃脱、重走这类「从你的坟场」不算
    pub(crate) fn cast_permission_ok(&self, player: PlayerId, card: ObjectId, way: &Choices) -> bool {
        if self.stx_way_alt(player, card, way).is_some() && self.stx_select_way(player, card, way).is_none() {
            return false;
        }
        // 备法：复制品归来源永久物的操控者施放（抢来的照样能用，722.3c）
        if self.prepared_source(card).is_some() {
            return self.prepared_caster(card) == Some(player);
        }
        self.obj(card).owner == player || self.stx_foreign_ok(player, card, way) || self.trance_card(player, card)
    }

    fn way_timing_ok(&self, player: PlayerId, card: ObjectId, way: &Choices) -> bool {
        match way.alt {
            Some(AltCast::Madness | AltCast::Miracle | AltCast::Free) => true,
            // 谋划的牌只能在法术时机施放（702.170d）
            Some(AltCast::Plotted) => self.sorcery_timing_now(player),
            _ => self.cast_timing_ok(player, card, way) || self.kw_alt_timing(way.alt) || self.kw_flash_timing(card, way, true) || self.stx_permit_flash(player, card, way),
        }
    }

    /// 这张牌此刻不在能照常施放的地方（自己的手牌、命令区的指挥官）：别的区，或别人手里的（森氏三胞胎）。
    pub(crate) fn off_zone(&self, card: ObjectId) -> bool {
        self.cast_zone(card) != Zone::Hand || crate::track::casting_player(card).is_some_and(|p| p != self.obj(card).owner)
    }

    /// 牌自己让主人从放逐区照常施放：跃迁放逐后的之后回合（702.185）、历险结算后（715.3d）。
    /// 不是许可类静态能力，但付哪种费用同样随施放者选：赫厉轧给的涌现、除灭那种「改付……」都能用。
    pub(crate) fn own_exile_cast(&self, card: ObjectId, player: PlayerId) -> bool {
        let o = self.obj(card);
        o.zone == Zone::Exile && o.owner == player && (o.form.on_adventure || o.ext.warped_turn.is_some_and(|t| t < self.turn))
    }

    /// 这是不是一条不限区的替代费用（`EffectZone$ All`，或超载、呼魂这类关键字），而牌此刻不在能照常施放的地方：
    /// 要靠许可才用得上，许可照许可施放那样认。许可点名只许用这种办法的（「可以用它的闪击从坟场施放」）另算。
    pub(crate) fn alt_by_permit(&self, card: ObjectId, alt: AltCast) -> bool {
        if !self.off_zone(card) {
            return false;
        }
        match alt {
            AltCast::Static(i) => self.obj(card).def.statics.get(i).is_some_and(|s| matches!(s.def, StaticDef::AlternativeCost { any_zone: true, .. })),
            a => a.any_zone() && !self.stx_way_permitted(card, crate::card::statics::restrictions::PermitWay::Alt(a)),
        }
    }

    /// 这张牌在这个区时能用的替代施放方式（不含只在施放窗口里给的）。
    fn alt_casts_from(&self, card: ObjectId, zone: Zone) -> Vec<AltCast> {
        // 命令区里的指挥官照手里的办法施放（903.8）：合变、冲锋、闪击、代价……这些替代费用都能用
        let zone = if zone == self.obj(card).zone { self.cast_zone(card) } else { zone };
        let mut out = Vec::new();
        let castable = || self.own_exile_cast(card, self.caster_of(card)) || self.stx_permit_alts(card).contains(&AltCast::Permitted);
        // 许可让从别的区施放（crate::statics），不管只许用某种办法的，还是照常施放的（那时付哪种费用随施放者选）：按手里的办法找，再换到这个区
        if zone != Zone::Hand {
            for a in self.alt_casts_from(card, Zone::Hand) {
                let by_permit = || a.any_zone() && castable();
                if (self.stx_way_permitted(card, crate::card::statics::restrictions::PermitWay::Alt(a)) || by_permit()) && !out.contains(&a) {
                    out.push(a);
                }
            }
        }
        let mut evokes: Vec<&crate::card::Cost> = Vec::new();
        let kws = self.cast_keywords(card);
        for k in &kws {
            let a = match (k, zone) {
                // 几条呼魂各算一种出法（自带的＋灰儿给的呼魂 {4}）；费用一样的只留一条
                (Keyword::Evoke(c), Zone::Hand) => {
                    let n = evokes.len();
                    if evokes.contains(&c) || n > u8::MAX as usize {
                        continue;
                    }
                    evokes.push(c);
                    if n == 0 { AltCast::Evoke } else { AltCast::EvokeNth(n as u8) }
                }
                (Keyword::Dash(_), Zone::Hand) => AltCast::Dash,
                (Keyword::Blitz(_), Zone::Hand) => AltCast::Blitz,
                (Keyword::Spectacle(_), Zone::Hand) => AltCast::Spectacle,
                (Keyword::Surge(_), Zone::Hand) => AltCast::Surge,
                (Keyword::Escape(_), Zone::Graveyard) => AltCast::Escape,
                (Keyword::Retrace, Zone::Graveyard) => AltCast::Retrace,
                (Keyword::JumpStart, Zone::Graveyard) => AltCast::JumpStart,
                (Keyword::Foretell(_), Zone::Exile) => AltCast::Foretold,
                (Keyword::Overload(_), Zone::Hand) => AltCast::Overload,
                _ => continue,
            };
            if !out.contains(&a) {
                out.push(a);
            }
        }
        if zone == Zone::Exile && self.obj(card).ext.foretold_by_effect && !out.contains(&AltCast::Foretold) {
            out.push(AltCast::Foretold);
        }
        if zone == Zone::Exile && self.obj(card).ext.plotted_turn.is_some() {
            out.push(AltCast::Plotted);
        }
        for a in self.kw_alt_casts(card, zone) {
            if !out.contains(&a) {
                out.push(a);
            }
        }
        // 许可施放（从别的区照费用施放，或许可给的费用办法），见 crate::statics
        out.extend(self.stx_permit_alts(card));
        for (i, s) in self.obj(card).def.statics.iter().enumerate() {
            if let StaticDef::AlternativeCost { zone: z, any_zone, .. } = &s.def {
                // 「而不支付法术力费用」不限区：许可从别的区施放时照样能这样付（记忆叛离放逐的除灭、拒斥眩闪）
                if *z == zone || (*any_zone && zone != Zone::Hand && castable()) {
                    out.push(AltCast::Static(i));
                }
            }
        }
        out.retain(|&a| self.alt_cost(card, a, None).is_some());
        out
    }

    /// 施放时这张牌有的关键字：它的特征值，加上作为咒语会获得的（「你施放的传奇咒语有蛛网摆荡」，601.3e 往前看）。
    /// 从哪个区施放都算：命令区的指挥官、坟场与放逐区里靠许可施放的、备法复制品、结算中施放的一样是咒语。
    pub(crate) fn cast_keywords(&self, card: ObjectId) -> Vec<Keyword> {
        let mut out = self.chars(card).keywords.clone();
        let zone = self.obj(card).zone;
        if matches!(zone, Zone::Stack | Zone::Battlefield) || !self.tail_statics().iter().any(|(_, t)| matches!(t, crate::card::statics::layer_mods::TailStatic::SpellKeywords { .. })) {
            return out;
        }
        // 「你施放的刺客咒语有自由奔跑」写成 `wasCast`：往前看时当它正被施放者从这里施放，不然还没施放的牌永远不算
        let who = self.caster_of(card);
        let _casting = crate::track::CastingGuard::enter(card, who, zone);
        out.extend(self.tail_spell_keywords(card, who));
        out
    }

    /// 还没施放的这张牌要由谁施放：正在算的那次施放的牌手；备法复制品看来源永久物的操控者；手里、命令区的是主人；
    /// 坟场、放逐区、牌库里的是能靠许可施放它的那位（偷来的牌），没有许可就当主人。
    pub(crate) fn caster_of(&self, card: ObjectId) -> PlayerId {
        crate::track::casting_player(card).or_else(|| self.prepared_caster(card)).unwrap_or_else(|| match self.cast_zone(card) {
            Zone::Hand | Zone::Command => self.obj(card).owner,
            _ => self.stx_caster(card),
        })
    }

    /// 这次施放（哪一面、谁施放）能付的可选附加费用；`Choices::optional_costs` 里的下标就是它的下标。
    /// 模态双面牌背面、历险、神授……看的是施放的那一面：正面是生物、背面是瞬间的指挥官，施放背面照样有「你施放的瞬间咒语具有伤亡」。
    pub(crate) fn optional_costs_by(&self, player: PlayerId, card: ObjectId, choices: &Choices) -> Vec<(OptKind, Cost)> {
        let _casting = crate::track::CastingGuard::enter(card, player, self.obj(card).zone);
        self.cast_view(card, choices).optional_costs(card)
    }

    /// 某种替代施放方式要从哪个区、付什么（不含附加费用）。条件不满足返回 None。
    pub(crate) fn alt_cost(&self, card: ObjectId, alt: AltCast, permit: Option<ObjectId>) -> Option<(Zone, Cost)> {
        let (z, cost) = self.alt_cost_in_zone(card, alt, permit)?;
        // 许可让它从现在所在的区用这种办法施放（crate::statics）
        let here = self.obj(card).zone;
        // 不限区的替代费用（`EffectZone$ All`）：有许可从这里施放，就从这里付
        if self.alt_by_permit(card, alt) {
            let own = self.own_exile_cast(card, self.caster_of(card));
            return Some((here, if own { cost } else { self.stx_plus_permit_extra(card, permit, cost) }));
        }
        // 命令区里的指挥官：「从手里」的替代费用就是从命令区付（还要另付指挥官税）
        if z == Zone::Hand && here == Zone::Command && self.cast_zone(card) == Zone::Hand {
            return Some((here, cost));
        }
        if z != here && self.stx_way_permitted(card, crate::card::statics::restrictions::PermitWay::Alt(alt)) {
            return Some((here, cost));
        }
        Some((z, cost))
    }

    fn alt_cost_in_zone(&self, card: ObjectId, alt: AltCast, permit: Option<ObjectId>) -> Option<(Zone, Cost)> {
        let o = self.obj(card);
        let c = self.chars(card);
        // 作为咒语会有的关键字也算（「你施放的……咒语有闪击」，crate::statics）
        let kws = self.cast_keywords(card);
        let kw = |f: fn(&Keyword) -> Option<&Cost>| kws.iter().find_map(f).cloned();
        let window = |a: AltCast| self.kw.cast_window.as_ref().is_some_and(|w| w.card == card && w.alt == a);
        let normal_plus = |extra: &str| -> Cost {
            let mut cost = Cost { mana: o.def.mana_cost.clone(), ..Cost::default() };
            cost.parts.extend(Cost::parse(extra).expect("固定写法").parts);
            cost
        };
        Some(match alt {
            AltCast::Static(i) => {
                let s = o.def.statics.get(i)?;
                let StaticDef::AlternativeCost { cost, zone, any_zone, .. } = &s.def else { return None };
                // 「若你操控沼泽」的「你」是施放者：借许可施放别人的牌（记忆叛离放逐的对手的除灭）时不是牌主
                let ok = if *any_zone && self.cast_zone(card) != Zone::Hand {
                    !self.chars(card).abilities_removed && s.condition.as_ref().map_or(true, |c| self.condition_at(c, card, self.stx_caster(card), o.kicked, o.x, &crate::state::TriggerCtx::default()))
                } else {
                    self.static_condition_ok(s, card)
                };
                if !ok {
                    return None;
                }
                (*zone, cost.clone())
            }
            AltCast::Evoke | AltCast::EvokeNth(_) => {
                // 第几条：和 alt_casts_from 一样数，费用一样的算一条
                let n = if let AltCast::EvokeNth(n) = alt { n as usize } else { 0 };
                let mut evokes: Vec<&Cost> = Vec::new();
                for k in &kws {
                    if let Keyword::Evoke(c) = k {
                        if !evokes.contains(&c) {
                            evokes.push(c);
                        }
                    }
                }
                (Zone::Hand, (*evokes.get(n)?).clone())
            }
            AltCast::Dash => (Zone::Hand, kw(|k| if let Keyword::Dash(c) = k { Some(c) } else { None })?),
            AltCast::Blitz => (Zone::Hand, kw(|k| if let Keyword::Blitz(c) = k { Some(c) } else { None })?),
            AltCast::Spectacle => {
                let you = self.caster_of(card);
                if !self.opponents(you).iter().any(|p| self.kw.life_lost.get(p).copied().unwrap_or(0) > 0) {
                    return None;
                }
                (Zone::Hand, kw(|k| if let Keyword::Spectacle(c) = k { Some(c) } else { None })?)
            }
            AltCast::Surge => {
                if self.kw.spells_cast.get(&self.caster_of(card)).copied().unwrap_or(0) == 0 {
                    return None;
                }
                (Zone::Hand, kw(|k| if let Keyword::Surge(c) = k { Some(c) } else { None })?)
            }
            AltCast::Escape => (Zone::Graveyard, kw(|k| if let Keyword::Escape(c) = k { Some(c) } else { None })?),
            AltCast::Retrace if c.has(&Keyword::Retrace) => (Zone::Graveyard, normal_plus("Discard<1/Land>")),
            AltCast::JumpStart if c.has(&Keyword::JumpStart) => (Zone::Graveyard, normal_plus("Discard<1/Card>")),
            AltCast::Foretold => {
                // 预示的那回合不能施放
                if !o.ext.foretold_turn.is_some_and(|t| t < self.turn) {
                    return None;
                }
                if o.ext.foretold_by_effect {
                    return Some((Zone::Exile, Cost { mana: o.def.mana_cost.reduce_generic(2), ..Cost::default() }));
                }
                (Zone::Exile, kw(|k| if let Keyword::Foretell(c) = k { Some(c) } else { None })?)
            }
            AltCast::Permitted | AltCast::PermitCost => return self.stx_permit_cost(card, alt, permit),
            AltCast::Plotted => {
                if !o.ext.plotted_turn.is_some_and(|t| t < self.turn) {
                    return None;
                }
                (Zone::Exile, Cost::default())
            }
            AltCast::Overload => (Zone::Hand, kw(|k| if let Keyword::Overload(c) = k { Some(c) } else { None })?),
            AltCast::Madness if window(AltCast::Madness) => (Zone::Exile, kw(|k| if let Keyword::Madness(c) = k { Some(c) } else { None })?),
            AltCast::Miracle if window(AltCast::Miracle) => (Zone::Hand, kw(|k| if let Keyword::Miracle(c) = k { Some(c) } else { None })?),
            AltCast::Free if window(AltCast::Free) => (o.zone, Cost::default()),
            _ => return self.kw_alt_cost(card, alt),
        })
    }

    /// 可选附加费用：买回、卡面的「你可以另付……」。
    pub(crate) fn optional_costs(&self, card: ObjectId) -> Vec<(OptKind, Cost)> {
        let mut out: Vec<(OptKind, Cost)> = self
            .chars(card)
            .keywords
            .iter()
            .filter_map(|k| match k {
                Keyword::Buyback(c) => Some((OptKind::Buyback, c.clone())),
                _ => None,
            })
            .collect();
        for s in &self.obj(card).def.statics {
            if let StaticDef::OptionalCost { cost } = &s.def {
                out.push((OptKind::Optional, cost.clone()));
            }
        }
        out.extend(self.kw_optional_costs(card));
        out.extend(self.optional_cost_mods(card).into_iter().enumerate().map(|(k, c)| (OptKind::CostMod(k as u8), c)));
        out
    }

    /// 一次施放的全部费用（601.2f）：基础费用（法术力费用、返照或替代费用）＋X＋增幅＋可选费用＋附加费用，再套费用改变。
    pub(crate) fn cast_cost(&self, player: PlayerId, card: ObjectId, choices: &Choices) -> Result<CastCost, EngineError> {
        let _casting = crate::track::CastingGuard::enter(card, player, self.obj(card).zone);
        // 加减费、咒语获得的关键字都按施放的那一面判（crate::faces 的 cast_view）
        if let std::borrow::Cow::Owned(view) = self.cast_view(card, choices) {
            return view.cast_cost(player, card, choices);
        }
        let def = self.cast_def(card, choices);
        let here = self.obj(card).zone;
        let (from, base) = match (choices.flashback, choices.alt) {
            (true, None) => (Zone::Graveyard, self.flashback_cost(card).ok_or_else(|| err("这张牌没有返照"))?),
            (false, Some(a)) => {
                // 许可施放可以选另一面（permit_faces），分体牌与模态双面牌套用替代费用时也可先选另一面（709.3a、712.11b）
                let permit = matches!(a, AltCast::Permitted | AltCast::PermitCost);
                let multi_face = matches!(self.obj(card).card.layout, crate::card::Layout::Split | crate::card::Layout::Modal);
                // 施放窗口指定了那一面（攻城战被击败后施放背面，310.11b）
                let window_face = self.kw.cast_window.as_ref().is_some_and(|w| w.card == card && w.alt == a && w.face.is_some() && w.face == choices.face);
                if choices.face_down || choices.bestow || (!window_face && choices.face.is_some_and(|f| !(permit || multi_face) || !self.permit_faces(card).contains(&f))) {
                    return Err(err("替代费用只用于正面施放"));
                }
                if permit && choices.face.is_none() && self.obj(card).card.layout == crate::card::Layout::Split {
                    return Err(err("分体牌要选施放哪一半"));
                }
                self.alt_cost(card, a, choices.permit).ok_or_else(|| err("不能用这种方式施放"))?
            }
            (false, None) => {
                // 哪一面、面朝下、神授……由牌的形态决定费用（601.2b）
                (here, self.way_cost(card, choices).unwrap_or_else(|| Cost { mana: def.mana_cost.clone(), ..Cost::default() }))
            }
            (true, Some(_)) => return Err(err("返照与替代费用只能选一个")),
        };
        // 这次从 from 施放：「从手以外施放的咒语」这类费用改变按它判
        let _casting = crate::track::CastingGuard::enter(card, player, from);
        let has_x = base.mana.x > 0;
        let mut mana = base.mana.with_x(choices.x);
        let mut parts = base.parts;
        let mut has_x = has_x;
        if choices.kicked {
            let k = self.kicker_cost(card).ok_or_else(|| err("这张牌没有增幅"))?;
            if k.mana.x > 0 {
                // 增幅 X：施放时宣告 X；只能用各不相同的有色法术力付的，改成宣告的那几种颜色各一点
                has_x = true;
                match Game::announced_colors(&self.spell_announce(player, card, choices), &choices.announced).filter(|_| self.kw_x_distinct_colors(card)) {
                    Some(cols) => {
                        mana = mana.plus(&crate::mana::ManaCost { x: 0, ..k.mana.clone() });
                        for c in cols {
                            mana.colored[c.index()] += 1;
                        }
                    }
                    None => mana = mana.plus(&k.mana.with_x(choices.x)),
                }
            } else {
                mana = mana.plus(&k.mana);
            }
            parts.extend(k.parts);
        }
        let optional = self.optional_costs(card);
        let mut seen = choices.optional_costs.clone();
        seen.sort();
        seen.dedup();
        if seen.len() != choices.optional_costs.len() {
            return Err(err("可选费用重复"));
        }
        for &i in &choices.optional_costs {
            let (_, c) = optional.get(i).ok_or_else(|| err("没有这个可选费用"))?;
            mana = mana.plus(&c.mana);
            parts.extend(c.parts.iter().cloned());
        }
        match def.ext.additional.len() {
            0 if choices.additional == 0 => {}
            0 => return Err(err("这张牌没有附加费用")),
            n if choices.additional < n => {
                let c = &def.ext.additional[choices.additional];
                mana = mana.plus(&c.mana);
                parts.extend(c.parts.iter().cloned());
            }
            _ => return Err(err("附加费用选得不对")),
        }
        self.kw_extra_cost(card, &def, choices, &mut mana, &mut parts)?;
        // 宣告了多付的法术力（合唱团，crate::casting::announce）
        mana.generic += Game::extra_mana_paid(&self.spell_announce(player, card, choices), &choices.announced);
        // 数量待定的费用项（`PayLife<X>`、`Sac<X/…>`）：X 由施放者宣告，按它落成具体数量
        let mut has_x = has_x || crate::casting::variable_costs::announces_x(&Cost { parts: parts.clone(), ..Cost::default() });
        let x_picks = parts
            .iter()
            // 只认「挑 X 张」：放 X 个指示物这类（衰萎，`More` 项）挑的是一个对象、X 是数量，不按挑得出的牌数封顶
            .filter_map(|p| if let CostPart::Scaled { base, n: Some(crate::card::Amount::X) } = p { Some(base) } else { None })
            .filter(|base| !matches!(base.as_ref(), CostPart::More(_)))
            .filter_map(|p| crate::casting::costs::pick_spec(p))
            .map(|s| {
                let pool = self.pick_candidates(player, card, &s);
                // 搜集证据 X 的 X 是总法术力值，不是张数
                if s.evidence { pool.iter().map(|&c| self.mana_value_of(c)).sum() } else { pool.len() as u32 }
            })
            .min();
        // 连法术力一起落：「它的法术力费用」并进来、「少付 {N}」从总的通用部分减（返照减费、效果给的预示与奇迹）
        // 数量按选的目标算的（「搜集证据 X，X 是目标的总法术力值」）：上下文里放正在选的目标
        let ctx = TriggerCtx::for_cost(&choices.targets, None);
        let concrete = self.concrete_cost(&Cost { mana: mana.clone(), parts, ..Cost::default() }, card, player, choices.x, &ctx);
        // 水弯并进了法术力
        mana = concrete.mana;
        parts = concrete.parts;
        // 指挥官税（903.8）：附加费用，在加减费之前
        let tax = self.commander_tax(card, from);
        if self.obj(card).def.seat.tax_in_life && tax.generic > 0 {
            // 不付那几个 {2}，改付等量的生命（丽莎）
            parts.push(CostPart::PayLife(tax.generic));
        } else {
            mana = mana.plus(&tax);
        }
        // 靠许可施放的：牌还没上堆叠，「靠这条许可施放的咒语」（Spell.MayPlaySource）也要认得出
        let _permit = self.cast_permit_host(player, card, choices).map(|host| crate::track::CastPermitGuard::enter(card, host));
        // 费用改变（601.2f）：加费、减费、另加费用，全在 crate::casting::cost_change；亲和与关键字减费在下面
        // 「法术力值 ≥4 的咒语减费」按这次宣告的 X 看（202.3e；绯红女巫下的贾雅的焚身炼狱）
        let mut delta = {
            let _x = (self.obj(card).def.mana_cost.x > 0).then(|| crate::faces::CastingX::enter(card, choices.x));
            self.spell_cost_changes(player, card, choices, &def, &mut mana, &mut parts)
        };
        // 加费静态能力（如 S:Mode$ RaiseCost | Cost$ PayLife<X>）可能带出数量待定的 X 项：
        // 补记 has_x 并按宣告的 choices.x 落定具体数量，避免 AI 估值与付费阶段看不到 X 生命费用
        if crate::casting::variable_costs::announces_x(&Cost { parts: parts.clone(), ..Cost::default() }) {
            has_x = true;
            let concrete = self.concrete_cost(&Cost { mana: mana.clone(), parts, ..Cost::default() }, card, player, choices.x, &ctx);
            mana = concrete.mana;
            parts = concrete.parts;
        }
        // 作为咒语获得的关键字（「你施放的神器咒语有召集」，效果长尾 crate::effects::extra）
        let granted = self.tail_spell_keywords(card, player);
        delta += self.kw_reductions(player, card, choices);
        mana = if delta < 0 { mana.reduce_generic((-delta) as u32) } else { ManaCost { generic: mana.generic + delta as u32, ..mana } };
        self.kw_adjust_mana(card, choices, &mut mana);
        self.stx_adjust_mana(player, card, choices, &mut mana);
        // 「这种颜色的每个符号可以改付 2 点生命」（克里克）
        self.life_for_colors(player, &mut mana);
        // 开发者模式「施放咒语不付法术力」（crate::dev）：加减费之后整个清零，其余费用照付
        if self.dev_free_spells(player) {
            mana = ManaCost::default();
        }
        let c = self.chars(card);
        let mut opts = PayOpts {
            phyrexian_life: choices.phyrexian_life,
            convoke: c.has(&Keyword::Convoke) || granted.contains(&Keyword::Convoke),
            convoke_keep: choices.convoke_keep.clone(),
            spend_prefer: choices.spend_prefer,
            improvise: c.has(&Keyword::Improvise) || granted.contains(&Keyword::Improvise),
            delve: c.has(&Keyword::Delve) || granted.contains(&Keyword::Delve),
            spell: Some(card),
            waterbend: crate::casting::variable_costs::waterbend_of(&parts),
            waterbend_creatures_only: false,
            activation: None,
            mana_ability: None,
            mana_from: self.stx_alt_mana_from(card, choices.alt),
            other_life: crate::casting::variable_costs::part_life(&parts),
            pool_only: choices.pool_picks.clone(),
            face_down: choices.face_down,
            face: choices.face,
        };
        // 施放者亲手挑的掘穴牌（702.66）：每张先抵一点通用，剩下的照常付、不再自动掘穴
        if let Some(d) = &choices.delve {
            let mut u = d.clone();
            u.sort();
            u.dedup();
            let grave = &self.player(player).graveyard;
            if !opts.delve || u.len() != d.len() || d.len() as u32 > mana.generic || d.iter().any(|&g| g == card || !grave.contains(&g)) {
                return Err(err("掘穴放逐的牌选得不对"));
            }
            mana = mana.reduce_generic(d.len() as u32);
            opts.delve = false;
        }
        if !choices.tap_to_pay.is_empty() {
            mana = self.hand_tapped_mana(player, &[card], &choices.tap_to_pay, mana, &mut opts)?;
        }
        Ok(CastCost { from, mana, parts, opts, has_x, x_picks, delta })
    }

    /// 咒语自己的关键字（共鸣、无惧……，被授予的也算）加减几点通用。照常施放与结算中施放（effects/objects/play.rs）共用。
    pub(crate) fn kw_reductions(&self, player: PlayerId, card: ObjectId, choices: &Choices) -> i32 {
        let mut delta = 0;
        for k in self.chars(card).keywords.iter().chain(self.tail_spell_keywords(card, player).iter()) {
            if let Keyword::Affinity(v) = k {
                delta -= self.permanents_of(player).into_iter().filter(|&p| self.card_matches(v, p, card, player)).count() as i32;
            }
        }
        delta + self.kw_cost_delta(player, card, choices)
    }

    /// 施放者／起动者亲手横的召集生物／即兴神器／水弯永久物（Choices.tap_to_pay）逐个抵费：召集的生物先抵它颜色的
    /// 有色符号（剩得多的那色先抵，再抵混血这类符号），抵不了有色的抵一点通用；即兴、水弯只抵通用。
    /// 横的不是自己未横置的、已在跳过清单里的（正在施放的牌或费用已横置／离场的来源）、这种付法不认的，或费用已经抵完了还在横，都不收。
    pub(crate) fn hand_tapped_mana(&self, player: PlayerId, skip: &[ObjectId], picked: &[ObjectId], mut mana: ManaCost, opts: &mut PayOpts) -> Result<ManaCost, EngineError> {
        let mut seen: Vec<ObjectId> = Vec::new();
        for &id in picked {
            if seen.contains(&id) || skip.contains(&id) || !self.battlefield.contains(&id) || self.obj(id).controller != player || self.obj(id).tapped {
                return Err(err("横来抵费的永久物选得不对"));
            }
            seen.push(id);
            let c = self.chars(id);
            if opts.convoke && c.is(CardType::Creature) {
                if let Some(col) = c.colors.iter().copied().filter(|col| mana.colored[col.index()] > 0).max_by_key(|col| mana.colored[col.index()]) {
                    mana.colored[col.index()] -= 1;
                    continue;
                }
                if let Some(k) = mana.shards.iter().position(|s| s.colors().iter().any(|col| c.colors.contains(col))) {
                    mana.shards.remove(k);
                    continue;
                }
            } else if opts.improvise && c.is(CardType::Artifact) {
            } else if opts.waterbend > 0 && (c.is(CardType::Creature) || (!opts.waterbend_creatures_only && c.is(CardType::Artifact))) {
                opts.waterbend -= 1;
            } else {
                return Err(err("这个永久物不能横来付这个咒语的费用"));
            }
            if mana.generic == 0 {
                return Err(err("费用已经抵完了，不用再横"));
            }
            mana.generic -= 1;
        }
        Ok(mana)
    }

    /// 付费环节里还能再亲手横一个来抵费的永久物（召集的生物、即兴的神器、水弯的神器与生物）：横了也合法的那些。
    pub fn cast_tap_to_pay_candidates(&self, player: PlayerId, card: ObjectId, choices: &Choices) -> Vec<ObjectId> {
        let Ok(cc) = self.cast_cost(player, card, choices) else { return Vec::new() };
        if !cc.opts.convoke && !cc.opts.improvise && cc.opts.waterbend == 0 {
            return Vec::new();
        }
        // 已选去付横置费用／要求未横置的附加费用的永久物不能再横来抵费；
        // 作牺牲、移回等离场费用的永久物仍可先横置抵费再离场（601.2h）。
        let blocked_picks: Vec<ObjectId> = picks_from_choices(&cc.parts, choices)
            .map(|picks| {
                let leaving = self.picks_leaving_battlefield(&cc.parts, &picks);
                picks.into_iter().flatten().filter(|id| !leaving.contains(id)).collect()
            })
            .unwrap_or_default();
        self.battlefield
            .iter()
            .copied()
            .filter(|&id| id != card && !choices.tap_to_pay.contains(&id) && !blocked_picks.contains(&id) && self.obj(id).controller == player && !self.obj(id).tapped)
            .filter(|&id| {
                let c = self.chars(id);
                c.is(CardType::Creature) || c.is(CardType::Artifact)
            })
            .filter(|&id| {
                let mut more = choices.clone();
                more.tap_to_pay.push(id);
                self.cast_cost(player, card, &more).is_ok()
            })
            .collect()
    }

    /// 总法术力费用（界面显示用）。
    pub fn spell_cost(&self, player: PlayerId, card: ObjectId, choices: &Choices) -> ManaCost {
        self.cast_cost(player, card, choices).map(|c| c.mana).unwrap_or_else(|_| self.obj(card).def.mana_cost.clone())
    }

    /// 手牌费用签上显示的费用：别的效果许可不付法术力（或更省）地施放、又不另要别的代价时，按那种办法显示（MTGA：浩克世界大战之后红绿生物显示 0 费）。
    pub fn hand_display_cost(&self, player: PlayerId, card: ObjectId) -> ManaCost {
        let mut best = self.spell_cost(player, card, &Choices::default());
        for a in self.stx_permit_alts(card) {
            let Some(c) = self.spell_cost_parts(player, card, &Choices { alt: Some(a), ..Choices::default() }) else { continue };
            if c.parts.is_empty() && c.mana.mana_value() < best.mana_value() {
                best = c.mana;
            }
        }
        best
    }

    /// 坟场、放逐区里手边常驻的牌，费用签上显示的费用：从这个区用得上的施放办法里最省的那种
    /// （返照、逃脱、谐颂、预示、许可……），连加减费一起算。费用里的 {X} 照写法留着。没有办法施放返回 None。
    /// 一时不让施放（百战刃百合子的「战斗中不能施放咒语」这类）不算没办法：和手牌一样照写要付多少，不退回印的费用。
    pub fn off_zone_display_cost(&self, player: PlayerId, card: ObjectId) -> Option<ManaCost> {
        let zone = self.obj(card).zone;
        self.cast_ways_in(player, card, zone)
            .into_iter()
            .filter(|w| self.cast_permission_ok(player, card, w) && !self.cast_face_is_land(card, w) && !unpayable_mana_cost(&self.cast_def(card, w), w, self.way_cost(card, w).is_some()))
            .filter_map(|w| {
                let mut mana = self.cast_cost(player, card, &w).ok()?.mana;
                // 试算按 X=0 落了 X，签上照这种办法的写法写 {X}
                mana.x = match (w.flashback, w.alt) {
                    (true, _) => self.cast_view(card, &w).flashback_cost(card).map(|c| c.mana.x),
                    (_, Some(a)) => self.cast_view(card, &w).alt_cost(card, a, w.permit).map(|(_, c)| c.mana.x),
                    _ => Some(self.way_cost(card, &w).map_or_else(|| self.cast_def(card, &w).mana_cost.x, |m| m.mana.x)),
                }
                .unwrap_or(0);
                Some(mana)
            })
            .min_by_key(|m| m.mana_value())
    }

    /// 这种施放方式要付的全部费用（法术力＋生命、放逐、弃牌这些），界面「选出法」时显示用；算不出返回 None。
    pub fn spell_cost_parts(&self, player: PlayerId, card: ObjectId, choices: &Choices) -> Option<Cost> {
        let c = self.cast_cost(player, card, choices).ok()?;
        Some(Cost { mana: c.mana, parts: c.parts, ..Cost::default() })
    }

    pub(crate) fn check_cast_full(&self, player: PlayerId, card: ObjectId, choices: &Choices) -> Result<(Ability, CastCost, Payment, Vec<Vec<ObjectId>>), EngineError> {
        let _casting = crate::track::CastingGuard::enter(card, player, self.obj(card).zone);
        let window = self.kw.cast_window.as_ref();
        if let Some(w) = window {
            if w.player != player || w.card != card || choices.alt != Some(w.alt) || choices.face != w.face {
                return Err(err("现在只能施放给出施放机会的那张牌"));
            }
        }
        // 许可「法术力值 ≥4 的咒语」按这次的 X 看（灾祸卜算师格拉布从牌库顶施放 X 咒语）
        let _x = (self.obj(card).def.mana_cost.x > 0).then(|| crate::faces::CastingX::enter(card, choices.x));
        // 「若它指定……为目标，你可以如同它有闪现一般施放」按这次选的目标、X、付的附加费用判
        let _try = crate::faces::CastingTry::enter(card, crate::faces::CastTry::With { targets: choices.targets.clone(), paid: self.kw_paid_bits_by(player, card, choices), x: choices.x });
        // 先宣告（crate::casting::announce）：宣告值写进局面后再算费用、目标数
        let kinds = self.spell_announce(player, card, choices);
        self.announce_ok(player, &kinds, &choices.announced, choices)?;
        if let std::borrow::Cow::Owned(g) = self.announced_view(card, &kinds, &choices.announced, choices) {
            return g.check_cast_full(player, card, choices);
        }
        // 请人协助：当他全力协助来判付不付得起
        if let std::borrow::Cow::Owned(g) = self.assist_view(choices) {
            return g.check_cast_full(player, card, choices);
        }
        // 增幅在选目标之前定（601.2b）：目标数随增幅变的按这次选的算
        if let std::borrow::Cow::Owned(g) = self.kicked_view(card, choices) {
            return g.check_cast_full(player, card, choices);
        }
        let o = self.obj(card);
        // 费用、禁止施放、用途受限的法术力都按施放的那一面判：视图只造一份
        let view = self.cast_view(card, choices);
        let cc = view.cast_cost(player, card, choices)?;
        let way_ok = if choices.alt.is_some() { o.zone == cc.from } else { self.cast_way_ok(player, card, choices) };
        if !way_ok || !self.cast_permission_ok(player, card, choices) {
            return Err(err("这张牌不能从这里施放"));
        }
        let def0 = self.cast_def(card, choices);
        if unpayable_mana_cost(&def0, choices, self.way_cost(card, choices).is_some()) {
            return Err(err("这张牌没有法术力费用，不能照费用施放"));
        }
        self.kw_check_cast(player, card, &def0, choices)?;
        if self.cast_face_is_land(card, choices) || !self.way_timing_ok(player, card, choices) || view.cast_forbidden(player, card) {
            return Err(err("现在不能施放这张牌"));
        }
        if self.split_second_active() {
            return Err(err("迅速：堆叠上有迅速咒语时不能施放"));
        }
        let def = self.cast_def(card, choices);
        if let Some(m) = def.spell.as_ref().and_then(|s| s.modes.as_ref()) {
            let mut u = choices.modes.clone();
            u.sort();
            u.dedup();
            let n = choices.modes.len();
            let (min, max) = self.mode_bounds_x(m, card, player, self.modes_follow_x(m, card, player).then_some(choices.x));
            // 连用付了可以全选
            let max = if self.kw_modes_unbounded(card, choices) { m.choices.len() } else { max };
            let dup_ok = m.ext.as_ref().is_some_and(|r| r.repeat);
            if (!dup_ok && u.len() != choices.modes.len()) || !crate::card::effects::flow_rare::modes_ok(m, &choices.modes) || n < min || n > max || choices.modes.iter().any(|&i| i >= m.choices.len()) {
                return Err(err("模式选得不对"));
            }
        } else if !choices.modes.is_empty() {
            return Err(err("这张牌没有模式"));
        }
        if !cc.has_x && choices.x > 0 {
            return Err(err("这张牌没有 X"));
        }
        if cc.has_x && !self.x_allowed(&def.spell.clone().unwrap_or_default(), card, player, choices.x) {
            return Err(err("X 超过上限或不是规定的数"));
        }
        if Game::announced_x(&kinds, &choices.announced).is_some_and(|v| v != choices.x) {
            return Err(err("X 要等于宣告的颜色数"));
        }
        let phyrexian = cc.mana.shards.iter().filter(|s| s.is_phyrexian()).count() as u32;
        if choices.phyrexian_life > phyrexian {
            return Err(err("没有那么多菲瑞克西亚符号"));
        }
        let ab = self.spell_ability(&def, &choices.modes).unwrap_or_default();
        let ab = self.kw_compose_spell(card, &def, ab, choices);
        let face_view = self.face_target_view(card, &def);
        face_view.as_ref().unwrap_or(self).check_targets(&ab, card, player, &choices.targets, choices.x, true)?;
        drop(face_view);
        let picks = picks_from_choices(&cc.parts, choices).ok_or_else(|| err("费用的选择对不上"))?;
        let extra = Cost { parts: cc.parts.clone(), ..Cost::default() };
        if !self.can_pay_parts(player, card, &extra, &picks, choices.x) {
            return Err(err("额外费用付不起"));
        }
        // 作费用离场、横置、放逐的牌不能再拿来付法术力（掘穴也不能放逐它们）
        let mut exclude: Vec<ObjectId> = picks.iter().flatten().copied().collect();
        exclude.push(card);
        let delve = choices.delve.clone().unwrap_or_default();
        if delve.iter().any(|g| exclude.contains(g)) {
            return Err(err("掘穴不能放逐付别的费用的牌"));
        }
        // 作费用牺牲、移回的永久物（非横置费用）可以先横置产法术力或横置抵费
        // （601.2g 产法术力在 601.2h 之前；601.2h 各费用项可按任意顺序支付，如先横置付召集再牺牲）
        let mut leaving = self.picks_leaving_battlefield(&cc.parts, &picks);
        exclude.retain(|id| !leaving.contains(id));
        // 亲手横来抵费的（召集／即兴／水弯）：不能和横置费用／咒语本身冲突，也不能再拿来产法术力
        if choices.tap_to_pay.iter().any(|t| exclude.contains(t)) {
            return Err(err("横来抵费的永久物已经拿去付别的费用了"));
        }
        exclude.extend(choices.tap_to_pay.iter().copied());
        leaving.retain(|id| !choices.tap_to_pay.contains(id));
        // 有用途限制的法术力（「只能用来从坟场施放有返照的咒语」）按这次从哪个区施放判（601.2a 先移上堆叠再付费）
        let _casting = crate::track::CastingGuard::enter(card, player, cc.from);
        let mut payment = view.plan_payment_leaving(player, &cc.mana, &exclude, &leaving, &cc.opts).ok_or_else(|| {
            let real = crate::casting::pay_value::wanted();
            let _plain = crate::casting::pay_value::BestPay::leave();
            err(if !real || view.plan_payment_leaving(player, &cc.mana, &exclude, &leaving, &cc.opts).is_none() { "法术力付不起" } else { crate::casting::costs::PAIN_KILLS })
        })?;
        payment.delve.extend(delve);
        payment.tap_for_cost.extend(choices.tap_to_pay.iter().copied());
        Ok((ab, cc, payment, picks))
    }

    /// 这种施放方式能掘穴几张（费用里的通用部分；没有掘穴返回 None）。真人亲手挑掘穴牌时用（Choices.delve）。
    pub fn cast_delve_room(&self, player: PlayerId, card: ObjectId, choices: &Choices) -> Option<u32> {
        let free = Choices { delve: None, ..choices.clone() };
        let cc = self.cast_cost(player, card, &free).ok()?;
        cc.opts.delve.then_some(cc.mana.generic)
    }

    /// 悬停预览：按这组选法施放的话，自动付费会横置哪几个来源（和真施放同一个规划器，含召集／即兴横的）。
    /// 施放不了返回 None；只用池里法术力或零费的返回空表。
    pub fn cast_payment_sources(&self, player: PlayerId, card: ObjectId, choices: &Choices) -> Option<Vec<ObjectId>> {
        let _best = crate::casting::pay_value::BestPay::enter();
        let (_, _, payment, _) = self.check_cast_full(player, card, choices).ok()?;
        let mut out: Vec<ObjectId> = Vec::new();
        // 先起动的来源（保险库、印记）自己的起动费用是起动时现付的，方案里没记是谁付：副本上先起动一遍，看多横了、少了哪些
        if !payment.pre.is_empty() {
            let mut g = self.clone();
            g.mid = Default::default();
            g.awaiting = None;
            let ready: Vec<ObjectId> = g.battlefield.iter().copied().filter(|&id| !g.obj(id).tapped).collect();
            let pre = crate::casting::costs::Payment { pre: payment.pre.clone(), pre_picks: payment.pre_picks.clone(), pre_splits: payment.pre_splits.clone(), ..Default::default() };
            g.pay_mana(player, &crate::mana::ManaCost::default(), &pre);
            out.extend(ready.into_iter().filter(|&id| !g.is_on_battlefield(id) || g.obj(id).tapped));
        }
        for id in payment.pre.iter().map(|t| t.0).chain(payment.tap.iter().map(|t| t.0)).chain(payment.tap_for_cost.iter().copied()) {
            if !out.contains(&id) {
                out.push(id);
            }
        }
        Some(out)
    }

    /// 这次选的可选费用写进来源的局面：目标数随增幅、多重增幅的次数、许不许赠礼、付没付赌运、是不是按疯狂施放变的
    /// （`TargetMin$ X`，X 为 `Count$Kicked.0.1`、`Count$TimesKicked/Plus.1`、`Count$PromisedGift.2.1`……），
    /// 在施放时按这次的选择算（601.2b 先于 601.2c），不按手里那张牌（什么都还没付）算。目标数是定数的牌不用造视图。
    pub(crate) fn kicked_view(&self, card: ObjectId, choices: &Choices) -> std::borrow::Cow<'_, Game> {
        let o = self.obj(card);
        // 选几个模式随付的费用变的（「若以联合施放，则改为选择两项」）、某个模式里目标数随它变的，也一样
        let var_slots = |s: &Ability| s.slots.iter().any(|t| t.count.as_ref().is_some_and(|c| c.min.is_some() || c.max.is_some()));
        let var_count = o.def.spell.as_ref().is_some_and(|s| var_slots(s) || s.modes.as_ref().is_some_and(|m| m.count.is_some() || m.choices.iter().any(var_slots)));
        if !var_count {
            return std::borrow::Cow::Borrowed(self);
        }
        use crate::keywords::paid;
        let bits = self.kw_paid_bits(card, choices) | if choices.kicked { paid::KICKER1 } else { 0 };
        let multi = choices.times > 0 && self.chars(card).keywords.iter().any(|k| matches!(k, Keyword::Multikicker(_)));
        let kicked = choices.kicked || multi || bits & paid::KICKER2 != 0;
        // 从放逐区按疯狂施放：「若付了疯狂费用」看的是这次的施放方式
        let alt = if choices.alt == Some(crate::decision::AltCast::Madness) { choices.alt } else { o.ext.alt };
        if (o.kicked, o.ext.times, o.ext.gift_to, o.ext.kw_paid, o.ext.alt) == (kicked, choices.times, choices.gift_to, bits, alt) {
            return std::borrow::Cow::Borrowed(self);
        }
        let mut g = self.clone();
        let o = g.obj_mut(card);
        o.kicked = kicked;
        o.ext.times = choices.times;
        o.ext.gift_to = choices.gift_to;
        o.ext.kw_paid = bits;
        o.ext.alt = alt;
        std::borrow::Cow::Owned(g)
    }

    pub(crate) fn check_cast(&self, player: PlayerId, card: ObjectId, choices: &Choices) -> Result<Ability, EngineError> {
        self.check_cast_full(player, card, choices).map(|r| r.0)
    }

    /// 列出一张牌用某种方式施放的各种选法（上限 enum_cap()）。
    pub(crate) fn enumerate_cast(&self, player: PlayerId, card: ObjectId, base: Choices) -> Vec<Choices> {
        let _casting = crate::track::CastingGuard::enter(card, player, self.obj(card).zone);
        let def = self.cast_def(card, &base);
        // 模式数随 X 变时：先按付得起的最大 X 列全，到下面每个 X 再筛
        let x_modes = def.spell.as_ref().and_then(|s| s.modes.as_ref()).is_some_and(|m| self.modes_follow_x(m, card, player));
        let mut mode_sets: Vec<Vec<usize>> = match def.spell.as_ref().and_then(|s| s.modes.as_ref()) {
            None => vec![vec![]],
            Some(m) if x_modes => {
                let top = self.affordable_xs(player, card, &base).into_iter().max().unwrap_or(0);
                let (lo, _) = self.mode_bounds_x(m, card, player, Some(0));
                let (_, hi) = self.mode_bounds_x(m, card, player, Some(top));
                crate::card::effects::flow_rare::mode_sets(m, lo, hi)
            }
            Some(m) => {
                let (min, max) = self.mode_bounds(m, card, player);
                crate::card::effects::flow_rare::mode_sets(m, min, max)
            }
        };
        // 连用：可以全选
        if let Some(m) = def.spell.as_ref().and_then(|s| s.modes.as_ref()) {
            let all: Vec<usize> = (0..m.choices.len()).collect();
            if self.chars(card).keywords.iter().any(|k| matches!(k, Keyword::Entwine(_))) && !mode_sets.contains(&all) {
                mode_sets.push(all);
            }
        }
        // 模式已经定了（crate::casting::actions 的 legal_actions_of_card_pinned）：只列这一组
        if let Some(pin) = crate::casting::actions::pinned_modes() {
            mode_sets.retain(|s| *s == pin);
        }
        // 能不能增幅、有几笔可选费用：看施放的那一面，由这位牌手施放
        let kick_opts: &[bool] = if self.cast_view(card, &base).kicker_cost(card).is_some() { &[false, true] } else { &[false] };
        let n_opt = self.optional_costs_by(player, card, &base).len();
        let mut opt_sets: Vec<Vec<usize>> = vec![vec![]];
        opt_sets.extend((0..n_opt).map(|i| vec![i]));
        if n_opt > 1 {
            opt_sets.push((0..n_opt).collect());
        }
        // 选几个模式随付没付这些费用变的：各种付法能选的都列上，到下面按每种付法筛
        let paid_modes = def.spell.as_ref().and_then(|s| s.modes.as_ref()).filter(|m| m.count.is_some() && !x_modes);
        if let Some(m) = paid_modes {
            for &kicked in kick_opts {
                for opt in &opt_sets {
                    let kv = self.kicked_view(card, &Choices { kicked, optional_costs: opt.clone(), ..base.clone() });
                    let (min, max) = kv.mode_bounds(m, card, player);
                    for s in crate::card::effects::flow_rare::mode_sets(m, min, max) {
                        if !mode_sets.contains(&s) && crate::casting::actions::pinned_modes().map_or(true, |p| p == s) {
                            mode_sets.push(s);
                        }
                    }
                }
            }
        }
        let n_add = def.ext.additional.len().max(1);
        let mut out = Vec::new();
        // 模式 × 增幅 × 可选费用 × 附加费用 × 关键字变体 × 宣告值层层相乘：每张牌最多试这么多种办法
        //（每种办法都要算费用、试付费、列目标）。真人点单张牌时（放宽上限）不截
        let mut ways_left = if crate::casting::actions::enum_wide() { usize::MAX } else { CAST_WAYS_CAP };
        'modes: for (mi, modes) in mode_sets.iter().enumerate() {
            // 真人点牌时名额按模式组合平分（前面没用完的往后滚）：不然头几组里有一项目标组合特别多的
            //（寇基雷的指命第 4 项「至多 X 张目标牌」），到它就把名额占满，排在后面的组合一种都列不出来、界面上点不了。
            // AI 的枚举（平时的上限 48）也一样平分：录像粹丽护符，「1 点伤害分给一或两个目标」一项满场生物时组合上百种，
            // 名额被它占满，「弹回目标非地永久物」一项 AI 从来看不到，面临致死只会打死一只 1/1
            // 扫一眼（crate::casting::actions::glancing）：一种就够
            let limit = if crate::casting::actions::glancing() { crate::casting::actions::ways_cap() } else { out.len() + enum_cap().saturating_sub(out.len()) / (mode_sets.len() - mi) };
            for &kicked in kick_opts {
                // 增幅先定（601.2b）：目标数随增幅变的在写好增幅的局面上列
                let kv = self.kicked_view(card, &Choices { kicked, ..base.clone() });
                let this: &Game = &kv;
                for opt in &opt_sets {
                    for additional in 0..n_add {
                        let first0 = Choices { modes: modes.clone(), kicked, optional_costs: opt.clone(), additional, ..base.clone() };
                        for first in this.kw_cast_variants(player, card, &first0) {
                            // 付几次、许不许赠礼、付没付赌运也先于选目标定（601.2b）：目标数随它们变的在写好的局面上列
                            let kv = this.kicked_view(card, &first);
                            let this: &Game = &kv;
                            if let Some(m) = paid_modes {
                                let (min, max) = this.mode_bounds(m, card, player);
                                if (modes.len() < min || modes.len() > max) && !(modes.len() == m.choices.len() && this.kw_modes_unbounded(card, &first)) {
                                    continue;
                                }
                            }
                            // 请人协助的：当他全力协助来列（crate::keywords::assist）
                            let av = this.assist_view(&first);
                            let this: &Game = &av;
                            // 先宣告（crate::casting::announce）：每组宣告值在写好它的局面上各列一遍，名额平分
                            let kinds = this.spell_announce(player, card, &first);
                            let sets = if kinds.is_empty() { vec![vec![]] } else { this.announce_sets(player, card, &kinds, &first) };
                            // 只留费用挑得出牌的那几组，名额在它们之间平分
                            let ways: Vec<(Choices, std::borrow::Cow<'_, Game>)> = sets
                                .into_iter()
                                .map(|set| {
                                    let first = Choices { announced: set, ..first.clone() };
                                    let view = this.announced_view(card, &kinds, &first.announced, &first);
                                    (first, view)
                                })
                                .filter(|(first, view)| kinds.is_empty() || view.cast_cost(player, card, first).is_ok_and(|cc| !view.enumerate_picks(player, card, &cc.parts).is_empty()))
                                .collect();
                            let room = limit.saturating_sub(out.len());
                            let share = (room / ways.len().max(1)).max(2);
                            for (first, view) in ways {
                                if ways_left == 0 {
                                    return out;
                                }
                                ways_left -= 1;
                                let cap = (out.len() + share).min(limit);
                                view.enumerate_way(player, card, &def, modes, x_modes, &first, &mut out, cap);
                                if out.len() >= crate::casting::actions::ways_cap() {
                                    return out;
                                }
                                if out.len() >= limit {
                                    continue 'modes;
                                }
                            }
                        }
                    }
                }
            }
        }
        out
    }

    /// 一种施放办法（宣告值已写进局面）的各种选法：X × 目标 × 挑牌 × 菲瑞克西亚符号，列到 `cap` 为止。
    #[allow(clippy::too_many_arguments)]
    fn enumerate_way(&self, player: PlayerId, card: ObjectId, def: &crate::card::CardDef, modes: &[usize], x_modes: bool, first: &Choices, out: &mut Vec<Choices>, cap: usize) {
        let ab = self.kw_compose_spell(card, def, self.spell_ability(def, modes).unwrap_or_default(), first);
        let Ok(cc) = self.cast_cost(player, card, first) else { return };
        let face_view = first.face.and_then(|_| self.face_target_view(card, &self.cast_def(card, first)));
        let cc_has_x = cc.has_x;
        let whole = def.spell.clone().unwrap_or_default();
        let fixed = Game::announced_x(&self.spell_announce(player, card, first), &first.announced);
        let xs: Vec<u32> = match fixed {
            Some(v) => vec![v],
            // 扫一眼（crate::casting::actions::glancing）：只问有没有一种付得起的 X，从小往大找头几个就停，
            // 不用二分找最大的（每试一个 X 都是一次付费规划）
            None if cc.has_x && crate::casting::actions::glancing() => self.first_affordable_xs(player, card, first, face_view.as_ref().unwrap_or(self), &ab, &whole, 3),
            None if cc.has_x => {
                // 名额有限：最大的 X、最小的 X 先列，其余从大到小（X 一大、目标一多时最大的那个不会被截掉）
                let _s = mtg_meter::span("列X·找付得起的");
                let mut v: Vec<u32> = self.affordable_xs(player, card, first).into_iter().filter(|&x| self.x_allowed(&whole, card, player, x)).collect();
                v.sort_unstable_by(|a, b| b.cmp(a));
                // 真人点牌列 100 档，AI 的枚举 21 档（同起动式异能）：每个 X 都要整套校验一遍，
                // 一圈法术力转出来四十几档 X，AI 每次列动作就要几秒（10-17 Kinnan 指挥官对打：Green Sun's Zenith 47 档、Walking Ballista 40 档）
                let mut v = crate::casting::announce::thin_xs(v, crate::casting::announce::x_listed());
                if v.len() > 2 {
                    let min = v.pop().expect("非空");
                    v.insert(1, min);
                }
                v
            }
            None => vec![0],
        };
        let phyrexian = cc.mana.shards.iter().filter(|s| s.is_phyrexian()).count() as u32;
        // 上限只数成功的选法：失败的组合也要有个数（目标×挑牌×生命一乘几百上千种，每种都整套校验）。
        // 每个 X 最多试这么多次失败，试满就换下一个 X
        let fail_budget = 64 + 4 * cap.saturating_sub(out.len());
        // 真人点牌（放宽上限）时先铺一遍：每个 X、每组目标各列一种挑法，再回头把其余挑法补满。
        // 不然挑牌的组合一多（九张里放逐四张），最大的 X 配头几个目标就把名额占满，靠后的目标与别的 X 都列不出来、点不了。
        // AI 的枚举（平时的上限）只走后一遍，顺序不变
        let spread = crate::casting::actions::enum_wide();
        let mut spread_done: std::collections::HashSet<(usize, usize, usize, u32)> = std::collections::HashSet::new();
        for fill in if spread { &[false, true][..] } else { &[true][..] }.iter().copied() {
            'xs: for (k, &x) in xs.iter().enumerate() {
                if out.len() >= cap {
                    return;
                }
                // 后面每个 X 各留一个名额：目标数随 X 变的牌（「X 个目标」）目标组合一多，最大的 X 一个就把名额占满，
                // 别的 X 一种都列不出来，就只能按最大的 X 施放了。每个 X 至少列出一种，界面照它换上玩家点的目标
                let x_cap = cap.saturating_sub(xs.len() - 1 - k).max(out.len() + 1);
                let mut fails = 0usize;
                // 费用与挑牌的筛选随 X 变（`Sac<1/…cmcEQX>`、`Blight<X>`）：按这个 X 重算
                let parts = if x == first.x {
                    cc.parts.clone()
                } else {
                    match self.cast_cost(player, card, &Choices { x, ..first.clone() }) {
                        Ok(c) => c.parts,
                        Err(_) => continue,
                    }
                };
                let pick_sets = {
                    let _s = mtg_meter::span("列X·挑套牌合");
                    self.enumerate_picks_x(player, card, &parts, cc_has_x.then_some(x))
                };
                if x_modes {
                    let m = def.spell.as_ref().and_then(|s| s.modes.as_ref()).expect("有模式");
                    let (lo, hi) = self.mode_bounds_x(m, card, player, Some(x));
                    if modes.len() < lo || modes.len() > hi {
                        continue;
                    }
                }
                let combos = face_view.as_ref().unwrap_or(self).target_combos(&ab, card, player, x, false);
                // ENUM_TRUNC_TRACE=1：AI 的枚举名额装不下全部目标组合（排在后面的组合 AI 看不到）
                if !spread && combos.len() > x_cap.saturating_sub(out.len()) && std::env::var_os("ENUM_TRUNC_TRACE").is_some() {
                    eprintln!("[enum-trunc] {} 模式{modes:?} X={x} 目标组合 {} 种，名额剩 {}", self.obj(card).card.name, combos.len(), x_cap.saturating_sub(out.len()));
                }
                'targets: for (ti, targets) in combos.into_iter().enumerate() {
                    // 费用随目标变（「搜集证据 X，X 是目标的总法术力值」）：按这组目标重算要挑的牌
                    let own_picks;
                    let (parts, pick_sets) = if self.cost_follows_targets(def) {
                        let Ok(cc) = self.cast_cost(player, card, &Choices { x, targets: targets.clone(), ..first.clone() }) else { continue };
                        own_picks = self.enumerate_picks_x(player, card, &cc.parts, Some(x));
                        (cc.parts, &own_picks)
                    } else {
                        (parts.clone(), &pick_sets)
                    };
                    let _listed = crate::casting::actions::ListedTargets::enter(card, &targets, x);
                    for (pi, picks) in pick_sets.iter().enumerate() {
                        for life in 0..=phyrexian {
                            if spread && fill && spread_done.contains(&(k, ti, pi, life)) {
                                continue;
                            }
                            let c = picks_into_choices(&parts, picks.clone(), Choices { x, targets: targets.clone(), phyrexian_life: life, ..first.clone() });
                            let _s = mtg_meter::span("列X·逐种校验");
                            if self.check_cast(player, card, &c).is_ok() {
                                out.push(c);
                                if !fill {
                                    spread_done.insert((k, ti, pi, life));
                                }
                                if out.len() >= x_cap {
                                    continue 'xs;
                                }
                                if !fill {
                                    continue 'targets;
                                }
                            } else {
                                fails += 1;
                                if fails >= fail_budget {
                                    break 'targets;
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    /// 这张牌的附加费用随选的目标变（按目标重算费用）。
    fn cost_follows_targets(&self, def: &crate::card::CardDef) -> bool {
        def.ext.additional.iter().flat_map(|c| c.parts.iter()).any(|p| matches!(p, CostPart::Scaled { n: Some(crate::card::Amount::Expr(_)), .. }))
    }

    /// X 取 `x` 时，费用里法术力以外的项有没有机会付得出（下限、生命、指示物、挑牌候选）。
    /// `first_affordable_xs` 与 `affordable_xs` 用它筛掉挑不出牌的 X（如娜希丽献身「牺牲法术力值为 X 的生物／神器」：
    /// 场上只有 3 费生物时 X=0..=2 都挑不出牌，扫一眼不能只看 0..=2 就说不能施放）。
    fn x_parts_payable(&self, player: PlayerId, card: ObjectId, parts: &[CostPart], x: u32) -> bool {
        let picks_ok = parts.iter().filter_map(crate::casting::costs::pick_spec).all(|s| {
            let s = crate::casting::costs::PickSpec { x: Some(x), ..s };
            self.pick_affordable(player, card, &s)
        });
        if !picks_ok {
            return false;
        }
        let simple = Cost { parts: parts.iter().filter(|p| crate::casting::costs::pick_spec(p).is_none()).cloned().collect(), ..Cost::default() };
        self.can_pay_parts(player, card, &simple, &[], x)
    }

    /// X 取 `x` 时，咒语的每个目标位是否至少有下限个合法目标（用于扫一眼跳过选不出目标的 X，如 `ValidTgts$ Creature.cmcEQX`）。
    pub(crate) fn x_targets_possible(&self, ab: &crate::card::Ability, card: ObjectId, player: PlayerId, x: u32) -> bool {
        ab.slots.iter().all(|slot| {
            let (min, _) = self.slot_bounds(slot, card, player, Some(x));
            if min == 0 {
                return true;
            }
            let mut legal = self.legal_targets_as(slot, card, player, Some(x), false);
            self.drop_self_target(&mut legal, card);
            legal.len() >= min
        })
    }

    /// 这张牌的法术力费用是不是不随 X 变（`Announce$ X` 但法术力里没有 X，如娜希丽献身）。
    fn cast_mana_ignores_x(&self, player: PlayerId, card: ObjectId, base: &Choices) -> bool {
        let Ok(c0) = self.cast_cost(player, card, &Choices { x: 0, ..base.clone() }) else { return false };
        let Ok(chi) = self.cast_cost(player, card, &Choices { x: crate::casting::announce::X_MAX, ..base.clone() }) else { return false };
        c0.mana == chi.mana && c0.opts.waterbend == chi.opts.waterbend
    }

    /// 法术力不随 X 变、靠挑牌筛选约束 X（如 `cmcEQX`）时的搜索上界：覆盖所有可见对象的法术力值、攻防、指示物与总和。
    fn pick_x_cap(&self, player: PlayerId) -> u32 {
        let p = self.player(player);
        let mut hi = 20u32;
        let mut mv_sum = 0u32;
        for &id in self.battlefield.iter().chain(&p.hand).chain(&p.graveyard) {
            let mv = self.mana_value_of(id);
            let c = self.chars(id);
            hi = hi.max(mv).max(c.power.unwrap_or(0).max(0) as u32).max(c.toughness.unwrap_or(0).max(0) as u32);
            for &n in self.obj(id).counters.values() {
                hi = hi.max(n.max(0) as u32);
            }
            if self.obj(id).zone == Zone::Battlefield && self.obj(id).controller == player {
                mv_sum = mv_sum.saturating_add(mv);
            }
        }
        hi.max(mv_sum).min(crate::casting::announce::X_MAX)
    }

    /// 这组费用能不能付得起（有菲瑞克西亚符号时，付生命也算）。
    fn plan_any_phyrexian(&self, player: PlayerId, card: ObjectId, cc: &CastCost) -> bool {
        let phy = cc.mana.shards.iter().filter(|s| s.is_phyrexian()).count() as u32;
        (cc.opts.phyrexian_life..=phy).any(|life| {
            let opts = if life == cc.opts.phyrexian_life { cc.opts.clone() } else { PayOpts { phyrexian_life: life, ..cc.opts.clone() } };
            self.plan_payment_opts(player, &cc.mana, &[card], &opts).is_some()
        })
    }

    /// 从小往大的头 `n` 个付得起、又许可的 X。X 越大越难付，付不起就停；「牺牲 X 个、每个减费」不单调，照 [`Self::affordable_xs`]。
    #[allow(clippy::too_many_arguments)]
    fn first_affordable_xs(&self, player: PlayerId, card: ObjectId, base: &Choices, target_view: &Game, ab: &crate::card::Ability, whole: &crate::card::Ability, n: usize) -> Vec<u32> {
        let Ok(cc0) = self.cast_cost(player, card, &Choices { x: 0, ..base.clone() }) else { return Vec::new() };
        if cc0.x_picks.is_some() {
            return self.affordable_xs(player, card, base).into_iter().filter(|&x| self.x_allowed(whole, card, player, x)).take(n).collect();
        }
        let mut out = Vec::new();
        if self.cast_mana_ignores_x(player, card, base) {
            if !self.plan_any_phyrexian(player, card, &cc0) {
                return out;
            }
            let (x_max, _) = self.x_limits(whole, card, player);
            let has_picks = cc0.parts.iter().any(|p| crate::casting::costs::pick_spec(p).is_some());
            let hi = x_max.map_or_else(|| if has_picks { self.pick_x_cap(player) } else { crate::casting::announce::X_MAX }, |m| m.min(crate::casting::announce::X_MAX));
            for x in 0..=hi {
                if !self.x_allowed(whole, card, player, x) {
                    continue;
                }
                let parts = if x == 0 {
                    cc0.parts.clone()
                } else {
                    match self.cast_cost(player, card, &Choices { x, ..base.clone() }) {
                        Ok(cc) => cc.parts,
                        Err(_) => continue,
                    }
                };
                if !self.x_parts_payable(player, card, &parts, x) || !target_view.x_targets_possible(ab, card, player, x) {
                    continue;
                }
                out.push(x);
                if out.len() >= n {
                    break;
                }
            }
            return out;
        }
        // X 大了反而便宜的那几处（`x_dips`）：付不起时不能停，跳到下一处再试。没碰到付不起的就不必算
        let mut dips: Option<Vec<u32>> = None;
        let mut x = 0;
        while x <= crate::casting::announce::X_MAX {
            let c = Choices { x, ..base.clone() };
            let Ok(cc) = self.cast_cost(player, card, &c) else { break };
            if !self.plan_any_phyrexian(player, card, &cc) {
                let next = dips.get_or_insert_with(|| self.x_dips(player, card, base, &cc0)).iter().copied().find(|&d| d > x);
                let Some(next) = next else { break };
                x = next;
                continue;
            }
            if self.x_allowed(whole, card, player, x) && self.x_parts_payable(player, card, &cc.parts, x) && target_view.x_targets_possible(ab, card, player, x) {
                out.push(x);
                if out.len() >= n {
                    break;
                }
            }
            x += 1;
        }
        out
    }

    /// 总费用在哪几个 X 上比前一个 X 还便宜（从小到大）：减费只认法术力值够大的咒语（「法术力值 ≥4 的减 {X}」），
    /// X 加到那个数，减费才开始算。通常一处都没有，费用只随 X 变贵。
    fn x_dips(&self, player: PlayerId, card: ObjectId, base: &Choices, cc0: &CastCost) -> Vec<u32> {
        // 牌面上这类门槛没有超过它的
        const LAST: u32 = 20;
        let at = |x: u32| self.cast_cost(player, card, &Choices { x, ..base.clone() }).ok();
        // 两头减得一样多就没有门槛（绝大多数时候），不逐个算
        if self.obj(card).def.mana_cost.x == 0 || at(LAST).is_none_or(|cc| cc.delta == cc0.delta && cc.mana.colored == cc0.mana.colored) {
            return Vec::new();
        }
        let total: Vec<u32> = (0..=LAST).map(|x| at(x).map_or(u32::MAX, |cc| cc.mana.mana_value())).collect();
        (1..=LAST).filter(|&x| total[x as usize] < total[x as usize - 1]).collect()
    }

    fn affordable_xs(&self, player: PlayerId, card: ObjectId, base: &Choices) -> Vec<u32> {
        // 付到付不起为止（最多到 X_MAX）。X 越大越难付：从小往大找最大的（max_payable），不逐个试
        // 费用随目标数变（冠晓麒麟日向「每有一个目标就减少 {1}」）：还没选目标时按不带目标算会把 X 压低
        //（龟壳震击两个目标只剩 X=0、实相抽搐 X 个目标一个都点不了）。不带目标付不起的，再按能点满的目标试一次；
        // 多估的 X 由后面按真目标的整套校验筛掉
        let def = self.cast_def(card, base);
        let ab = (!base.targets.iter().any(|t| !t.is_empty())).then(|| self.kw_compose_spell(card, &def, self.spell_ability(&def, &base.modes).unwrap_or_default(), base)).filter(|ab| !ab.slots.is_empty());
        let fullest = |x: u32| -> Vec<Vec<Target>> {
            let Some(ab) = ab.as_ref() else { return vec![] };
            let mut used: Vec<Target> = Vec::new();
            ab.slots
                .iter()
                .map(|slot| {
                    let mut legal = self.legal_targets_as(slot, card, player, Some(x), false);
                    self.drop_self_target(&mut legal, card);
                    let (_, max) = self.slot_bounds(slot, card, player, Some(x));
                    let pick: Vec<Target> = legal.into_iter().filter(|t| !used.contains(t)).take(max).collect();
                    used.extend(pick.iter().copied());
                    pick
                })
                .collect()
        };
        let ok = |x: u32| {
            let pays = |c: &Choices| self.cast_cost(player, card, c).is_ok_and(|cc| self.plan_any_phyrexian(player, card, &cc));
            pays(&Choices { x, ..base.clone() }) || (ab.is_some() && pays(&Choices { x, targets: fullest(x), ..base.clone() }))
        };
        // 「牺牲 X 个，每个减费」（托加、腐臭口毒蛇）：X 越大反而越便宜，不单调。
        // X 最多是挑得出的牌数（不多），逐个试
        let cc0 = self.cast_cost(player, card, &Choices { x: 0, ..base.clone() }).ok();
        if let Some(most) = cc0.as_ref().and_then(|cc| cc.x_picks) {
            return (0..=most.min(crate::casting::announce::X_MAX)).filter(|&x| ok(x)).collect();
        }
        // 法术力里没有 X、X 只用来筛费用挑牌（娜希丽献身 `Sac<1/…cmcEQX>`）：不把 0..=999 全列出来再按档截断，
        // 只留挑得出牌的那些 X（不然高费生物会被 AI 的 21 档截掉，真人点牌也要白试几十档 900+ 的 X）
        if cc0.as_ref().is_some_and(|cc| cc.parts.iter().any(|p| crate::casting::costs::pick_spec(p).is_some())) && self.cast_mana_ignores_x(player, card, base) {
            if !ok(0) {
                return Vec::new();
            }
            let hi = self.pick_x_cap(player);
            return (0..=hi)
                .filter(|&x| self.cast_cost(player, card, &Choices { x, ..base.clone() }).is_ok_and(|cc| self.x_parts_payable(player, card, &cc.parts, x)))
                .collect();
        }
        // 按「X 越大越贵」分段：平时只有从 0 开始的一段；有减费门槛时每个门槛起一段，各段分别找付得起的最大值
        let mut starts = vec![0];
        starts.extend(cc0.as_ref().map(|cc| self.x_dips(player, card, base, cc)).unwrap_or_default());
        let mut out = Vec::new();
        for (i, &from) in starts.iter().enumerate() {
            let hi = starts.get(i + 1).map_or(crate::casting::announce::X_MAX, |next| next - 1);
            if ok(from) {
                out.extend(from..=crate::casting::announce::max_payable(from, hi, &ok));
            }
        }
        out
    }

    /// 601.2：移上堆叠 → 定模式、目标、X → 算总费用 → 付费 → 成为已施放。施放者保有优先权（117.3c）。
    pub(crate) fn cast(&mut self, player: PlayerId, card: ObjectId, choices: Choices) -> Result<(), EngineError> {
        // 协助：先问那位牌手付几点，答了再施放
        if choices.assist.is_some() && self.kw.assist_paid.is_none() {
            return self.begin_assist(player, card, choices);
        }
        // 宣告的值先写进这张牌名下，校验与付费读的就是它；移上堆叠后搬到新对象名下
        let kinds = self.spell_announce(player, card, &choices);
        self.announce_ok(player, &kinds, &choices.announced, &choices)?;
        self.write_announced(card, &kinds, &choices.announced, &choices);
        let (ab, cc, payment, picks) = {
            let _best = crate::casting::pay_value::BestPay::enter();
            self.check_cast_full(player, card, &choices)?
        };
        // 许可施放的「之后改为放逐」（crate::statics）
        let permit_exile = self.stx_permit_exile(player, card, &choices);
        // 靠哪条许可施放的（`Spell.MayPlaySource` 认它）：要在移上堆叠前看，许可按牌所在的区算
        let permit_src = self.cast_permit_host(player, card, &choices);
        self.stx_note_cast(player, card, &choices);
        // 预备：施放的是那张咒语的复制品（702.187），永久物留在战场上
        let prepared_from = if self.prepared_source(card).is_some() { self.prepare_cast(card, player) } else { None };
        // 施放了，窗口就关了
        self.kw.cast_window = None;
        let optional = self.optional_costs_by(player, card, &choices);
        let bits = self.kw_paid_bits_by(player, card, &choices) | if choices.times > 0 && self.repeatable_is_replicate(card, &choices) { crate::keywords::paid::REPLICATE } else { 0 };
        let suspend_haste = self.obj(card).ext.suspended && choices.alt == Some(AltCast::Free);
        let face = self.cast_def(card, &choices);
        let on_stack = self.move_card_raw(card, Zone::Stack);
        // 「预备的咒语」（Codie 认它）：堆叠上这份复制品带着记号
        if let Some(src) = prepared_from {
            self.obj_mut(on_stack).ext.prepared = true;
            self.kw.prepared_cast_from.insert(on_stack, src);
        }
        self.stx_carry_counters(card, on_stack, Zone::Stack);
        // 自己给自己的许可（「你可以从坟场施放这张牌」）：来源就是堆叠上的它
        if let Some(src) = permit_src {
            self.flt.permitted_by.insert(on_stack, if src == card { on_stack } else { src });
        }
        self.cast_as(on_stack, face, &choices);
        self.announce_after_cast(on_stack, &kinds, &choices.announced, &choices);
        let serial = self.next_timestamp();
        {
            let o = self.obj_mut(on_stack);
            o.controller = player;
            // 跃始与返照一样，离开堆叠时放逐
            o.flashback = o.flashback || choices.flashback || choices.alt == Some(AltCast::JumpStart) || permit_exile;
            o.kicked = choices.kicked;
            o.x = choices.x;
            o.ext.alt = choices.alt;
            o.ext.stack_serial = serial;
            o.ext.optional_paid = choices.optional_costs.iter().any(|&i| optional.get(i).is_some_and(|(k, _)| *k == OptKind::Optional));
            o.ext.buyback = choices.optional_costs.iter().any(|&i| optional.get(i).is_some_and(|(k, _)| *k == OptKind::Buyback));
            o.ext.cast_from = Some(cc.from);
            o.ext.suspend_haste = suspend_haste;
        }
        let has_ability = !ab.slots.is_empty() || !ab.nodes.is_empty();
        self.stack.push(StackItem {
            card: Some(on_stack),
            source: on_stack,
            controller: player,
            ability: has_ability.then(|| Arc::new(ab)),
            targets: choices.targets.clone(),
            x: choices.x,
            kicked: choices.kicked,
            ctx: TriggerCtx { serial, more: (!choices.modes.is_empty()).then(|| Box::new(crate::state::CtxMore { modes: choices.modes.clone(), ..Default::default() })), ..TriggerCtx::default() },
            optional: false,
        });
        // 由对手选模式、由别人选、随机选的目标在付费之前定（601.2c）
        self.fxp_choose_deferred_now(serial);
        self.pay_mana(player, &cc.mana, &payment);
        self.assist_pay_now();
        self.note_spent(on_stack, player, &payment);
        if !cc.parts.is_empty() {
            let extra = Cost { parts: cc.parts.clone(), ..Cost::default() };
            if choices.alt == Some(crate::decision::AltCast::Emerge) {
                self.trx.paying = Some(crate::card::trigger::params::PayingFor::Emerge);
            }
            self.counter_takes = choices.counter_takes.clone();
            self.pay_parts(player, on_stack, &extra, &picks, choices.x);
            self.counter_takes.clear();
            self.trx.paying = None;
        }
        if bits & crate::keywords::paid::TEAMWORK != 0 {
            self.trx.paying = Some(crate::card::trigger::params::PayingFor::Teamwork);
        }
        self.kw_after_cast(on_stack, bits, &choices, &payment);
        self.trx.paying = None;
        if !choices.splice.is_empty() {
            self.kw.spliced.insert(on_stack, choices.splice.clone());
        }
        self.alt_after_cast(player, on_stack, &choices, &picks.concat());
        // 为咒语选了模式＝面临抉择
        if !choices.modes.is_empty() {
            self.trx_mechanic(crate::card::trigger::modes::Mechanic::Dilemma, player, None, 0);
        }
        self.refresh();
        *self.kw.spells_cast.entry(player).or_insert(0) += 1;
        self.note_spell_cast(player, on_stack);
        self.emit(Event::SpellCast { player, card: on_stack, targets: choices.targets.clone() });
        if crate::casting::variable_costs::waterbend_of(&cc.parts) > 0 {
            self.elemental_bend(player, 0);
        }
        // 「当这份法术力被用来施放……时」（crate::casting::variable_costs）
        self.fire_spent_triggers(player, on_stack, &choices.targets);
        self.note_targets(player, on_stack, serial, true, &choices.targets);
        self.priority = Some(player);
        self.fxp_defer_targets(serial);
        Ok(())
    }

    /// 堆叠上有迅速咒语时，谁都不能施放咒语或起动非法术力异能（702.61a）。
    pub(crate) fn split_second_active(&self) -> bool {
        self.stack.iter().any(|s| s.card.is_some_and(|c| self.chars(c).has(&Keyword::SplitSecond)))
    }

    /// 开着的施放窗口（倾曳、疯狂……）：界面据此发「施放这张牌吗」确认框而不是普通优先权。
    pub fn cast_window(&self) -> Option<&CastWindow> {
        self.kw.cast_window.as_ref()
    }

    /// 施放窗口里让过＝不施放：按窗口的约定处理这张牌。
    pub(crate) fn decline_cast_window(&mut self) {
        let Some(w) = self.kw.cast_window.take() else { return };
        if let Some(z) = w.decline_to {
            if self.obj(w.card).zone != Zone::Gone {
                let bottom = z == Zone::Library;
                self.move_object(w.card, z, crate::pipeline::MoveOpts { bottom, ..Default::default() });
            }
        }
    }

    /// 这个施放窗口要是开了，这张牌施放得了吗（先看一眼，不真开）。
    pub(crate) fn can_cast_in_window(&mut self, w: CastWindow) -> bool {
        let (player, card, way) = (w.player, w.card, w.way());
        let old = self.kw.cast_window.replace(w);
        let ok = !self.enumerate_cast(player, card, way).is_empty();
        self.kw.cast_window = old;
        ok
    }

    /// 正在问「要不要展示这张奇迹牌」时：那张牌和它的奇迹费用。只有作答的人该看到它（界面据此写提示、不画到堆叠上）。
    pub fn miracle_offer(&self) -> Option<(ObjectId, Cost)> {
        let r = self.resolving.as_ref()?;
        let node = r.item.ability.as_ref()?.nodes.get(r.next)?;
        if !matches!(node.effect, crate::card::Effect::Keyword(crate::card::keyword::additions::KwEffect::MiracleReveal)) {
            return None;
        }
        let card = r.item.ctx.card?;
        let cost = self.chars(card).keywords.iter().find_map(|k| if let Keyword::Miracle(c) = k { Some(c.clone()) } else { None })?;
        Some((card, cost))
    }

    /// 打开一个施放窗口；这张牌根本施放不了就直接按放弃处理。
    pub(crate) fn open_cast_window(&mut self, w: CastWindow) {
        self.kw.cast_window = Some(w.clone());
        if self.enumerate_cast(w.player, w.card, w.way()).is_empty() {
            self.decline_cast_window();
        }
    }

    /// 咒语或异能放上堆叠时，给它的每个目标发「成为目标」事件（结界守护、英勇……）。
    pub(crate) fn note_targets(&mut self, player: PlayerId, source: ObjectId, serial: u64, spell: bool, targets: &[Vec<Target>]) {
        let mut seen: Vec<Target> = Vec::new();
        for &t in targets.iter().flatten() {
            if seen.contains(&t) {
                continue;
            }
            seen.push(t);
            self.emit(Event::BecameTarget { target: t, source, controller: player, serial, spell });
        }
    }
}

/// 列合法动作时一张牌最多试几种施放办法（见 `enumerate_cast`）。
const CAST_WAYS_CAP: usize = 96;
