//! 「你可以从某区施放／使用……」（MayPlay）：谁能用、每回合几次、改付什么、闪现、任意类型法术力。
//!
//! 施放方式分两种：`Permitted` 是靠许可从别的区照法术力费用施放；`PermitCost` 是许可给的费用办法
//! （不付法术力费用、付生命、付 {0}……），手里的牌也能用。好几条许可都能用时由施放者选（`Choices::permit`），
//! 没指定时免费的优先，其次按来源时间戳。

use crate::card::statics::restrictions::{MayPlayExt, PermitCost, PermitWho};
use crate::card::{Cost, CostPart, StaticDef};
use crate::decision::{AltCast, Choices};
use crate::ids::{ObjectId, PlayerId};
use crate::mana::{ManaCost, Shard};
use crate::state::{Game, Zone};

/// 一条此刻对这张牌起作用的许可。
#[derive(Clone, Debug)]
pub(crate) struct Permit {
    pub source: ObjectId,
    pub key: usize,
    pub free: bool,
    pub extra: Option<Cost>,
    pub ext: MayPlayExt,
}

impl Permit {
    fn gives_cost(&self) -> bool {
        self.free || self.ext.alt.is_some()
    }
}

impl Game {
    /// 这位牌手此刻对这张牌可以用的全部许可。`spell`：是当咒语施放（下地时不看 ValidAfterStack）。
    pub(crate) fn stx_permits(&self, player: PlayerId, card: ObjectId, spell: bool) -> Vec<Permit> {
        // 只许用某种办法施放的另算（stx_way_permitted）
        self.stx_permits_all(player, card, spell).into_iter().filter(|p| p.ext.way.is_none()).collect()
    }

    /// 这张牌此刻在它所在的区能不能用这种办法施放（「你可以用它的闪击异能从坟场施放它」）。
    pub(crate) fn stx_way_permitted(&self, card: ObjectId, way: crate::card::statics::restrictions::PermitWay) -> bool {
        let owner = self.obj(card).owner;
        self.obj(card).zone != Zone::Hand && self.stx_permits_all(owner, card, true).iter().any(|p| p.ext.way == Some(way))
    }

    /// 这样施放完进坟场改为放逐（ReplaceGraveyard$ Exile）。
    pub(crate) fn stx_permit_exile(&self, player: PlayerId, card: ObjectId, choices: &Choices) -> bool {
        self.stx_select_way(player, card, choices).is_some_and(|p| p.ext.exile_after)
    }

    fn stx_permits_all(&self, player: PlayerId, card: ObjectId, spell: bool) -> Vec<Permit> {
        let o = self.obj(card);
        let zone = o.zone;
        let mut out = Vec::new();
        let mut consider = |s: ObjectId, key: usize, st: &crate::card::StaticAbility, own: bool| {
            let StaticDef::MayPlay { valid, zones, free, extra, ext } = &st.def else { return };
            if !zones.contains(&zone) || !self.static_condition_ok(st, s) {
                return;
            }
            let ctl = self.obj(s).controller;
            let who_ok = if own {
                o.owner == player
            } else {
                match ext.who {
                    PermitWho::Controller => ctl == player,
                    PermitWho::CardOwner => o.owner == player,
                    PermitWho::Active => self.active == player,
                    // 放逐它的人记在「面朝下时谁能看」里（Dig 的 DefinedExiler）
                    PermitWho::Exiler => self.tail.face_down.get(&card).is_some_and(|w| w.first() == Some(&player)),
                    PermitWho::Any => true,
                }
            };
            if !who_ok || !self.card_matches(valid, card, s, ctl) {
                return;
            }
            // CR 305.9：下地是特殊动作而非施放咒语，带额外施放费用（RaiseCost$，如路西斯王子诺克提斯）、
            // ValidSA$ Spell、MayPlayWithFlash$ 或指定施放方式的许可只能施放咒语，不能用来下地。
            // ValidAfterStack$ Spell.* 只约束施放的咒语，下地不看：灾祸卜算师格拉布「可以从牌库顶使用地，
            // 以及施放法术力值 4 或更多的咒语」是同一条许可，地照样能下（照 Forge 的 MayPlay）
            if !spell && (ext.spells_only || extra.is_some() || ext.flash || ext.way.is_some()) {
                return;
            }
            if let Some(v) = ext.spell.as_ref().filter(|_| spell) {
                let _try = crate::faces::CastingTry::listing(card);
                // 费用里有 X 的：没在按某个 X 校验时（列哪些牌能施放）只要有一个 X 合格就算；真施放时按选的 X 判（check_cast_full）
                let fits = if o.def.mana_cost.x > 0 && crate::faces::casting_x(card).is_none() {
                    [0, crate::casting::announce::X_MAX].into_iter().any(|x| {
                        let _x = crate::faces::CastingX::enter(card, x);
                        self.card_matches(v, card, s, ctl)
                    })
                } else {
                    self.card_matches(v, card, s, ctl)
                };
                if !fits {
                    return;
                }
            }
            if let Some(n) = ext.limit {
                let used = self.stx.permit_used.iter().filter(|u| u.0 == s && u.1 == key && u.2 == self.turn).count() as u32;
                if used >= n {
                    return;
                }
            }
            out.push(Permit { source: s, key, free: *free, extra: extra.clone(), ext: (**ext).clone() });
        };
        for s in self.ability_sources() {
            let so = self.obj(s);
            for (i, st) in so.def.statics.iter().enumerate() {
                consider(s, i, st, false);
            }
            for (j, g) in self.chars(s).granted.iter().enumerate() {
                if let crate::card::activated::Granted::Static(st) = g {
                    consider(s, 10_000 + j, st, false);
                }
            }
        }
        // 这张牌自己的「你可以从坟场施放它」
        for (i, st) in o.def.statics.iter().enumerate().filter(|(_, st)| st.anywhere) {
            consider(card, i, st, true);
        }
        // 不在战场上时被给了「你可以从坟场施放它」（crate::statics 的区里改动）
        if zone != Zone::Battlefield {
            for (j, g) in self.chars(card).granted.iter().enumerate() {
                if let crate::card::activated::Granted::Static(st) = g {
                    consider(card, 20_000 + j, st, true);
                }
            }
        }
        out
    }

    /// 别的永久物此刻给这位牌手的、能施放这张牌的许可：(来源, 来源上第几条静态异能)。
    /// 界面在这张牌的详情里写出许可原文（异见晨华师：「……还须从由你操控的生物上移去总共三个指示物」），
    /// 额外费用、时机限制都在那句话里；被赋予的静态异能（编号 ≥ 10000）没有自己的牌文行，不列
    pub fn play_permits(&self, player: PlayerId, card: ObjectId) -> Vec<(ObjectId, usize)> {
        let mut out: Vec<(ObjectId, usize)> = self.stx_permits(player, card, true).into_iter().filter(|p| p.source != card && p.key < 10_000).map(|p| (p.source, p.key)).collect();
        out.dedup();
        out
    }

    /// 许可施放时算谁施放：主人能用就是主人，不然是第一位能用的牌手（偷来的牌）。
    pub(crate) fn stx_caster(&self, card: ObjectId) -> PlayerId {
        // 正在算某位牌手的这次施放：就是他。主人和别人都有许可时（记忆皿让主人能用、疯帽小丑让你也能用），
        // 不能一律当成主人施放，不然别人的那条许可永远用不上
        if let Some(p) = crate::track::casting_player(card) {
            return p;
        }
        let owner = self.obj(card).owner;
        if !self.stx_permits(owner, card, true).is_empty() {
            return owner;
        }
        self.players.iter().map(|p| p.id).find(|&p| !self.stx_permits(p, card, true).is_empty()).unwrap_or(owner)
    }

    /// 用这种施放方式（`Permitted`／`PermitCost`）时用的是哪一条许可；`want`＝施放者选的那条许可的来源。
    pub(crate) fn stx_select(&self, player: PlayerId, card: ObjectId, alt: Option<AltCast>, want: Option<ObjectId>) -> Option<Permit> {
        let mut permits = self.stx_permits(player, card, true);
        // 本来就能从那里施放的只有自己的手（别人手里的牌要靠许可给的区，Sen Triplets）
        let o = self.obj(card);
        let normal_zone = self.cast_zone(card) == Zone::Hand && o.owner == player;
        // 区许可要在挑来源之前看：龙笑号只给「付 {0}」，从放逐区施放的许可是另一条（冲脸放逐那条、冒险……）
        let zone_ok = normal_zone || permits.iter().any(|p| !p.ext.no_zone) || (o.zone == Zone::Exile && o.form.on_adventure && o.owner == player);
        if !zone_ok {
            return None;
        }
        if let Some(src) = want {
            permits.retain(|p| p.source == src);
        }
        match alt {
            Some(AltCast::Permitted) if !normal_zone => permits.into_iter().find(|p| !p.ext.no_zone && !p.gives_cost()),
            Some(AltCast::PermitCost) => {
                let mut c: Vec<Permit> = permits.into_iter().filter(|p| p.gives_cost()).collect();
                c.sort_by_key(|p| (!p.free, self.obj(p.source).timestamp));
                c.into_iter().next()
            }
            _ => None,
        }
    }

    /// 按这种施放办法选许可：选了另一面（历险、模态双面牌背面……）时，许可认不认按那一面判（crate::faces 的 cast_view）。
    pub(crate) fn stx_select_way(&self, player: PlayerId, card: ObjectId, choices: &Choices) -> Option<Permit> {
        let alt = self.stx_way_alt(player, card, choices)?;
        self.cast_view(card, choices).stx_select(player, card, Some(alt), choices.permit)
    }

    /// 这样施放算哪种许可施放；不靠许可的返回 None。
    /// 许可只管「能从那里施放」，付哪种费用照样由施放者选（601.2b）：不限区的替代费用（除灭付 4 命、超载、呼魂……）
    /// 和神授借许可施放时，许可照「许可施放」挑。
    pub(crate) fn stx_way_alt(&self, player: PlayerId, card: ObjectId, choices: &Choices) -> Option<AltCast> {
        match choices.alt {
            Some(a @ (AltCast::Permitted | AltCast::PermitCost)) => Some(a),
            // 跃迁、历险放逐后主人本来就能施放，不用（也不耗）别的许可
            Some(a) if self.alt_by_permit(card, a) && !self.own_exile_cast(card, player) => Some(AltCast::Permitted),
            None if choices.bestow && self.off_zone(card) && !self.stx_way_permitted(card, crate::card::statics::restrictions::PermitWay::Bestow) => Some(AltCast::Permitted),
            _ => None,
        }
    }

    /// 许可写的「还须另付……」：选了别的替代费用也照样要付（118.9d）。
    pub(crate) fn stx_plus_permit_extra(&self, card: ObjectId, permit: Option<ObjectId>, mut cost: Cost) -> Cost {
        if let Some(extra) = self.stx_select(self.stx_caster(card), card, Some(AltCast::Permitted), permit).and_then(|p| p.extra) {
            cost.mana = cost.mana.plus(&extra.mana);
            cost.parts.extend(extra.parts);
        }
        cost
    }

    /// 这次施放靠的许可来自谁（效果对象算到它的来源上）；不是靠许可施放的返回 None。
    pub(crate) fn cast_permit_host(&self, player: PlayerId, card: ObjectId, choices: &Choices) -> Option<ObjectId> {
        let p = self.stx_select_way(player, card, choices)?;
        Some(if p.source == card { card } else { self.effect_host(p.source) })
    }

    /// 这张牌在这个区能用的许可施放方式。
    pub(crate) fn stx_permit_alts(&self, card: ObjectId) -> Vec<AltCast> {
        let caster = self.stx_caster(card);
        [AltCast::Permitted, AltCast::PermitCost].into_iter().filter(|&a| self.stx_select(caster, card, Some(a), None).is_some()).collect()
    }

    /// 这种许可施放方式能用的各条许可的来源（不止一条时列举让施放者选）。
    pub(crate) fn stx_permit_sources(&self, card: ObjectId, alt: AltCast) -> Vec<ObjectId> {
        let caster = self.stx_caster(card);
        let mut out: Vec<ObjectId> = self.stx_permits(caster, card, true).into_iter().map(|p| p.source).collect();
        out.sort();
        out.dedup();
        out.retain(|&s| self.stx_select(caster, card, Some(alt), Some(s)).is_some());
        out
    }

    /// 许可施放要从哪个区、付什么。
    pub(crate) fn stx_permit_cost(&self, card: ObjectId, alt: AltCast, want: Option<ObjectId>) -> Option<(Zone, Cost)> {
        let o = self.obj(card);
        let p = self.stx_select(self.stx_caster(card), card, Some(alt), want)?;
        let mv = o.def.mana_cost.mana_value();
        let mut cost = if p.free {
            Cost::default()
        } else {
            match &p.ext.alt {
                None => Cost { mana: o.def.mana_cost.clone(), ..Cost::default() },
                Some(PermitCost::Cost(c)) => c.clone(),
                Some(PermitCost::LifeMv) => Cost { parts: vec![CostPart::PayLife(mv)], ..Cost::default() },
                Some(PermitCost::GenericMv) => Cost { mana: ManaCost { generic: mv, ..ManaCost::default() }, ..Cost::default() },
            }
        };
        if let Some(extra) = p.extra {
            cost.mana = cost.mana.plus(&extra.mana);
            cost.parts.extend(extra.parts);
        }
        Some((o.zone, cost))
    }

    /// 许可施放的是别人的牌时，也算合法的施放者。
    pub(crate) fn stx_foreign_ok(&self, player: PlayerId, card: ObjectId, choices: &Choices) -> bool {
        self.stx_select_way(player, card, choices).is_some()
    }

    /// 别的牌手的手牌、坟场、放逐区、牌库顶里，这位牌手有许可施放的牌。
    pub(crate) fn stx_foreign_zoned(&self, player: PlayerId) -> Vec<(ObjectId, Zone)> {
        let mut out = Vec::new();
        if !self.stx_any_foreign_permit() {
            return out;
        }
        for q in self.players.iter().filter(|q| q.id != player) {
            let zoned = q.hand.iter().map(|c| (*c, Zone::Hand)).chain(q.graveyard.iter().map(|c| (*c, Zone::Graveyard))).chain(q.exile.iter().map(|c| (*c, Zone::Exile))).chain(q.library.last().map(|c| (*c, Zone::Library)));
            for (c, z) in zoned {
                if self.stx_permits(player, c, true).iter().any(|p| !p.ext.no_zone) {
                    out.push((c, z));
                }
            }
        }
        out
    }

    /// Shaman's Trance：别的牌手坟场里的牌，当作在你自己的坟场里（返照、脱离、重走这些从坟场施放的办法照用）。
    pub(crate) fn trance_zoned(&self, player: PlayerId) -> Vec<(ObjectId, Zone)> {
        if !self.player_has(player, &crate::card::Keyword::ShamansTrance) {
            return vec![];
        }
        self.players.iter().filter(|q| q.id != player).flat_map(|q| q.graveyard.iter().map(|c| (*c, Zone::Graveyard))).collect()
    }

    /// 这张牌是不是别人坟场里、被 Shaman's Trance 当作自己坟场里的。
    pub(crate) fn trance_card(&self, player: PlayerId, card: ObjectId) -> bool {
        self.obj(card).zone == Zone::Graveyard && self.obj(card).owner != player && self.player_has(player, &crate::card::Keyword::ShamansTrance)
    }

    /// 这张牌换一面施放时值不值得去问许可：场上有许可类静态能力，或这张牌自己带着（被给了）许可。
    pub(crate) fn stx_any_permit_for(&self, card: ObjectId) -> bool {
        let may_play = |st: &crate::card::StaticAbility| matches!(st.def, StaticDef::MayPlay { .. });
        self.obj(card).card.faces.iter().chain(std::iter::once(&self.obj(card).card)).any(|f| f.statics.iter().any(may_play))
            || self.chars(card).granted.iter().any(|g| matches!(g, crate::card::activated::Granted::Static(st) if may_play(st)))
            || self.stx_any_foreign_permit()
    }

    /// 场上有没有许可类静态能力（省得每次扫别人的区）。
    fn stx_any_foreign_permit(&self) -> bool {
        self.ability_sources().into_iter().any(|s| {
            self.obj(s).def.statics.iter().any(|st| matches!(st.def, StaticDef::MayPlay { .. }))
                || self.chars(s).granted.iter().any(|g| matches!(g, crate::card::activated::Granted::Static(st) if matches!(st.def, StaticDef::MayPlay { .. })))
        })
    }

    /// 许可给的闪现（「你可以如同它有闪现一般施放」）。
    pub(crate) fn stx_permit_flash(&self, player: PlayerId, card: ObjectId, choices: &Choices) -> bool {
        self.stx_select_way(player, card, choices).is_some_and(|p| p.ext.flash)
    }

    /// 「可以用任意类型的法术力支付」：有色与无色要求都当通用。
    pub(crate) fn stx_adjust_mana(&self, player: PlayerId, card: ObjectId, choices: &Choices, mana: &mut ManaCost) {
        // 「少于三点的按三点付」
        self.stx_min_cost(card, choices.x, mana);
        let way = self.stx_way_alt(player, card, choices);
        let permitted = way.is_some();
        let selected = way.and_then(|a| self.stx_select(player, card, Some(a), choices.permit));
        let via = selected.as_ref().map(|p| p.source);
        if selected.as_ref().is_some_and(|p| p.ext.snow_any) {
            mana.snow_any = true;
        }
        let any = permitted
            && (selected.is_some_and(|p| p.ext.any_mana)
                // 费用办法那条不管颜色时，看有没有给「任意类型」的区许可
                || self.stx_permits(player, card, true).iter().any(|p| p.ext.any_mana && !p.ext.no_zone));
        // 「你可以如同任意颜色的法术力一般使用法术力」（ManaConvert）
        let conv = self.stx_mana_convert(player, card, true, via);
        if any || conv == Some(true) {
            stx_any_mana(mana, true);
        } else if conv == Some(false) {
            stx_any_mana(mana, false);
        }
        self.stx_color_convert(player, card, true, via, mana);
    }
}

/// 有色（`colorless`：连无色）要求都当通用。菲瑞克西亚符号留着（还能付生命）。
pub(crate) fn stx_any_mana(mana: &mut ManaCost, colorless: bool) {
    {
        let mut generic = mana.generic + mana.colored.iter().sum::<u32>() + if colorless { mana.colorless } else { 0 };
        let mut keep = Vec::new();
        for s in &mana.shards {
            match s {
                Shard::Phyrexian(_) | Shard::PhyrexianHybrid(..) => keep.push(*s),
                _ => generic += 1,
            }
        }
        *mana = ManaCost { generic, colored: [0; 5], colorless: if colorless { 0 } else { mana.colorless }, shards: keep, ..mana.clone() };
    }
}

impl Game {

    /// 施放成功：记下用掉的有次数限制的许可。
    pub(crate) fn stx_note_cast(&mut self, player: PlayerId, card: ObjectId, choices: &Choices) {
        let Some(p) = self.stx_select_way(player, card, choices) else { return };
        if p.ext.limit.is_some() {
            let turn = self.turn;
            self.stx.permit_used.retain(|u| u.2 == turn);
            self.stx.permit_used.push((p.source, p.key, turn));
        }
    }

    /// 从手以外的区下这张地靠的是哪条许可；从手里下的不靠许可。
    pub(crate) fn stx_land_permit(&self, player: PlayerId, card: ObjectId) -> Option<Permit> {
        if self.obj(card).zone == Zone::Hand {
            return None;
        }
        if self.land_face(card) != crate::faces::EnterAs::Back {
            self.stx_permits(player, card, false).into_iter().find(|p| !p.ext.no_zone)
        } else {
            self.cast_view(card, &Choices { face: Some(0), ..Choices::default() })
                .stx_permits(player, card, false)
                .into_iter()
                .find(|p| !p.ext.no_zone)
        }
    }

    /// 靠许可从非手牌区下地成功（如愿望术从备牌下地）：记下用掉的有次数限制的许可（MayPlayLimit$）。
    pub(crate) fn stx_note_land(&mut self, player: PlayerId, card: ObjectId) {
        if let Some(p) = self.stx_land_permit(player, card).filter(|p| p.ext.limit.is_some()) {
            let turn = self.turn;
            self.stx.permit_used.retain(|u| u.2 == turn);
            self.stx.permit_used.push((p.source, p.key, turn));
        }
    }

    /// 从别的区下地的许可（不看只给费用办法的）。
    pub(crate) fn stx_may_play(&self, player: PlayerId, card: ObjectId, spell: bool) -> Option<bool> {
        self.stx_permits(player, card, spell).into_iter().find(|p| !p.ext.no_zone).map(|p| p.free)
    }

    /// 这张牌能不能靠许可当地下。正面是咒语、背面是地的模态双面牌只看地那一面（官方裁定：合不合法只看使用的那一面；
    /// 「你可以从牌库顶使用地」能下它的背面，「你可以从牌库顶施放生物咒语」不能）。
    pub(crate) fn stx_may_play_land(&self, player: PlayerId, card: ObjectId) -> bool {
        if self.land_face(card) != crate::faces::EnterAs::Back {
            return self.stx_may_play(player, card, false).is_some();
        }
        self.stx_any_permit_for(card) && self.cast_view(card, &Choices { face: Some(0), ..Choices::default() }).stx_may_play(player, card, false).is_some()
    }
}

impl Game {
    /// 这张牌自己的「不能被施放」（在任何区都起作用，EffectZone$ All）。
    pub(crate) fn stx_own_cant_cast(&self, player: PlayerId, card: ObjectId) -> bool {
        if self.obj(card).zone == Zone::Battlefield {
            return false;
        }
        let from = self.obj(card).zone;
        self.obj(card).def.statics.iter().filter(|st| st.anywhere && self.static_condition_ok(st, card)).any(|st| match &st.def {
            StaticDef::CantBeCast { valid, caster } => self.card_matches(valid, card, card, player) && caster.as_ref().map_or(true, |v| self.player_matches_from(v, player, player, Some(card))),
            // 「不能从这些区施放」
            StaticDef::Stx(b) => matches!(&**b, crate::card::statics::restrictions::StxStatic::CantCast { valid, origin: Some(z), .. } if z.contains(&from) && self.card_matches(valid, card, card, player)),
            _ => false,
        })
    }
}
