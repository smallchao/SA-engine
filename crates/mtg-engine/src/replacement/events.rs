//! 这一块补的替代事件的规则层：失去生命、输掉／赢得游戏、翻成面朝上、移去指示物、磨牌、消灭。

use crate::card::trigger::params::TrxReplEvent;
use crate::card::{CounterKind, ReplAction, ReplEvent};
use crate::ids::{ObjectId, PlayerId};
use crate::state::{Game, TriggerCtx};

impl Game {
    /// 此刻适用的这一块替代：(来源, 第几条, 事件, 做法)，按时间戳排。`extra`：还没进场也要算的来源（它自己）。
    pub(crate) fn trx_repls(&self, extra: Option<ObjectId>, hit: impl Fn(&TrxReplEvent, ObjectId, PlayerId) -> bool) -> Vec<(ObjectId, usize, ReplAction)> {
        let mut sources = self.ability_sources();
        // 在坟场里起作用的（「只要它在你的坟场里，如果你将学习……」）
        for g in self.trx_graveyard_repl_sources() {
            if !sources.contains(&g) {
                sources.push(g);
            }
        }
        if let Some(e) = extra {
            if !sources.contains(&e) {
                sources.push(e);
            }
        }
        let mut out: Vec<(ObjectId, usize, ReplAction, u64)> = Vec::new();
        for src in sources {
            if self.chars(src).abilities_removed {
                continue;
            }
            let o = self.obj(src);
            for (i, r) in self.repls(src).iter().enumerate() {
                let ReplEvent::Trx(e) = &r.event else { continue };
                if self.replacing.contains(&(src, i)) || (Some(src) != extra && !r.zones.contains(&o.zone)) {
                    continue;
                }
                if !hit(e, src, o.controller) {
                    continue;
                }
                if !r.condition.as_ref().map_or(true, |c| self.condition_at(c, src, o.controller, o.kicked, o.x, &TriggerCtx::default())) {
                    continue;
                }
                out.push((src, i, r.action.clone(), o.timestamp));
            }
        }
        out.sort_by_key(|x| x.3);
        out.into_iter().map(|(s, i, a, _)| (s, i, a)).collect()
    }

    fn trx_pm(&self, v: &Option<crate::card::ValidExpr>, p: PlayerId, you: PlayerId, src: ObjectId) -> bool {
        v.as_ref().map_or(true, |v| self.player_matches_from(v, p, you, Some(src)))
    }

    fn trx_cm(&self, v: &Option<crate::card::ValidExpr>, id: ObjectId, you: PlayerId, src: ObjectId) -> bool {
        v.as_ref().map_or(true, |v| self.card_matches(v, id, src, you))
    }

    /// 牌手要失去 n 点生命（`damage`：伤害造成的）：套完替代后实际失去多少。
    pub(crate) fn trx_life_loss(&mut self, p: PlayerId, n: i32, damage: bool) -> i32 {
        let life = self.player(p).life;
        let monarch = self.fx.monarch;
        let list = self.trx_repls(None, |e, src, you| match e {
            TrxReplEvent::LifeReduced { player, min_life, result, damage_only, monarch: m } => {
                (!damage_only || damage)
                    && (!m || monarch == Some(p))
                    && min_life.map_or(true, |x| life >= x)
                    && result.map_or(true, |(c, x)| c.test(life - n, x))
                    && self.trx_pm(player, p, you, src)
            }
            _ => false,
        });
        let mut n = n;
        for (src, i, action) in list {
            if n <= 0 {
                break;
            }
            let o = self.obj(src);
            let (ctl, x) = (o.controller, o.x);
            let ctx = TriggerCtx { amount: n, player: Some(p), ..TriggerCtx::default() };
            match action {
                ReplAction::Prevent => n = 0,
                ReplAction::Modify(a) => n = self.eval_amount(&a, src, ctl, x, &ctx).max(0),
                ReplAction::Instead(ab) => {
                    self.trx_run_replacement(&ab, src, i, ctl, ctx);
                    n = 0;
                }
                _ => {}
            }
        }
        n
    }

    /// 牌手要输掉游戏：有「改为……」就做那件事，不输。
    pub(crate) fn trx_replace_loss(&mut self, p: PlayerId) -> bool {
        let list = self.trx_repls(None, |e, src, you| matches!(e, TrxReplEvent::GameLoss { player } if self.trx_pm(player, p, you, src)));
        for (src, i, action) in list {
            match action {
                ReplAction::Instead(ab) => {
                    let ctl = self.obj(src).controller;
                    self.trx_run_replacement(&ab, src, i, ctl, TriggerCtx { player: Some(p), ..TriggerCtx::default() });
                    return true;
                }
                _ => {}
            }
        }
        false
    }

    /// 这位牌手不能赢得这盘游戏。
    pub(crate) fn trx_win_prevented(&self, p: PlayerId) -> bool {
        self.trx_repls(None, |e, src, you| matches!(e, TrxReplEvent::GameWin { player } if self.trx_pm(player, p, you, src)))
            .iter()
            .any(|(_, _, a)| *a == ReplAction::Prevent)
    }

    /// 翻成面朝上被挡住了。
    pub(crate) fn trx_face_up_prevented(&self, id: ObjectId) -> bool {
        self.trx_repls(None, |e, src, you| matches!(e, TrxReplEvent::TurnFaceUp { card } if self.trx_cm(card, id, you, src)))
            .iter()
            .any(|(_, _, a)| *a == ReplAction::Prevent)
    }

    /// 翻成面朝上的同时要做的事（「翻面时放五个 +1/+1 指示物」）；要问人的排到结算之后。
    pub(crate) fn trx_face_up_updates(&mut self, id: ObjectId) {
        let list = self.trx_repls(Some(id), |e, src, you| matches!(e, TrxReplEvent::TurnFaceUp { card } if self.trx_cm(card, id, you, src)));
        for (src, i, action) in list {
            if let ReplAction::Updated(ab) = action {
                let ctl = self.obj(src).controller;
                self.trx_run_replacement(&ab, src, i, ctl, TriggerCtx { card: Some(id), replaced: Some(id), ..TriggerCtx::default() });
            }
        }
    }

    /// 转化成这一面的同时要做的事（替代写在转化到的那一面上）；要问人的排到结算之后。
    pub(crate) fn trx_transform_updates(&mut self, id: ObjectId) {
        let list = self.trx_repls(Some(id), |e, src, you| matches!(e, TrxReplEvent::Transform { card } if self.trx_cm(card, id, you, src)));
        for (src, i, action) in list {
            if let ReplAction::Updated(ab) = action {
                let ctl = self.obj(src).controller;
                self.trx_run_replacement(&ab, src, i, ctl, TriggerCtx { card: Some(id), replaced: Some(id), ..TriggerCtx::default() });
            }
        }
    }

    /// 贴附到 `to` 上的同时要做的事；要问人的排到结算之后。
    pub(crate) fn trx_attach_updates(&mut self, card: ObjectId, to: ObjectId) {
        let list = self.trx_repls(Some(card), |e, src, you| matches!(e, TrxReplEvent::Attached { card: vc, target } if self.trx_cm(vc, card, you, src) && self.trx_cm(target, to, you, src)));
        for (src, i, action) in list {
            if let ReplAction::Updated(ab) = action {
                let ctl = self.obj(src).controller;
                self.trx_run_replacement(&ab, src, i, ctl, TriggerCtx { card: Some(card), replaced: Some(card), new_card: Some(to), ..TriggerCtx::default() });
            }
        }
    }

    /// 咒语将被反击：有「改为……」（「改为放逐它，你可以施放它」）就做那件事，不反击。替代了返回 true。
    pub(crate) fn trx_replace_counter(&mut self, card: ObjectId) -> bool {
        for src in self.repl_sources(None) {
            let o = self.obj(src);
            let ctl = o.controller;
            let found = self.repls(src).iter().enumerate().find_map(|(i, r)| {
                let (crate::card::ReplEvent::Counter { valid }, ReplAction::Instead(ab)) = (&r.event, &r.action) else { return None };
                let ok = r.zones.contains(&o.zone)
                    && !self.replacing.contains(&(src, i))
                    && valid.as_ref().map_or(true, |v| self.card_matches(v, card, src, ctl))
                    && r.condition.as_ref().map_or(true, |c| self.condition_at(c, src, ctl, o.kicked, o.x, &TriggerCtx { card: Some(card), ..TriggerCtx::default() }));
                ok.then(|| (i, ab.clone()))
            });
            if let Some((i, ab)) = found {
                self.trx_run_replacement(&ab, src, i, ctl, TriggerCtx { card: Some(card), replaced: Some(card), ..TriggerCtx::default() });
                return true;
            }
        }
        false
    }

    /// 从这个永久物上移去这种指示物被挡住了。
    pub(crate) fn trx_counter_removal_prevented(&self, id: ObjectId, kind: &CounterKind) -> bool {
        self.trx_repls(None, |e, src, you| matches!(e, TrxReplEvent::RemoveCounter { card, kind: k } if k.as_ref().map_or(true, |k| k == kind) && self.trx_cm(card, id, you, src)))
            .iter()
            .any(|(_, _, a)| *a == ReplAction::Prevent)
    }

    /// 这位牌手要磨 n 张：套完替代后磨几张。
    pub(crate) fn trx_mill_amount(&self, p: PlayerId, n: i32) -> i32 {
        let mut n = n;
        for (src, _, action) in self.trx_repls(None, |e, src, you| matches!(e, TrxReplEvent::Mill { player } if self.trx_pm(player, p, you, src))) {
            if let ReplAction::Modify(a) = action {
                let o = self.obj(src);
                n = self.eval_amount(&a, src, o.controller, o.x, &TriggerCtx { amount: n, player: Some(p), ..TriggerCtx::default() }).max(0);
            }
        }
        n
    }

    /// 要被消灭：有「改为……」就做那件事，不消灭。
    pub(crate) fn trx_replace_destroy(&mut self, id: ObjectId) -> bool {
        let cant_regen = self.tail_cant_regenerate(id) || self.fxp_no_regen(id);
        let list = self.trx_repls(None, |e, src, you| matches!(e, TrxReplEvent::Destroy { card, regen } if self.trx_cm(card, id, you, src) && !(*regen && cant_regen)));
        for (src, i, action) in list {
            if let ReplAction::Instead(ab) = action {
                let ctl = self.obj(src).controller;
                self.trx_run_replacement(&ab, src, i, ctl, TriggerCtx { card: Some(id), replaced: Some(id), ..TriggerCtx::default() });
                return true;
            }
        }
        false
    }

    /// 「将启动阴谋时，改为……」：套用了就返回 true。替代的内容里先把自己拿掉再启动，不会套第二遍。
    pub(crate) fn trx_replace_set_in_motion(&mut self, p: PlayerId) -> bool {
        let list = self.trx_repls(None, |e, src, you| matches!(e, TrxReplEvent::SetInMotion { player } if self.trx_pm(player, p, you, src)));
        for (src, i, action) in list {
            if let ReplAction::Instead(ab) = action {
                self.trx_run_replacement(&ab, src, i, p, TriggerCtx { player: Some(p), ..TriggerCtx::default() });
                return true;
            }
        }
        false
    }

    /// 时空骰掷出的空白算不算混沌（混沌以太）。
    pub(crate) fn trx_blank_is_chaos(&self, _p: PlayerId) -> bool {
        !self.trx_repls(None, |e, _, _| matches!(e, TrxReplEvent::PlanarBlankIsChaos)).is_empty()
    }

    /// 「如果将时空行走，改为……」：套用了就返回 true（照替代做了，不再时空行走）。
    pub(crate) fn trx_replace_planeswalk(&mut self, p: PlayerId, cause: crate::seat::planechase::WalkCause) -> bool {
        let die = cause == crate::seat::planechase::WalkCause::Die;
        let list = self.trx_repls(None, |e, src, you| matches!(e, TrxReplEvent::Planeswalk { player, die_only } if (!*die_only || die) && self.trx_pm(player, p, you, src)));
        for (src, i, action) in list {
            if let ReplAction::Instead(ab) = action {
                let ctl = self.obj(src).controller;
                self.trx_run_replacement(&ab, src, i, ctl, TriggerCtx { player: Some(p), ..TriggerCtx::default() });
                return true;
            }
        }
        false
    }

    /// 这位牌手掷骰时多掷几颗、去掉最小的几颗（优势）。
    pub(crate) fn trx_dice_advantage(&self, p: PlayerId) -> usize {
        self.trx_repls(None, |e, src, you| matches!(e, TrxReplEvent::RollDice { player } if self.trx_pm(player, p, you, src))).len()
    }

    /// 清空法术力池时，这位牌手没用掉的法术力改成无色。
    /// 清空法术力池时，这位牌手没用掉的法术力改成哪种（颜色下标）。
    pub(crate) fn trx_mana_kept(&self, p: PlayerId) -> Option<usize> {
        let list = self.trx_repls(None, |e, src, you| matches!(e, TrxReplEvent::LoseMana { player, .. } if self.trx_pm(player, p, you, src)));
        let (src, i, _) = list.last()?;
        match &self.repls(*src)[*i].event {
            ReplEvent::Trx(e) => match e.as_ref() {
                TrxReplEvent::LoseMana { into, .. } => Some(*into),
                _ => None,
            },
            _ => None,
        }
    }

    /// 这位牌手的额外回合被跳过。
    pub(crate) fn trx_extra_turn_skipped(&self, p: PlayerId) -> bool {
        !self.trx_repls(None, |e, src, you| matches!(e, TrxReplEvent::ExtraTurn { player } if self.trx_pm(player, p, you, src))).is_empty()
    }

    /// 一次抓 n 张：套完替代后还要抓几张（改成别的事的返回 0）。
    pub(crate) fn trx_draw_cards(&mut self, p: PlayerId, n: i32) -> i32 {
        if n <= 0 {
            return n;
        }
        let list = self.trx_repls(None, |e, src, you| matches!(e, TrxReplEvent::DrawCards { player, number } if self.trx_pm(player, p, you, src) && number.map_or(true, |(c, x)| c.test(n, x))));
        for (src, i, action) in list {
            if let ReplAction::Instead(ab) = action {
                let ctl = self.obj(src).controller;
                self.trx_run_replacement(&ab, src, i, ctl, TriggerCtx { player: Some(p), amount: n, ..TriggerCtx::default() });
                return 0;
            }
        }
        n
    }

    /// 要占卜 n 张：套完改数量的替代后占卜几张。
    pub(crate) fn trx_scry_amount(&self, p: PlayerId, n: i32) -> i32 {
        let mut n = n;
        for (src, _, action) in self.trx_repls(None, |e, src, you| matches!(e, TrxReplEvent::Scry { player } if self.trx_pm(player, p, you, src))) {
            if let ReplAction::Modify(a) = action {
                let o = self.obj(src);
                n = self.eval_amount(&a, src, o.controller, o.x, &TriggerCtx { amount: n, player: Some(p), ..TriggerCtx::default() }).max(0);
            }
        }
        n
    }

    /// 要增殖 n 次：套完替代后增殖几次。
    pub(crate) fn trx_proliferate_times(&self, p: PlayerId, n: i32) -> i32 {
        let mut n = n;
        for (src, _, action) in self.trx_repls(None, |e, src, you| matches!(e, TrxReplEvent::Proliferate { player } if self.trx_pm(player, p, you, src))) {
            if let ReplAction::Modify(a) = action {
                let o = self.obj(src);
                n = self.eval_amount(&a, src, o.controller, o.x, &TriggerCtx { amount: n, player: Some(p), ..TriggerCtx::default() }).max(0);
            }
        }
        n
    }

    /// 要占卜 n 张：有「改为……」就做那件事。
    pub(crate) fn trx_replace_scry(&mut self, p: PlayerId, n: i32) -> bool {
        let list = self.trx_repls(None, |e, src, you| matches!(e, TrxReplEvent::Scry { player } if self.trx_pm(player, p, you, src)));
        for (src, i, action) in list {
            if let ReplAction::Instead(ab) = action {
                let ctl = self.obj(src).controller;
                self.trx_run_replacement(&ab, src, i, ctl, TriggerCtx { player: Some(p), amount: n, ..TriggerCtx::default() });
                return true;
            }
        }
        false
    }

    /// 牌手要得到 n 个这种指示物：套完替代后得几个。
    /// 另外返回放上之后要做的事（来源, 第几条, 异能）。
    pub(crate) fn trx_player_counter_amount(&self, p: PlayerId, kind: &CounterKind, n: i32) -> (i32, Vec<(ObjectId, usize, crate::card::Ability)>) {
        let mut n = n;
        let mut after = Vec::new();
        for (src, i, action) in self.trx_repls(None, |e, src, you| matches!(e, TrxReplEvent::PlayerCounters { player, kind: k } if k.as_ref().map_or(true, |k| k == kind) && self.trx_pm(player, p, you, src))) {
            let (a, then) = match action {
                ReplAction::Modify(a) => (a, None),
                ReplAction::Then(inner, t) => match *inner {
                    ReplAction::Modify(a) => (a, Some(t)),
                    _ => continue,
                },
                _ => continue,
            };
            let o = self.obj(src);
            n = self.eval_amount(&a, src, o.controller, o.x, &TriggerCtx { amount: n, player: Some(p), ..TriggerCtx::default() }).max(0);
            if let Some(t) = then {
                after.push((src, i, t));
            }
        }
        (n, after)
    }

    /// 牌手要付 n 点生命：有「改为……」就做那件事。
    pub(crate) fn trx_replace_pay_life(&mut self, p: PlayerId, n: i32) -> bool {
        let list = self.trx_repls(None, |e, src, you| {
            matches!(e, TrxReplEvent::PayLife { player, amount } if self.trx_pm(player, p, you, src)
                && amount.as_ref().map_or(true, |(c, rhs)| c.test(n, self.eval_amount(rhs, src, you, self.obj(src).x, &TriggerCtx { player: Some(p), amount: n, ..TriggerCtx::default() }))))
        });
        for (src, i, action) in list {
            if let ReplAction::Instead(ab) = action {
                let ctl = self.obj(src).controller;
                self.trx_run_replacement(&ab, src, i, ctl, TriggerCtx { player: Some(p), amount: n, ..TriggerCtx::default() });
                return true;
            }
        }
        false
    }

    /// 牌手要学习：有「改为……」就做那件事（要问人的排到结算之后）。
    pub(crate) fn trx_replace_learn(&mut self, p: PlayerId) -> bool {
        let list = self.trx_repls(None, |e, src, you| matches!(e, TrxReplEvent::Learn { player } if self.trx_pm(player, p, you, src)));
        for (src, i, action) in list {
            if let ReplAction::Instead(ab) = action {
                let ctl = self.obj(src).controller;
                self.trx_run_replacement(&ab, src, i, ctl, TriggerCtx { player: Some(p), ..TriggerCtx::default() });
                return true;
            }
        }
        false
    }

    /// 生物要谋略：有「改为……」就做那件事（要问人的排到结算之后）。
    pub(crate) fn trx_replace_connive(&mut self, c: ObjectId) -> bool {
        let list = self.trx_repls(None, |e, src, you| matches!(e, TrxReplEvent::Connive { card } if self.trx_cm(card, c, you, src)));
        for (src, i, action) in list {
            if let ReplAction::Instead(ab) = action {
                let ctl = self.obj(src).controller;
                self.trx_run_replacement(&ab, src, i, ctl, TriggerCtx { card: Some(c), replaced: Some(c), ..TriggerCtx::default() });
                return true;
            }
        }
        false
    }

    /// 生物要探险：有「改为……」就做那件事（要问人的排到结算之后）。
    pub(crate) fn trx_replace_explore(&mut self, c: ObjectId) -> bool {
        let list = self.trx_repls(None, |e, src, you| matches!(e, TrxReplEvent::Explore { explorer } if self.trx_cm(explorer, c, you, src)));
        for (src, i, action) in list {
            if let ReplAction::Instead(ab) = action {
                let ctl = self.obj(src).controller;
                self.trx_run_replacement(&ab, src, i, ctl, TriggerCtx { card: Some(c), replaced: Some(c), ..TriggerCtx::default() });
                return true;
            }
        }
        false
    }

    /// 重置步骤里要重置：有「改为……」就做那件事，不重置。
    pub(crate) fn trx_untap_replaced(&mut self, id: ObjectId) -> bool {
        let list = self.trx_repls(None, |e, src, you| matches!(e, TrxReplEvent::UntapInstead { card } if self.trx_cm(card, id, you, src)));
        for (src, i, action) in list {
            if let ReplAction::Instead(ab) = action {
                let ctl = self.obj(src).controller;
                self.trx_run_replacement(&ab, src, i, ctl, TriggerCtx { card: Some(id), replaced: Some(id), ..TriggerCtx::default() });
                return true;
            }
        }
        false
    }

    /// 这位牌手要复制咒语 n 次：套完替代后复制几次。
    pub(crate) fn trx_copy_times(&self, p: PlayerId, n: i32) -> i32 {
        let mut n = n;
        for (src, _, action) in self.trx_repls(None, |e, src, you| matches!(e, TrxReplEvent::CopySpell { player } if self.trx_pm(player, p, you, src))) {
            if let ReplAction::Modify(a) = action {
                let o = self.obj(src);
                n = self.eval_amount(&a, src, o.controller, o.x, &TriggerCtx { amount: n, player: Some(p), ..TriggerCtx::default() }).max(0);
            }
        }
        n
    }

    /// 坟场里起作用的进场替代（「只要它在你的坟场里，你的人类进场时多带一个指示物」）的来源。
    pub(crate) fn trx_graveyard_repl_sources(&self) -> Vec<ObjectId> {
        self.players
            .iter()
            .flat_map(|p| p.graveyard.iter().copied())
            .filter(|&id| self.obj(id).def.replacements.iter().any(|r| r.zones.contains(&crate::state::Zone::Graveyard) && matches!(r.event, ReplEvent::Moved { .. } | ReplEvent::Trx(_))))
            .collect()
    }

    /// 这位牌手不会输（这一块写法的「不会发生」）。
    pub(crate) fn trx_loss_prevented(&self, p: PlayerId) -> bool {
        self.trx_repls(None, |e, src, you| matches!(e, TrxReplEvent::GameLoss { player } if self.trx_pm(player, p, you, src)))
            .iter()
            .any(|(_, _, a)| *a == ReplAction::Prevent)
    }
}
