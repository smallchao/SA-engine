//! 最后已知信息（608.2h、603.10）与「同一次动作」。
//!
//! 换区时旧对象不删：编号留着，特征缓存留着离场前最后一份（crate::statics::layers），这就是最后已知信息。
//! 这里管跟它配套、以前散在各处临时补的几件事：
//!
//! - 新旧编号双向可查：新对象记着 `moved_from`，不再扫一遍全部对象倒找旧编号。
//! - 同一次动作（603.10a 回头看的范围）：一次动作＝一轮状态动作，或结算推进到的一个节点。
//!   这次动作里先离场的永久物，对后面同时离场的那些仍算在战场上（艾维欣和熊一起死）；
//!   刚离场的牌对这次动作的离场事件还不在坟场（聚骨场祸害自己死不触发）。
//!   替代效果的「改为」、当场执行的异能、回答问题后接着做都在动作中途，不开新动作：
//!   以前每次执行节点都清空，安息之地在场时一次愤怒被切成好几段，同时死去的互相看不见。
//! - 离场那一刻的关系：换区当下结附就解开了，「被装备／被结附的生物死去时」要看离场前结附着谁。
//!
//! 只读这里的接口，别再另记一份「刚离场的牌」。

use std::collections::BTreeMap;

use crate::ids::ObjectId;
use crate::state::{Game, Zone};

#[derive(Clone, Debug, Default)]
pub(crate) struct Lki {
    /// 这一次动作里离开战场的牌：(旧编号, 新编号)
    left_bf: Vec<(ObjectId, ObjectId)>,
    /// 离场那一刻结附在它身上的东西（旧编号 → 结附者）。旧编号永远停在离场那一刻，不用清。
    attachers: BTreeMap<ObjectId, Vec<ObjectId>>,
    /// 离场那一刻它自己结附在谁身上（旧编号 → 宿主）。牺牲甲壳作费用后「再生所结附的生物」要它
    hosts: BTreeMap<ObjectId, ObjectId>,
    /// 正在结算的这一项已经放进战场的牌：(进场前的编号, 战场上的新编号)
    returned: Vec<(ObjectId, ObjectId)>,
}

impl Game {
    /// 开始新的一次动作：一轮状态动作、结算推进到一个新节点。动作中途（替代效果、当场执行的异能）不调用。
    pub(crate) fn begin_action(&mut self) {
        self.lki.left_bf.clear();
    }

    /// 换区底层（state::move_card_raw）记下这次换区。`attachers` 是离场那一刻结附在它身上的东西。
    pub(crate) fn lki_note_move(&mut self, old: ObjectId, new: ObjectId, from: Zone, to: Zone, attachers: Vec<ObjectId>, host: Option<ObjectId>) {
        if from == Zone::Battlefield {
            self.lki.left_bf.push((old, new));
        }
        if to == Zone::Battlefield && self.resolving.is_some() {
            self.lki.returned.push((old, new));
        }
        if let Some(h) = host {
            self.lki.hosts.insert(old, h);
        }
        if !attachers.is_empty() {
            self.lki.attachers.insert(old, attachers);
        }
    }

    /// 咒语这就要离开堆叠：留下它在堆叠上最后的样子（目标、X、模式……）。
    /// 所有把咒语从堆叠拿走的路径都先调这里，「记住那个咒语」和「复制那个咒语」才读得到。只留最近几项。
    pub(crate) fn note_spell_lki(&mut self, id: ObjectId) {
        if let Some(item) = self.stack.iter().find(|s| s.card == Some(id)).cloned() {
            let lki = &mut self.mem.spell_lki;
            if lki.len() >= 8 {
                lki.remove(0);
            }
            lki.push((id, item));
        }
    }

    /// 正在结算的这一项让人掷骰：留一份，「复制让你掷出这颗骰子的咒语、异能」结算时它早已离开堆叠。
    /// 异能没有牌，另造一个替身当编号（特征抄来源，与 crate::filter::stack 的替身同理）。
    pub(crate) fn note_dice_cause(&mut self) {
        let Some(item) = self.resolving.as_ref().map(|r| r.item.clone()) else { return };
        if self.mem.dice_causes.iter().any(|(_, s)| s.ctx.serial == item.ctx.serial) {
            return;
        }
        let id = match item.card {
            Some(c) => c,
            None => {
                let def = self.obj(item.source).def.clone();
                let id = self.create_card(item.controller, def, Zone::Gone);
                self.obj_mut(id).controller = item.controller;
                id
            }
        };
        let kept = &mut self.mem.dice_causes;
        if kept.len() >= 8 {
            kept.remove(0);
        }
        kept.push((id, item));
    }

    /// 堆叠上新的一项开始结算。
    pub(crate) fn begin_resolution(&mut self) {
        self.lki.returned.clear();
    }

    /// 离场触发记的那张牌，被这条异能自己前面的步骤放回了战场：后面的步骤说的「它」是战场上的那个新对象
    /// （死里逃生「移回战场，然后派出邪恶角色结附于它」、假定死亡「移回战场且它变为嫌疑」）。
    /// 别的效果抢先把它拿回战场的不算：那是另一个对象（400.7）。
    pub(crate) fn returned_by_this_resolution(&self, id: ObjectId) -> Option<ObjectId> {
        let next = self.obj(id).moved_to;
        self.lki.returned.iter().find(|&&(from, now)| (from == id || Some(from) == next) && self.obj(now).zone == Zone::Battlefield).map(|&(_, now)| now)
    }

    /// 换区前的那个对象（400.7：新对象由它而来）。
    pub fn moved_from(&self, now: ObjectId) -> Option<ObjectId> {
        self.obj(now).moved_from
    }

    /// 这次动作里已经离开战场的永久物（旧编号）：离场事件回头看时它们还在战场上。
    pub(crate) fn left_battlefield_this_action(&self) -> impl Iterator<Item = ObjectId> + '_ {
        self.lki.left_bf.iter().map(|&(old, _)| old)
    }

    /// 离场事件回头看（603.10a）时还要算上的静态能力来源：同一次动作里已经离开战场的永久物（旧编号）。
    /// 「多触发一次」的来源和触发的那只同时离场照样生效（特莎·卡尔洛夫和生物一起死；克劳德挂备忘夹死去，
    /// 备忘夹抓两张触发两次）。不是离场事件给空的。
    pub(crate) fn lookback_static_sources(&self, ev: &crate::events::Event) -> Vec<ObjectId> {
        use crate::events::Event;
        let leaves = match ev {
            Event::ZoneChanged { from_zone: Zone::Battlefield, .. } | Event::Sacrificed { .. } | Event::Destroyed { .. } => true,
            Event::ZoneBatch { moves } => moves.iter().any(|m| m.2 == Zone::Battlefield),
            _ => false,
        };
        if !leaves {
            return Vec::new();
        }
        self.left_battlefield_this_action().filter(|&id| self.obj(id).zone == Zone::Gone).collect()
    }

    /// `now` 是这次动作里刚从战场离开的那张牌（新编号）：这次动作的离场事件发生时它还不在新区。
    pub(crate) fn just_left_battlefield(&self, now: ObjectId) -> bool {
        self.lki.left_bf.iter().any(|&(_, n)| n == now)
    }

    /// 离开战场的那张牌在战场上最后的样子（换区前的那个对象）：「如果你这样牺牲了永久物」问的是它离场前
    /// 归谁操控、是什么（608.2h）：偷来的生物进了主人坟场，按坟场里的样子就不再「由你操控」。
    pub(crate) fn left_battlefield_as(&self, now: ObjectId) -> Option<ObjectId> {
        if matches!(self.obj(now).zone, Zone::Battlefield | Zone::Stack) {
            return None;
        }
        self.obj(now).moved_from.filter(|&old| self.last_zone(old) == Zone::Battlefield)
    }

    /// 400.7 例外：离场触发的异能能在牌去到的公开区找到它（背叛恶物、恐惧之神泰格莉「将该牌放进战场」）。
    /// 触发记的是离场前的旧编号，结算时它已作废：只换过这一次区、新对象还待在公开区（且在 `zones` 里）就给新对象，
    /// 再换过区就是另一个对象、找不到（给回旧编号，调用方照常当作已离开）。
    /// 不只离场：触发记的就是这次换区时同样算（月智者多美代的徽记捡回结算完进坟场的瞬间、法术）。
    /// 只给触发上下文里的牌用；目标换过区是不合法目标（608.2b），不追。
    pub(crate) fn found_after_leaving(&self, id: ObjectId, item: &crate::state::StackItem, zones: Option<&[Zone]>) -> ObjectId {
        let o = self.obj(id);
        let ctx = &item.ctx;
        let this_move = ctx.card == Some(id) && o.moved_to.is_some() && ctx.new_card == o.moved_to;
        if o.zone != Zone::Gone || (self.last_zone(id) != Zone::Battlefield && !this_move) {
            return id;
        }
        let from_trigger = ctx.card == Some(id) || ctx.new_card == Some(id) || ctx.remembered.contains(&crate::state::Target::Object(id));
        let targeted = item.targets.iter().flatten().any(|t| *t == crate::state::Target::Object(id));
        if !from_trigger || targeted {
            return id;
        }
        match o.moved_to {
            Some(n) if matches!(self.obj(n).zone, Zone::Graveyard | Zone::Exile | Zone::Command) && zones.map_or(true, |z| z.contains(&self.obj(n).zone)) => n,
            _ => id,
        }
    }

    /// 它结附在谁身上；它已离场时按离场那一刻（608.2h：「所结附的生物」用来源的最后已知信息）。
    pub(crate) fn attached_to_or_was(&self, id: ObjectId) -> Option<ObjectId> {
        let o = self.obj(id);
        match o.attached_to {
            Some(h) => Some(h),
            None if o.zone == Zone::Gone => self.lki.hosts.get(&id).copied(),
            None => None,
        }
    }

    /// `attacher` 结附在 `host` 上；哪一边已离场都按离场那一刻算（603.10a 回头看、608.2h）。
    /// 灵气／武具先走（实界销蚀离场时「所结附的永久物」）、宿主先走（被结附的生物死去时）两头都认。
    pub(crate) fn attached_or_was(&self, attacher: ObjectId, host: ObjectId) -> bool {
        self.attached_to_or_was(attacher) == Some(host) || (self.obj(host).zone == Zone::Gone && self.lki.attachers.get(&host).is_some_and(|v| v.contains(&attacher)))
    }

    /// 灵气、武具 `worn` 影响得到 `id`：结附在它身上，或结附的那个永久物把身上的东西分给它（索拉弗洛拉）。
    pub(crate) fn worn_by(&self, worn: ObjectId, id: ObjectId) -> bool {
        self.attached_or_was(worn, id) || self.obj(worn).attached_to.is_some_and(|h| self.worn_shared_with(h, id) && self.obj(worn).controller == self.obj(h).controller)
    }

    /// 结附在 `host` 身上的东西；`host` 已离场时按离场那一刻（换区当下它们的结附就解开了）。
    /// 要「现在还在场上贴着的」自己再筛；以前各处各写一遍只扫战场，宿主一离场就全看不见。
    pub(crate) fn attachers_of_or_were(&self, host: ObjectId) -> Vec<ObjectId> {
        if self.obj(host).zone == Zone::Gone {
            return self.lki.attachers.get(&host).cloned().unwrap_or_default();
        }
        self.battlefield.iter().copied().filter(|&a| self.obj(a).attached_to == Some(host)).collect()
    }
}
