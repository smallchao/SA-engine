//! 值到用时才定的关键字（card/keyword/dynamic.rs）在规则层落地：持续效果套到第 6 层时、增益结算时，
//! 按此刻的局面换成普通关键字；共有关键字（持续效果与增益）挑出共有的、把族展开，也在这里。

use crate::card::keyword::dynamic::DynKw;
use crate::card::filter::valid::ValidExpr;
use crate::card::Keyword;
use crate::ids::{ObjectId, PlayerId};
use crate::mana::Color;
use crate::statics::layers::Characteristics;
use crate::state::{Game, Zone};

impl Game {
    /// 第 6 层：把用时才定的关键字落成普通关键字加到特征值上。
    pub(crate) fn dyn_keywords(&self, d: &DynKw, src: Option<ObjectId>, ctl: PlayerId, c: &mut Characteristics) {
        let add = self.dyn_expand(d, src, ctl, &c.colors);
        c.keywords.extend(add);
    }

    /// 落成的普通关键字；`own_colors` 是得到它的那个对象此刻的颜色（第 5 层已套完）。
    pub(crate) fn dyn_expand(&self, d: &DynKw, src: Option<ObjectId>, ctl: PlayerId, own_colors: &[Color]) -> Vec<Keyword> {
        let n = |a| self.eval_static_amount(a, src, ctl).max(0) as u32;
        match d {
            DynKw::Annihilator(a) => vec![Keyword::Annihilator(n(a))],
            DynKw::Bushido(a) => vec![Keyword::Bushido(n(a))],
            DynKw::Ward(a) => crate::card::Cost::parse(&n(a).to_string()).ok().map(Keyword::Ward).into_iter().collect(),
            DynKw::LandwalkChosen => src.and_then(|s| self.memory(s)).and_then(|m| m.chosen_types.first()).map(|t| Keyword::Landwalk(t.clone())).into_iter().collect(),
            DynKw::LandwalkChosenSnow => self.chosen_first_type(src).and_then(|t| ValidExpr::parse(&format!("Land.{t}+Snow")).ok()).map(Keyword::LandwalkValid).into_iter().collect(),
            DynKw::HexproofChosenColor => src
                .and_then(|s| self.memory(s))
                .map(|m| m.chosen_colors.iter().filter_map(|c| ValidExpr::parse(&format!("Card.{}", c.word())).ok()).map(Keyword::HexproofFrom).collect())
                .unwrap_or_default(),
            DynKw::ProtectionChosenType => self.chosen_first_type(src).and_then(|t| ValidExpr::parse(&format!("Card.{t}")).ok()).map(|v| Keyword::ProtectionFrom(v, None)).into_iter().collect(),
            DynKw::ProtectionOwnColors => own_colors.iter().map(|&c| Keyword::Protection(c)).collect(),
            DynKw::ProtectionColorsYouCtrl => {
                let mut cols: Vec<Color> = Vec::new();
                for &o in &self.battlefield {
                    if self.obj(o).controller == ctl {
                        for &c in &self.chars(o).colors {
                            if !cols.contains(&c) {
                                cols.push(c);
                            }
                        }
                    }
                }
                cols.into_iter().map(Keyword::Protection).collect()
            }
            DynKw::ProtectionNotCommanderColors => {
                let id = self.color_identity(ctl);
                Color::ALL.into_iter().filter(|c| !id.contains(c)).map(Keyword::Protection).collect()
            }
            DynKw::ProtectionEachCmc(valid) => {
                let Some(s) = src else { return vec![] };
                let mut values: Vec<u32> = self.battlefield.iter().copied().filter(|&o| self.card_matches(valid, o, s, ctl)).map(|o| self.mana_value_of(o)).collect();
                values.sort();
                values.dedup();
                values.into_iter().filter_map(|v| ValidExpr::parse(&format!("Card.cmcEQ{v}")).ok()).map(|v| Keyword::ProtectionFrom(v, None)).collect()
            }
            DynKw::ProtectionChosenName => {
                use crate::card::filter::valid::{Alt, Base, Prop};
                let names = src.and_then(|s| self.memory(s)).map(|m| m.named.clone()).unwrap_or_default();
                names
                    .into_iter()
                    .map(|n| Keyword::ProtectionFrom(ValidExpr { alts: vec![Alt { base: Base::Card, props: vec![Prop::F(Box::new(crate::card::filter::props::FProp::Named(n)))] }] }, None))
                    .collect()
            }

        }
    }

    fn chosen_first_type(&self, src: Option<ObjectId>) -> Option<String> {
        src.and_then(|s| self.memory(s)).and_then(|m| m.chosen_types.first()).cloned()
    }

    /// 「这些区里符合的牌也有的」关键字：普通关键字要有一模一样的，族换成它们有的全部实例。
    pub(crate) fn shared_keywords(&self, keywords: &[Keyword], zones: &[Zone], restrict: &ValidExpr, src: Option<ObjectId>, ctl: PlayerId) -> Vec<Keyword> {
        let Some(s) = src else { return vec![] };
        let mut have: Vec<Keyword> = Vec::new();
        for o in self.cards_in_zones(zones) {
            if o == s || !self.card_matches(restrict, o, s, ctl) {
                continue;
            }
            for k in &self.chars(o).keywords {
                if !have.contains(k) {
                    have.push(k.clone());
                }
            }
        }
        let mut out: Vec<Keyword> = Vec::new();
        for k in keywords {
            let found: Vec<Keyword> = match k {
                Keyword::Family(f) => have.iter().filter(|h| f.matches(h)).cloned().collect(),
                k if have.contains(k) => vec![k.clone()],
                _ => vec![],
            };
            for f in found {
                if !out.contains(&f) {
                    out.push(f);
                }
            }
        }
        out
    }

    /// 增益结算时：用时才定的关键字按效果来源落成普通关键字（所选类别的地行……）。
    pub(crate) fn pump_keywords_now(&self, keywords: &[Keyword], src: ObjectId, ctl: PlayerId) -> Vec<Keyword> {
        let mut out = Vec::new();
        for k in keywords {
            match k {
                Keyword::Dyn(d) => out.extend(self.dyn_expand(d, Some(src), ctl, &[])),
                k => out.push(k.clone()),
            }
        }
        out
    }
}
