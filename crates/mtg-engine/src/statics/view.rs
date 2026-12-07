//! 看得见什么（公开手牌、看面朝下的牌），以及在坟场里起作用的持续效果。

use crate::card::statics::restrictions::StxStatic;
use crate::card::{StaticAbility, StaticDef};
use crate::ids::{ObjectId, PlayerId};
use crate::state::{Game, Zone};

impl Game {
    /// 这位牌手的手牌给 `viewer` 看（「你的对手亮着手牌进行游戏」）。
    pub fn stx_hand_visible(&self, owner: PlayerId, viewer: PlayerId) -> bool {
        let hand = &self.player(owner).hand;
        !hand.is_empty()
            && self.stx_statics().iter().any(|(s, st)| match st {
                StxStatic::LookAt { zone: Zone::Hand, cards, viewers } => {
                    let ctl = self.obj(*s).controller;
                    self.card_matches(cards, hand[0], *s, ctl) && self.player_matches_from(viewers, viewer, ctl, Some(*s))
                }
                _ => false,
            })
    }

    /// 放逐区、战场上面朝下的这张牌 `viewer` 可以看。
    pub fn stx_may_look(&self, id: ObjectId, viewer: PlayerId) -> bool {
        let zone = self.obj(id).zone;
        self.stx_statics().iter().any(|(s, st)| match st {
            StxStatic::LookAt { zone: z, cards, viewers } if *z == zone => {
                let ctl = self.obj(*s).controller;
                self.card_matches(cards, id, *s, ctl) && self.player_matches_from(viewers, viewer, ctl, Some(*s))
            }
            _ => false,
        })
    }

    /// 坟场里的牌在坟场起作用的持续效果：(那张牌, 持续效果)。
    pub(crate) fn stx_graveyard_statics(&self) -> Vec<(ObjectId, StaticAbility)> {
        let mut out = Vec::new();
        for p in &self.players {
            for &c in &p.graveyard {
                for st in &self.obj(c).def.statics {
                    if let StaticDef::Stx(b) = &st.def {
                        if let StxStatic::FromGraveyard(inner) = &**b {
                            if self.static_condition_ok(inner, c) {
                                out.push((c, (**inner).clone()));
                            }
                        }
                    }
                }
            }
        }
        out
    }
}

impl Game {
    /// 堆叠上的咒语作为咒语时起作用的静态能力：(那张牌, 静态能力)。
    pub(crate) fn stx_stack_statics(&self) -> Vec<(ObjectId, StaticDef)> {
        let mut out = Vec::new();
        for c in self.stack.iter().filter_map(|i| i.card) {
            for st in &self.obj(c).def.statics {
                if let StaticDef::Stx(b) = &st.def {
                    if let StxStatic::OnStack(inner) = &**b {
                        if self.static_condition_ok(inner, c) {
                            out.push((c, inner.def.clone()));
                        }
                    }
                }
            }
        }
        // 命令区里的指挥官的威权
        for p in &self.players {
            for c in self.command_cards_of(p.id) {
                for st in &self.obj(c).def.statics {
                    if let StaticDef::Stx(b) = &st.def {
                        if let StxStatic::FromCommand(inner) = &**b {
                            if self.static_condition_ok(inner, c) {
                                out.push((c, inner.def.clone()));
                            }
                        }
                    }
                }
            }
        }
        out
    }
}

impl Game {
    /// 这个来源的替代效果：印刷的，后面接第 6 层获得的（编号接着排，替代记账按这个编号）。
    pub(crate) fn repls(&self, src: ObjectId) -> std::borrow::Cow<'_, [crate::card::ReplacementDef]> {
        let printed = &self.obj(src).def.replacements;
        let granted = &self.chars(src).granted;
        if !granted.iter().any(|g| matches!(g, crate::card::activated::Granted::Replacement(_))) {
            return std::borrow::Cow::Borrowed(printed.as_slice());
        }
        let mut all = printed.clone();
        all.extend(granted.iter().filter_map(|g| match g {
            crate::card::activated::Granted::Replacement(r) => Some(r.clone()),
            _ => None,
        }));
        std::borrow::Cow::Owned(all)
    }

    /// 正要进战场的牌「在战场上时」会被战场上的静态能力赋予的替代效果（614.12：
    /// 看它进场后的样子，已存在的持续效果算在内）。Master Chef 给指挥官的「这个生物进场时带一个 +1/+1 指示物」
    /// 对指挥官自己进场就要生效。看它此刻的特征值（印刷值加上各区都起作用的特征定义、区里获得的）是否符合被赋予的对象。
    pub(crate) fn repls_prospective(&self, id: ObjectId) -> Vec<crate::card::ReplacementDef> {
        use crate::card::statics::{Mod, StaticDef};
        if self.obj(id).zone == Zone::Battlefield {
            return vec![];
        }
        let printed = self.chars(id).clone();
        let mut out = Vec::new();
        for s in self.ability_sources() {
            let ctl = self.obj(s).controller;
            for st in self.live_statics(s) {
                let StaticDef::Continuous { affected, mods, .. } = &st.def else { continue };
                if affected.defined.is_some() {
                    continue;
                }
                let grants: Vec<&crate::card::ReplacementDef> = mods
                    .iter()
                    .filter_map(|m| match m {
                        Mod::Grant(g) => match &**g {
                            crate::card::activated::Granted::Replacement(r) => Some(r),
                            _ => None,
                        },
                        _ => None,
                    })
                    .collect();
                if grants.is_empty() || !affected.valid.as_ref().map_or(true, |v| self.card_matches_with(v, id, s, ctl, Some(&printed))) {
                    continue;
                }
                out.extend(grants.into_iter().cloned());
            }
        }
        out
    }

    /// 这张正要进战场（或刚摆上、层还没重算）的牌「在战场上时」会不会被战场上的静态能力去掉异能（614.12）：
    /// 血月、月亮法师下的非基本地（305.7 设定成基本地类别）、谦卑下的生物。会的话它自己的进场替代
    /// （横置进场、支付生命否则横置、带指示物进场、进场时选……）在生效之前就没了。
    /// 只看作用于一类牌的静态能力；结附、佩带和结算出来的效果在它进场前管不到它。
    /// `face`：按哪一面看（以背面进场的、刚摆上战场特征值还没重算的）；不给就看它此刻的特征值。
    pub(crate) fn entry_abilities_lost(&self, id: ObjectId, face: Option<&crate::card::CardDef>) -> bool {
        use crate::card::statics::{Mod, StaticDef};
        let as_face = face.map(super::layers::Characteristics::printed);
        let printed = as_face.as_ref().unwrap_or_else(|| self.chars(id));
        let is_land = printed.types.has(crate::card::CardType::Land);
        for s in self.ability_sources() {
            if s == id || self.chars(s).abilities_removed {
                continue;
            }
            let ctl = self.obj(s).controller;
            for st in self.live_statics(s) {
                let StaticDef::Continuous { affected, mods, .. } = &st.def else { continue };
                if affected.defined.is_some() {
                    continue;
                }
                let strips = mods.iter().any(|m| matches!(m, Mod::RemoveAllAbilities)) || (is_land && super::layers::sets_basic_land_type(mods));
                if strips && affected.valid.as_ref().map_or(true, |v| self.card_matches_with(v, id, s, ctl, Some(printed))) {
                    return true;
                }
            }
        }
        false
    }
}
