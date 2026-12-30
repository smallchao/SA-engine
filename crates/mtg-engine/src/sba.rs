//! 状态动作（704）：每次有人要拿优先权之前反复检查，直到没有可做的。

use crate::card::{CardType, CounterKind, Keyword, Supertype};
use crate::decision::{Decision, EngineError, Purpose};
use crate::events::Event;
use crate::ids::{ObjectId, PlayerId};
use crate::pipeline::MoveOpts;
use crate::state::{Game, Zone};

impl Game {
    pub(crate) fn check_state_based_actions(&mut self) {
        self.track.sba_checks += 1;
        // 牌的形态那一块（鹏洛客、章节、神授……）先查：神授的要先变回生物，免得被当成没结附的灵气
        while self.game_over.is_none() && self.awaiting.is_none() && (self.loyalty_sync_actions() || self.form_state_actions() || self.state_based_actions_once() || self.kw_state_actions() || self.dungeon_state_actions() || self.commander_state_actions() || self.scheme_state_actions() || self.horde_state_actions() || self.planar_state_actions() || self.objective_state_actions()) {
            self.refresh();
        }
    }

    /// 一轮：所有适用的状态动作同时执行（704.3）。
    fn state_based_actions_once(&mut self) -> bool {
        mtg_meter::bump(mtg_meter::Work::Sba);
        // 新的一轮是新的一次动作（离场回头看的范围，crate::lki）
        self.begin_action();
        // 生命为 0、从空牌库抓牌、十个毒性指示物（704.5a–c）；「你不会输」的替代挡着就不输
        let losers: Vec<PlayerId> = self
            .players
            .iter()
            .filter(|p| {
                use crate::card::replacement::LossReason as R;
                // 军团没有生命，只在牌库与生物都没了时输（crate::seat::horde）
                !p.lost
                    && !self.is_horde(p.id)
                    && ((p.life <= 0 && !self.loss_prevented(p.id, R::LifeZero))
                        || (p.drew_from_empty && !self.loss_prevented(p.id, R::Milled))
                        || (self.poisoned(p.id) && !self.loss_prevented(p.id, R::Other)))
            })
            .map(|p| p.id)
            .collect();

        let mut to_graveyard: Vec<ObjectId> = Vec::new(); // 704.5f 防御力 0、704.5m 灵气
        let mut to_destroy: Vec<ObjectId> = Vec::new(); // 704.5g 致命伤害、704.5h 死触
        let mut unattach: Vec<ObjectId> = Vec::new(); // 704.5n 装备不合法
        let mut annihilate: Vec<(ObjectId, i32)> = Vec::new(); // 704.5q
        // 「致命伤害按力量判定」的静态能力这一轮先取一次：逐个生物去扫全场是平方级（满场两千个永久物时每轮几毫秒）
        let by_power = self.stx_lethal_by_power_statics();
        for &id in &self.battlefield {
            let o = self.obj(id);
            let c = self.chars(id);
            if c.is(CardType::Creature) {
                let t = c.toughness.unwrap_or(0);
                // 「致命伤害按力量判定」（crate::statics）
                let lethal = if self.stx_lethal_by_power_in(&by_power, id) { c.power.unwrap_or(0) } else { t };
                // 「除非单一来源造成的致命伤害标记在它上面，否则不会因致命伤害被消灭」：按本回合各来源分开算
                let marked = if c.has(&Keyword::LethalFromOneSource) { self.single_source_damage(id).min(o.damage) } else { o.damage };
                if t <= 0 {
                    to_graveyard.push(id);
                } else if ((marked >= lethal && marked > 0) || (o.deathtouched && o.damage > 0)) && !c.has(&Keyword::Indestructible) {
                    to_destroy.push(id);
                }
            }
            // 灵气按现在的类别算（变成灵气的永久物、不再是灵气的），结附什么按现在的「结附」异能，没有就看印刷的
            if c.types.has_subtype("Aura") {
                let enchant = c.keywords.iter().find_map(|k| if let Keyword::Enchant(v) = k { Some(v) } else { None }).or(o.def.enchant());
                let legal = o.attached_to.is_some_and(|t| {
                    // 「结附坟场里的生物牌」的灵气贴在坟场里的牌上是合法的（Animate Dead 进场到触发结算之间）
                    (self.is_on_battlefield(t) || self.obj(t).zone == crate::state::Zone::Graveyard && enchant.is_some_and(|v| v.names_zone(crate::state::Zone::Graveyard)))
                        && enchant.is_some_and(|v| self.card_matches(v, t, id, o.controller))
                        && !self.protection_removes(t, id)
                        && !self.stx_cant_attach(id, t)
                }) || (o.attached_to.is_none() && self.aura_on_player_ok(id));
                if !legal {
                    to_graveyard.push(id);
                }
            } else if let Some(t) = o.attached_to {
                // 结附着东西的生物（不再是灵气的触手虫……）解除结附（704.5p）。
                // 武具贴在别人的生物上是合法的（301.5d：渴血之刃贴给对手、被装备的生物换了操控者），只有保护才挡得住
                if c.is(CardType::Creature) || !self.is_on_battlefield(t) || !(self.is_creature(t) || self.fortifies(id, t)) || self.protection_removes(t, id) || self.stx_cant_attach(id, t) {
                    unattach.push(id);
                }
            }
            let plus = o.counters.get(&CounterKind::P1P1).copied().unwrap_or(0);
            let minus = o.counters.get(&CounterKind::M1M1).copied().unwrap_or(0);
            if plus > 0 && minus > 0 {
                annihilate.push((id, plus.min(minus)));
            }
        }
        // 704.5y 同一牌手操控的两个以上角色结附在同一个永久物上：只留时间戳最新的
        let mut roles: Vec<(PlayerId, ObjectId, u64, ObjectId)> = self
            .battlefield
            .iter()
            .filter(|&&id| self.chars(id).types.has_subtype("Role"))
            .filter_map(|&id| self.obj(id).attached_to.map(|t| (self.obj(id).controller, t, self.obj(id).timestamp, id)))
            .collect();
        roles.sort();
        for w in roles.windows(2) {
            if (w[0].0, w[0].1) == (w[1].0, w[1].1) && !to_graveyard.contains(&w[0].3) {
                to_graveyard.push(w[0].3);
            }
        }
        // 704.5k 世界规则：两个以上「世界」永久物时只留时间戳最新的；最新的不止一个就全部进坟场
        let worlds: Vec<(u64, ObjectId)> = self.battlefield.iter().filter(|&&id| self.chars(id).types.has_supertype(crate::card::Supertype::World)).map(|&id| (self.obj(id).timestamp, id)).collect();
        if worlds.len() > 1 {
            let newest = worlds.iter().map(|w| w.0).max().unwrap_or(0);
            let tied = worlds.iter().filter(|w| w.0 == newest).count() > 1;
            for &(t, id) in &worlds {
                if (t != newest || tied) && !to_graveyard.contains(&id) {
                    to_graveyard.push(id);
                }
            }
        }
        // 704.5d 衍生物离开战场后消失。相位离开的不算离开战场（702.26d），照常回来
        let gone_tokens: Vec<ObjectId> = self
            .objects
            .iter()
            .filter(|o| o.token && !matches!(o.zone, Zone::Battlefield | Zone::Gone | Zone::Stack | Zone::PhasedOut))
            // 备法咒语的复制品是例外：永久物已备法期间一直留在放逐区（722.3）
            .filter(|o| !self.kw.prepared_copies.contains_key(&o.id))
            // 军团牌库里的衍生物也是例外
            .filter(|o| !self.horde_library_token(o.id))
            .map(|o| o.id)
            .collect();
        let legend = self.legend_conflict();
        // 死触标记只管「上次检查以来」（704.5h）
        for id in self.battlefield.clone() {
            self.obj_mut(id).deathtouched = false;
        }

        if losers.is_empty() && to_graveyard.is_empty() && to_destroy.is_empty() && unattach.is_empty() && annihilate.is_empty() && gone_tokens.is_empty() && legend.is_none() {
            return false;
        }
        for id in to_graveyard {
            if self.is_on_battlefield(id) {
                let was_creature = self.is_creature(id);
                if let Some(n) = self.move_object(id, Zone::Graveyard, MoveOpts::default()) {
                    if was_creature && self.obj(n).zone == Zone::Graveyard {
                        self.emit(Event::Died { card: id });
                    }
                }
            }
        }
        for id in to_destroy {
            self.destroy(id);
        }
        for id in unattach {
            self.obj_mut(id).attached_to = None;
        }
        for (id, n) in annihilate {
            self.remove_counters(id, CounterKind::P1P1, n);
            self.remove_counters(id, CounterKind::M1M1, n);
        }
        for id in gone_tokens {
            self.remove_from_zone_list(id);
            self.obj_mut(id).zone = Zone::Gone;
        }
        if let Some((player, options)) = legend {
            self.awaiting = Some(Decision::PickCards { player, source: None, purpose: Purpose::LegendKeep, options, min: 1, max: 1 });
        }
        // 身份局：这一批一起出局，全倒下了再判胜负（crate::seat::identity）
        self.treachery_batch(true);
        for p in losers {
            self.lose(p);
        }
        self.treachery_batch(false);
        if self.is_treachery() && self.game_over.is_none() {
            if let Some(winners) = self.winners_if_over() {
                self.emit(Event::GameOver { winners: winners.clone() });
                self.game_over = Some(winners);
            }
        }
        true
    }

    /// 传奇规则（704.5j）：同一牌手操控两个以上同名传奇永久物时，留一个。
    fn legend_conflict(&self) -> Option<(PlayerId, Vec<ObjectId>)> {
        for &id in &self.battlefield {
            let c = self.chars(id);
            if !c.types.has_supertype(Supertype::Legendary) || self.stx_ignores_legend_rule(id) {
                continue;
            }
            let ctl = self.obj(id).controller;
            let same: Vec<ObjectId> = self
                .battlefield
                .iter()
                .copied()
                .filter(|&o| self.obj(o).controller == ctl && self.chars(o).types.has_supertype(Supertype::Legendary) && self.share_name(self.chars(o), c) && !self.stx_ignores_legend_rule(o))
                .collect();
            if same.len() > 1 {
                return Some((ctl, same));
            }
        }
        None
    }

    pub(crate) fn answer_legend_rule(&mut self, options: &[ObjectId], keep: Vec<ObjectId>) -> Result<(), EngineError> {
        let [k] = keep.as_slice() else { return Err(EngineError::Illegal("传奇规则要恰好留一个".into())) };
        if !options.contains(k) {
            return Err(EngineError::Illegal("只能从同名传奇里留".into()));
        }
        self.awaiting = None;
        for &o in options {
            if o != *k {
                self.move_object(o, Zone::Graveyard, MoveOpts::default());
            }
        }
        Ok(())
    }

    pub(crate) fn lose(&mut self, p: PlayerId) {
        // 队友一起输时可能已经输了
        if self.player(p).lost {
            return;
        }
        // 「如果你将输掉这盘游戏，改为……」（crate::triggers::params）
        if self.trx_replace_loss(p) {
            return;
        }
        self.player_mut(p).lost = true;
        self.emit(Event::PlayerLost { player: p });
        self.treachery_on_lost(p);
        // 队伍：双头巨人一人输全队输（810.8a）；魔王对局里英雄各输各的，队友接着打（904）
        let separate = self.seat.archenemy.is_some() || self.seat.separate_losses;
        let mates = if separate { vec![] } else { self.teammates(p) };
        if !separate {
            self.team_loses_with(p);
        }
        if let Some(winners) = self.winners_if_over().filter(|_| !self.treachery_batching()) {
            // 故事关卡：赢的那一刻还要满足关卡要求，不满足改判（crate::objectives）
            let winners = self.objectives_gate(winners);
            self.emit(Event::GameOver { winners: winners.clone() });
            self.game_over = Some(winners);
            return;
        }
        // 多人局：他拥有的牌离开对局、他操控的放逐（800.4a），优先权交给下一位
        self.player_leaves(p);
        for m in mates {
            self.player_leaves(m);
        }
        if self.priority == Some(p) {
            self.priority = Some(self.next_in_turn_order(p));
            self.passes = 0;
        }
    }
}
