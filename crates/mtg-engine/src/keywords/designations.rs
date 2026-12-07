//! 关键字带来的牌手标记：城市的祝福（晋升 702.131）、不朽传说（传颂），
//! 以及攻防互换（613.4d）、预备（打出它的咒语的复制品）。速度（发动引擎）在 crate::seat。
//!
//! 这几样一旦得到就一直有，不随来源离场而消失，所以记在局面上而不是对象上。

use mtg_meter::HashMap;
use std::sync::Arc;

use crate::card::keyword::additions::KwEffect;
use crate::card::{CardType, Keyword, Supertype};
use crate::decision::Choices;
use crate::ids::{ObjectId, PlayerId};
use crate::statics::layers::Characteristics;
use crate::state::{Game, StackItem, Zone};

impl Game {
    /// 晋升在永久物上是静止式异能（702.131c）：「任何时候」操控十个永久物就得到，不等状态检查。
    /// 所以结算中途（豹猫群先派一只猫凑够十个，接着问「如果你有城市的祝福」）也要当场算上。
    pub fn has_city_blessing(&self, p: PlayerId) -> bool {
        self.kw.blessed.contains(&p) || self.ascend_live(p)
    }

    /// 此刻 p 操控着有晋升的永久物、且永久物够十个（还没记进 `blessed` 的那一瞬）。
    fn ascend_live(&self, p: PlayerId) -> bool {
        self.ascend_ok(p)
            && self.permanents_of(p).into_iter().any(|id| {
                let c = self.characteristics(id);
                !c.abilities_removed && c.has(&Keyword::Ascend)
            })
    }

    pub fn has_enduring_story(&self, p: PlayerId) -> bool {
        self.kw.enduring.contains(&p)
    }

    fn ascend_ok(&self, p: PlayerId) -> bool {
        self.permanents_of(p).len() >= 10
    }

    /// 这一块在状态检查时顺带做的：有晋升的永久物、有传颂的永久物。改了什么返回 true。
    pub(crate) fn kw_state_actions(&mut self) -> bool {
        self.prepare_sync();
        // 太空雕塑家：没分扇区的生物由操控者分（keywords/sectors.rs）
        if self.sector_state_actions() {
            return true;
        }
        let mut changed = false;
        for id in self.battlefield.clone() {
            let c = self.characteristics(id);
            if c.abilities_removed {
                continue;
            }
            let p = self.obj(id).controller;
            if c.has(&Keyword::Ascend) && !self.kw.blessed.contains(&p) && self.ascend_ok(p) {
                self.kw.blessed.push(p);
                changed = true;
            }
            if c.has(&Keyword::Storied) && !self.has_enduring_story(p) {
                let n = self
                    .permanents_of(p)
                    .into_iter()
                    .filter(|&x| {
                        let xc = self.chars(x);
                        xc.is(CardType::Artifact) || xc.types.has_supertype(Supertype::Legendary) || xc.types.has_subtype("Saga")
                    })
                    .count();
                if n >= 3 {
                    self.kw.enduring.push(p);
                    changed = true;
                }
            }
        }
        changed
    }

    /// 结算里的晋升（瞬间、法术上的）。
    pub(crate) fn exec_designation(&mut self, k: &KwEffect, item: &StackItem) {
        if let KwEffect::Ascend = k {
            let p = item.controller;
            if !self.kw.blessed.contains(&p) && self.ascend_ok(p) {
                self.kw.blessed.push(p);
            }
        }
    }

    /// 7d：攻防互换，每个都换一次（613.4d）。
    pub(crate) fn switch_pt(&self, cur: &mut HashMap<ObjectId, Characteristics>) {
        for c in cur.values_mut() {
            let n = c.keywords.iter().filter(|k| **k == Keyword::SwitchPt).count();
            if n % 2 == 1 {
                if let (Some(p), Some(t)) = (c.power, c.toughness) {
                    c.power = Some(t);
                    c.toughness = Some(p);
                }
            }
        }
    }

    // ---------- 预备 ----------
    //
    // 永久物已备法期间，它那张咒语的复制品一直待在主人的放逐区（722.3、704.5e 的例外）：只有备法那一半的特征，
    // 由来源永久物此刻的操控者施放（722.3c）。永久物撤法、离开战场、跃离时复制品消失；再备法、跃回时重新派出。
    // 复制品不是牌（205.2c）：对象的区是放逐区，但不进 `Player::exile`，规则里数牌、挑牌的地方都看不到它。

    /// 这个对象是备法咒语的复制品时，它的来源永久物。
    pub fn prepared_source(&self, copy: ObjectId) -> Option<ObjectId> {
        self.kw.prepared_copies.get(&copy).copied()
    }

    /// 这个已备法的永久物放在放逐区的那份复制品。
    pub fn prepared_copy_of(&self, permanent: ObjectId) -> Option<ObjectId> {
        self.kw.prepared_copies.iter().find(|(_, &src)| src == permanent).map(|(&copy, _)| copy)
    }

    /// 这位牌手放逐区里的备法复制品（按主人算，不看谁能施放）。界面单独画，不算进放逐区的牌数。
    pub fn prepared_copies_of(&self, owner: PlayerId) -> Vec<ObjectId> {
        self.kw.prepared_copies.keys().copied().filter(|&c| self.obj(c).owner == owner).collect()
    }

    /// 这份复制品此刻归谁施放：来源永久物的操控者；来源失去所有异能时谁也施放不了。
    pub fn prepared_caster(&self, copy: ObjectId) -> Option<PlayerId> {
        let src = self.prepared_source(copy)?;
        (self.obj(src).zone == Zone::Battlefield && !self.chars(src).abilities_removed).then(|| self.obj(src).controller)
    }

    /// 这位牌手此刻能施放的备法复制品。
    pub(crate) fn prepared_casts(&self, player: PlayerId) -> Vec<(ObjectId, Choices)> {
        self.kw.prepared_copies.keys().copied().filter(|&c| self.prepared_caster(c) == Some(player)).map(|c| (c, Choices::default())).collect()
    }

    /// 该有复制品的永久物：在战场上（跃离的不算）、已备法、面朝上、牌上有备法咒语。
    fn wants_prepared_copy(&self, id: ObjectId) -> bool {
        let o = self.obj(id);
        o.zone == Zone::Battlefield && o.ext.prepared && !o.form.face_down && o.card.layout == crate::card::Layout::Prepare
    }

    /// 把放逐区里的复制品和战场对齐：该有的派出，不该有的消失。状态检查时做，备法状态一变也马上做。
    pub fn prepare_sync(&mut self) {
        let stale: Vec<ObjectId> = self.kw.prepared_copies.iter().filter(|(&copy, &src)| self.obj(copy).zone != Zone::Exile || !self.wants_prepared_copy(src)).map(|(&copy, _)| copy).collect();
        for copy in stale {
            self.kw.prepared_copies.remove(&copy);
            if self.obj(copy).zone == Zone::Exile {
                self.obj_mut(copy).zone = Zone::Gone;
            }
        }
        if !self.kw.prepared_cast_from.is_empty() {
            let gone: Vec<ObjectId> = self.kw.prepared_cast_from.keys().copied().filter(|&s| self.obj(s).zone != Zone::Stack).collect();
            for s in gone {
                self.kw.prepared_cast_from.remove(&s);
            }
        }
        if !self.battlefield.iter().any(|&id| self.obj(id).ext.prepared) {
            return;
        }
        for id in self.battlefield.clone() {
            if !self.wants_prepared_copy(id) || self.prepared_copy_of(id).is_some() {
                continue;
            }
            let o = self.obj(id);
            let owner = o.owner;
            let Some(spell): Option<Arc<crate::card::CardDef>> = o.card.faces.first().cloned() else { continue };
            let copy = self.create_card(owner, spell, Zone::Exile);
            self.remove_from_zone_list(copy);
            self.obj_mut(copy).token = true;
            self.kw.prepared_copies.insert(copy, id);
        }
    }

    /// 施放备法复制品：来源永久物撤法，这份复制品交给施放者拿上堆叠（离开堆叠就消失，和别的咒语复制品一样）。
    pub(crate) fn prepare_cast(&mut self, copy: ObjectId, player: PlayerId) -> Option<ObjectId> {
        let permanent = self.kw.prepared_copies.remove(&copy)?;
        self.obj_mut(permanent).ext.prepared = false;
        self.emit(crate::events::Event::PreparedChanged { card: permanent, on: false });
        self.obj_mut(copy).controller = player;
        Some(permanent)
    }

    /// 堆叠上这个咒语是备法复制品时，施放它的那份来源永久物（可能已经离场）。
    pub fn prepared_cast_source(&self, spell: ObjectId) -> Option<ObjectId> {
        self.kw.prepared_cast_from.get(&spell).copied().filter(|_| self.obj(spell).zone == Zone::Stack)
    }
}
