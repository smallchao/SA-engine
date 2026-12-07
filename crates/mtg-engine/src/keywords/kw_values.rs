//! 关键字这一块的条件、筛选属性与计数在规则层的取值：施放时付了什么，记在那个对象的 ObjExt 上，
//! 永久物咒语进场时一并带到战场上的新对象（见 carry_ext）。

use crate::card::keyword::rare::{KwCond, KwCount, KwProp};
use crate::ids::ObjectId;
use crate::state::Game;

use crate::keywords::paid;

impl Game {
    fn paid_bit(&self, id: ObjectId, bit: u16) -> bool {
        self.obj(id).ext.kw_paid & bit != 0
    }

    /// 付了第 n 个增幅费用（第一个增幅记在 kicked 上时也算）。
    fn kicked_with(&self, id: ObjectId, n: u8) -> bool {
        match n {
            1 => self.paid_bit(id, paid::KICKER1),
            _ => self.paid_bit(id, paid::KICKER2),
        }
    }

    pub(crate) fn kw_condition(&self, c: &KwCond, source: ObjectId, ctx: &crate::state::TriggerCtx) -> bool {
        match c {
            KwCond::TributeNotPaid => !self.paid_bit(source, paid::TRIBUTE),
            KwCond::SpentMoreThanPt => {
                let Some(spell) = ctx.card else { return false };
                let spent = self.obj(spell).ext.mana_spent as i32;
                let c = self.chars(source);
                spent > c.power.unwrap_or(0) || spent > c.toughness.unwrap_or(0)
            }
            KwCond::GiftPromised => self.obj(source).ext.gift_to.is_some(),
            KwCond::GiftNotPromised => self.obj(source).ext.gift_to.is_none(),
            KwCond::Bargained => self.paid_bit(source, paid::BARGAIN),
            KwCond::Teamwork => self.paid_bit(source, paid::TEAMWORK),
            KwCond::Emerged => self.obj(source).ext.alt == Some(crate::decision::AltCast::Emerge),
            KwCond::Blessing => self.has_city_blessing(self.obj(source).controller),
            KwCond::KickedWith(n) => self.kicked_with(source, *n),
            KwCond::EnduringStory => self.has_enduring_story(self.obj(source).controller),
        }
    }

    pub(crate) fn kw_prop(&self, p: &KwProp, id: ObjectId, source: ObjectId) -> bool {
        match p {
            KwProp::Bargained => self.paid_bit(id, paid::BARGAIN),
            KwProp::PromisedGift => self.obj(id).ext.gift_to.is_some(),
            KwProp::Paired => self.paired_with(id).is_some(),
            KwProp::PairedWith => self.paired_with(source) == Some(id),
            KwProp::IsSaddled => self.obj(id).ext.saddled_turn == Some(self.turn),
            KwProp::Warped => {
                let o = self.obj(id);
                o.ext.alt == Some(crate::decision::AltCast::Warp) || (o.zone == crate::state::Zone::Exile && o.ext.warped_turn.is_some())
            }
            KwProp::Sneaked => self.obj(id).ext.alt == Some(crate::decision::AltCast::Sneak),
            KwProp::HasDevoured => self.memory(id).and_then(|m| m.stored.get("Devoured")).is_some_and(|&n| n > 0),
            KwProp::KickedWith(n) => self.kicked_with(id, *n),
        }
    }

    pub(crate) fn kw_count(&self, k: &KwCount, source: ObjectId) -> i32 {
        let o = self.obj(source);
        match k {
            KwCount::ManaSpent => o.ext.mana_spent as i32,
            KwCount::Converge => o.ext.colors_spent.count_ones() as i32,
            KwCount::TimesMutated => self.times_mutated(source),
            KwCount::TimesKicked => {
                if o.ext.times > 0 {
                    o.ext.times as i32
                } else if o.ext.kw_paid & (paid::KICKER1 | paid::KICKER2) != 0 {
                    self.kicked_with(source, 1) as i32 + self.kicked_with(source, 2) as i32
                } else {
                    o.kicked as i32
                }
            }
        }
    }
}
