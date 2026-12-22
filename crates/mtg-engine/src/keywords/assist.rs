//! 协助（702.132）：施放时可以选另一位牌手，由他决定替你付多少通用法术力。
//!
//! 施放本是一步做完的；协助要等那位牌手回答，所以拆成两步：先把施放搁着、问他付几点（PickNumber），
//! 答了再按减去的费用施放，然后他付那几点。你照这个数付不起，施放就回退（整个没发生，优先权还在你）。

use crate::card::Keyword;
use crate::decision::{Choices, Decision, EngineError, Purpose};
use crate::ids::{ObjectId, PlayerId};
use crate::mana::ManaCost;
use crate::state::Game;

fn err(s: impl Into<String>) -> EngineError {
    EngineError::Illegal(s.into())
}

impl Game {
    pub(crate) fn has_assist(&self, card: ObjectId) -> bool {
        if self.chars(card).has(&Keyword::Assist) {
            return true;
        }
        let player = self.obj(card).controller;
        if self.tail_spell_keywords(card, player).contains(&Keyword::Assist) {
            return true;
        }
        // 仅在堆叠生效的静态能力（如英勇巅史家悠梦：AffectedZone$ Stack | AddKeyword$ Assist）
        // 在施放宣告前牌还在手牌/放逐区，也需认出这张牌作为咒语将具有协助
        for (s, st) in self.stx_statics() {
            let crate::card::statics::restrictions::StxStatic::InZones { zones, inner } = st else { continue };
            if !zones.contains(&crate::state::Zone::Stack) {
                continue;
            }
            let crate::card::StaticDef::Continuous { affected, mods, .. } = &inner.def else { continue };
            if !mods.iter().any(|m| matches!(m, crate::card::Mod::AddKeyword(Keyword::Assist))) {
                continue;
            }
            if !self.static_condition_ok(&inner, s) {
                continue;
            }
            let ctl = self.obj(s).controller;
            let hit = match (&affected.defined, &affected.valid) {
                (None, Some(v)) => self.card_matches(v, card, s, ctl),
                (Some(crate::card::Defined::Itself), v) => card == s && v.as_ref().map_or(true, |v| self.card_matches(v, card, s, ctl)),
                _ => false,
            };
            if hit {
                return true;
            }
        }
        false
    }

    /// 协助的那位牌手最多能付几点通用法术力。
    fn assist_max(&self, helper: PlayerId, generic: u32) -> u32 {
        (0..=generic).rev().find(|&k| self.plan_payment(helper, &ManaCost { generic: k, ..ManaCost::default() }, &[]).is_some()).unwrap_or(0)
    }

    /// 列举、校验「请他协助」的选法时看的局面：当他全力协助（真付几点要等他答，见 [`Game::begin_assist`]）。
    /// 不这样，自己付不起的咒语就列不出协助的办法，协助等于没有（英勇巅史家悠梦：两块地、对手有地，3 费牌施放不了）。
    pub(crate) fn assist_view(&self, choices: &Choices) -> std::borrow::Cow<'_, Game> {
        /// 他最多替你付这么多（再多的通用费用不必逐点试）
        const MOST: u32 = 20;
        let Some(helper) = choices.assist.filter(|_| self.kw.assist_paid.is_none()) else { return std::borrow::Cow::Borrowed(self) };
        let mut g = self.clone();
        g.kw.assist_paid = Some(self.assist_max(helper, MOST));
        std::borrow::Cow::Owned(g)
    }

    /// 以协助施放：先问那位牌手付几点，施放等他答了再做。
    pub(crate) fn begin_assist(&mut self, player: PlayerId, card: ObjectId, choices: Choices) -> Result<(), EngineError> {
        let helper = choices.assist.ok_or_else(|| err("没选协助的牌手"))?;
        if helper == player || self.player(helper).lost || !self.has_assist(card) {
            return Err(err("不能这样协助"));
        }
        let generic = self.cast_cost(player, card, &choices)?.mana.generic;
        if generic == 0 {
            return Err(err("没有通用法术力可以协助"));
        }
        let max = self.assist_max(helper, generic);
        // 他全力协助你也付不起就不合法
        self.kw.assist_paid = Some(max);
        let ok = self.check_cast(player, card, &choices);
        self.kw.assist_paid = None;
        ok?;
        self.kw.pending_assist = Some((player, card, choices));
        self.awaiting = Some(Decision::PickNumber { player: helper, source: Some(card), purpose: Purpose::Assist, min: 0, max: max as i32 });
        Ok(())
    }

    /// 施放付费时：协助的牌手接着付他那份，两人付的记在同一笔里（「别的牌手花了法术力」要认得出）。
    pub(crate) fn assist_pay_now(&mut self) {
        let Some((helper, help, pay)) = self.kw.assist_pay.take() else { return };
        let mine = std::mem::take(&mut self.track.last_paid);
        self.pay_mana(helper, &help, &pay);
        let theirs = std::mem::take(&mut self.track.last_paid);
        self.track.last_paid = mine.into_iter().chain(theirs).collect();
    }

    /// 协助的牌手答了付几点：照减去后的费用施放，成了他再付；付不起就回退。
    pub(crate) fn answer_assist(&mut self, n: i32) {
        self.awaiting = None;
        let Some((player, card, choices)) = self.kw.pending_assist.take() else { return };
        let Some(helper) = choices.assist else { return };
        let n = n.max(0) as u32;
        let help = ManaCost { generic: n, ..ManaCost::default() };
        let Some(pay) = self.plan_payment(helper, &help, &[]) else { return };
        self.kw.assist_paid = Some(n);
        self.kw.assist_pay = Some((helper, help, pay));
        let _ = self.cast(player, card, choices);
        self.kw.assist_paid = None;
        self.kw.assist_pay = None;
        self.priority = Some(player);
        self.passes = 0;
    }
}
