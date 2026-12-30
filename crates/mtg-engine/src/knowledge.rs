//! 知识模型：每个对象有谁知道它是什么。
//!
//! 视图（`view_for`）只按这里出牌面；不再在各处特判「这张该不该给他看」。规则：
//!
//! | 情形 | 谁知道 |
//! |---|---|
//! | 公开区（战场、坟场、堆叠、命令区、面朝上的放逐） | 所有人 |
//! | 手牌、备牌 | 主人；加上看过它的人 |
//! | 牌库 | 看过它的人（洗牌全忘） |
//! | 面朝下（战场、堆叠、放逐） | 操控者／规则指定的人；加上看过它的人 |
//! | 亮出（`Event::Revealed`，701.16a） | 所有人 |
//! | 问题里摆给某人挑、排的牌 | 那个人 |
//!
//! 换区是新对象（400.7），知识跟着走：从公开区出来的所有人都知道；从隐藏区出来的沿用旧的。
//! 进牌库一律清零：放进去的顺序（随机放底、洗进去）另说，宁可少知道，不许多知道。
//! 例外：主人把手里的牌放进指定位置（他自己知道）；公开区的牌被效应放到写明的位置（`note_placed_in_library`）。
//! 这是保守的：漏记只会让人少看到，绝不会泄露（对应 Forge 那边已知牌泄漏的一串补丁）。

use std::collections::BTreeMap;

use crate::events::Event;
use crate::ids::{ObjectId, PlayerId};
use crate::state::{Game, Zone};

/// 按对象记「谁看过」：每位牌手一位。
#[derive(Clone, Debug, Default)]
pub struct Knowledge {
    seen: BTreeMap<ObjectId, u32>,
}

fn bit(p: PlayerId) -> u32 {
    1u32 << (p.0 as u32 & 31)
}

impl Knowledge {
    fn mask(&self, id: ObjectId) -> u32 {
        self.seen.get(&id).copied().unwrap_or(0)
    }

    fn add(&mut self, id: ObjectId, mask: u32) {
        if mask != 0 {
            *self.seen.entry(id).or_insert(0) |= mask;
        }
    }

    fn forget(&mut self, id: ObjectId) {
        self.seen.remove(&id);
    }
}

impl Game {
    fn all_players_mask(&self) -> u32 {
        self.players.iter().fold(0, |m, p| m | bit(p.id))
    }

    /// 这张牌所在的地方是不是人人可见（面朝下的不算）。
    pub fn is_public(&self, id: ObjectId) -> bool {
        let o = self.obj(id);
        match o.zone {
            Zone::Battlefield | Zone::Stack => !o.form.face_down,
            Zone::Graveyard => true,
            // 命令区面朝下的：身份局暗着的身份牌（crate::seat::identity），只有拥有者认得
            Zone::Command => !o.form.face_down,
            // 相位离开的永久物：面朝下的照旧是秘密（702.26b：相位离开不改变它的状态）
            Zone::PhasedOut => !o.form.face_down,
            Zone::Exile => !self.exile_hidden(id),
            // 「展示着牌库顶进行对局」：牌库顶人人看得见
            Zone::Library => self.is_library_top(id) && self.players.iter().all(|p| p.lost || self.may_look_at_top(o.owner, p.id)),
            Zone::Hand | Zone::Sideboard | Zone::Gone => false,
        }
    }

    /// 这张牌是它主人牌库最顶上那张。
    fn is_library_top(&self, id: ObjectId) -> bool {
        let o = self.obj(id);
        o.zone == Zone::Library && self.player(o.owner).library.last() == Some(&id)
    }

    /// 放逐区里面朝下的（预示、面朝下放逐）。
    fn exile_hidden(&self, id: ObjectId) -> bool {
        let o = self.obj(id);
        o.ext.foretold_turn.is_some() || self.tail_exile_hidden(id, o.owner).is_some()
    }

    /// 看的人知不知道这张牌是什么。
    pub fn knows(&self, viewer: PlayerId, id: ObjectId) -> bool {
        // 操控另一位牌手的回合：他能看到的你都能看到（722.2a，手牌、他面朝下的牌）
        if let Some((p, ctl)) = self.seat.controlling {
            if ctl == viewer && p != viewer && !self.seat.controlling_combat_only && self.knows_directly(p, id) {
                return true;
            }
        }
        self.knows_directly(viewer, id)
    }

    fn knows_directly(&self, viewer: PlayerId, id: ObjectId) -> bool {
        let o = self.obj(id);
        if self.is_public(id) {
            return true;
        }
        // 手里亮着的（「亮着这张牌进行游戏」）、面朝下放逐／面朝下永久物「你可以检视它们」（暗影夺灵），crate::statics
        if matches!(o.zone, Zone::Hand | Zone::Exile | Zone::Battlefield) && !(o.zone == Zone::Hand && o.owner == viewer) && self.stx_may_look(id, viewer) {
            return true;
        }
        // 「你可以随时检视你的牌库顶」「展示着牌库顶进行对局」（含「可以施放牌库顶的……」那一族附带的检视）
        if o.zone == Zone::Library && self.is_library_top(id) && self.may_look_at_top(o.owner, viewer) {
            return true;
        }
        let own = match o.zone {
            // 双头巨人的队友共用回合、互相商量，手牌彼此可见
            Zone::Hand => o.owner == viewer || self.seat.shared_life && self.same_team(o.owner, viewer),
            Zone::Sideboard => o.owner == viewer,
            // 面朝下的永久物与咒语：操控者可以看（708.5）
            Zone::Battlefield | Zone::Stack => o.controller == viewer,
            // 相位离开的面朝下永久物：还是操控者认得
            Zone::PhasedOut => o.controller == viewer,
            // 暗着的身份牌：拥有者认得
            Zone::Command => o.owner == viewer,
            // 预示面朝下放逐：主人随时可以看自己预示的牌（702.143）。以前从手里放逐过去知识没跟上，主人自己也只看到牌背
            // 「面朝下放逐，你可以随时看」（WithMayLook$）：登记过可以看的人，不管当时是谁翻的
            // 许可他使用这张牌的（疯帽小丑「你可以使用那些牌」管到魔异盒面朝下放逐的）：看不到就用不了，一并看得到
            Zone::Exile => {
                (o.ext.foretold_turn.is_some() && o.owner == viewer) || self.tail_exile_hidden(id, viewer) == Some(true) || [true, false].into_iter().any(|spell| !self.stx_permits(viewer, id, spell).is_empty())
            }
            _ => false,
        };
        own || self.knowledge.mask(id) & bit(viewer) != 0
    }

    /// 某人看过这些牌（查看牌库顶、看对手手牌、被摆出来挑）。
    pub(crate) fn note_seen(&mut self, viewer: PlayerId, cards: &[ObjectId]) {
        for &c in cards {
            self.knowledge.add(c, bit(viewer));
        }
    }

    /// 这些牌所有人都看过（亮出）。
    pub(crate) fn note_revealed(&mut self, cards: &[ObjectId]) {
        let all = self.all_players_mask();
        for &c in cards {
            self.knowledge.add(c, all);
        }
    }

    /// 换区后知识跟到新对象上（`move_card_raw` 在对象换号时调）。
    pub(crate) fn carry_knowledge(&mut self, old: ObjectId, new: ObjectId, to: Zone) {
        let mask = if to == Zone::Library {
            // 进牌库一律清零（宁少勿多），只留一种：主人把自己手里的牌放进牌库的指定位置（脑力激荡放回两张、
            // 调度放到牌库底）：放的是哪张、放在哪，他自己清楚。以随机顺序放的、随后洗牌的另行忘掉
            let o = self.obj(old);
            if o.zone == Zone::Hand { bit(o.owner) } else { 0 }
        } else if self.is_public(old) {
            self.all_players_mask()
        } else {
            self.knowledge.mask(old)
        };
        self.knowledge.forget(old);
        self.knowledge.add(new, mask);
    }

    /// 公开区的牌按写明的位置放进牌库（迷途记「顶数第二张或底」、第二太阳之临「顶数第七张」）：是哪张、在哪，大家都看着。
    /// 一次只放一张时人人知道；一次放好几张由主人排顺序、不公开（401.4），只有主人知道。随机顺序的不走这里。
    pub(crate) fn note_placed_in_library(&mut self, id: ObjectId, single: bool) {
        if self.obj(id).zone != Zone::Library {
            return;
        }
        let mask = if single { self.all_players_mask() } else { bit(self.obj(id).owner) };
        self.knowledge.add(id, mask);
    }

    /// 以随机顺序放进牌库的牌：位置谁都不知道。
    pub(crate) fn forget_card(&mut self, id: ObjectId) {
        self.knowledge.forget(id);
    }

    /// 洗牌：这个牌库里的牌谁都不再知道位置，就当没看过。
    pub(crate) fn forget_library(&mut self, p: PlayerId) {
        for c in self.player(p).library.clone() {
            self.knowledge.forget(c);
        }
    }

    /// 发事件时顺带记知识。
    pub(crate) fn knowledge_observe(&mut self, ev: &Event) {
        if let Event::Revealed { cards, .. } = ev {
            let cards = cards.clone();
            self.note_revealed(&cards);
        }
    }

    /// 回答问题时：摆给他挑、排的牌，他都看过了。
    pub(crate) fn knowledge_on_answer(&mut self, d: &crate::decision::Decision) {
        use crate::decision::Decision;
        match d {
            Decision::PickCards { player, options, .. } => {
                let (p, c) = (*player, options.clone());
                self.note_seen(p, &c);
            }
            Decision::Arrange { player, cards, .. } => {
                let (p, c) = (*player, cards.clone());
                self.note_seen(p, &c);
            }
            _ => {}
        }
    }

    /// 给看的人的「当前问题」：不是问他的，里面他不知道的牌一律拿掉（只留下「谁在决定什么」）。
    pub fn pending_for(&self, viewer: PlayerId) -> crate::decision::Decision {
        use crate::decision::Decision;
        let mut d = self.pending();
        if d.player() == Some(viewer) {
            return d;
        }
        match &mut d {
            Decision::PickCards { options, .. } => options.retain(|&c| self.knows(viewer, c)),
            Decision::Arrange { cards, .. } => cards.retain(|&c| self.knows(viewer, c)),
            Decision::Mulligan { hand, .. } => hand.clear(),
            _ => {}
        }
        d
    }

    /// 他知道的、在别人手里的牌（视图里别人手牌那一栏）。
    pub fn known_hand(&self, viewer: PlayerId, of: PlayerId) -> Vec<ObjectId> {
        self.player(of).hand.iter().copied().filter(|&c| self.knows(viewer, c)).collect()
    }

    /// 手里这张牌有对手知道是什么（看过手牌、亮出过、检视过、「亮着手牌进行游戏」……）：界面给自己的手牌挂「眼睛」。
    /// 队友不算；操控回合那一下的临时视野不算（只认 `knows_directly`）。
    pub fn hand_card_seen_by_foe(&self, id: ObjectId) -> bool {
        let o = self.obj(id);
        o.zone == Zone::Hand && self.opponents(o.owner).into_iter().any(|p| self.knows_directly(p, id))
    }

    /// 他知道的牌库里的牌，带从顶往下数的位置（0＝顶）。
    pub fn known_library(&self, viewer: PlayerId, of: PlayerId) -> Vec<(usize, ObjectId)> {
        let lib = &self.player(of).library;
        lib.iter().rev().enumerate().filter(|(_, &c)| self.knows(viewer, c)).map(|(i, &c)| (i, c)).collect()
    }
}

impl Game {
    /// 确定化（AI 推演用）：把 `viewer` 不知道的牌（对手手牌与牌库里没亮过的）按种子重新洗匀、按原张数重发，
    /// 推演就不会靠偷看真实的对手手牌和牌库顺序作弊。同一个种子同一个结果。
    /// 队友的牌也算「看的人知道的」，不动；知道的牌（亮过的、占卜过的）原位不动。
    /// 各家牌库里 `viewer` 没看过的那些位置按 `seed` 重洗（看过的：占卜留顶、亮着的牌库顶，原位不动）。
    /// 推演用：就算看得到对手手牌，接下来抽到什么谁也不知道；不洗的话每个种子都抽同一串牌，
    /// 推演几次都是同一局，噪声算成 0，0.04 的偶然差也被当成显著（录像：反召唤弹细骨就是这样推翻了不打）。
    pub fn shuffle_unknown_libraries(&mut self, viewer: PlayerId, seed: u64) {
        let mut rng = seed.wrapping_mul(0xD1B5_4A32_D192_ED03) | 1;
        let mut next = move |n: usize| {
            rng ^= rng << 13;
            rng ^= rng >> 7;
            rng ^= rng << 17;
            (rng % n.max(1) as u64) as usize
        };
        for i in 0..self.players.len() {
            let library = self.players[i].library.clone();
            let slots: Vec<usize> = (0..library.len()).filter(|&k| !self.knows(viewer, library[k])).collect();
            let mut pool: Vec<ObjectId> = slots.iter().map(|&k| library[k]).collect();
            for k in (1..pool.len()).rev() {
                pool.swap(k, next(k + 1));
            }
            let mut shuffled = library;
            for (&k, c) in slots.iter().zip(pool) {
                shuffled[k] = c;
            }
            self.players[i].library = shuffled;
        }
    }

    pub fn determinized(&self, viewer: PlayerId, seed: u64) -> Game {
        let mut g = self.clone();
        let mut rng = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
        let mut next = move |n: usize| {
            rng ^= rng << 13;
            rng ^= rng >> 7;
            rng ^= rng << 17;
            (rng % n.max(1) as u64) as usize
        };
        for p in self.opponents(viewer) {
            let hand = self.player(p).hand.clone();
            let library = self.player(p).library.clone();
            let hand_slots: Vec<usize> = (0..hand.len()).filter(|&i| !self.knows(viewer, hand[i])).collect();
            let library_slots: Vec<usize> = (0..library.len()).filter(|&i| !self.knows(viewer, library[i])).collect();
            let mut pool: Vec<ObjectId> = hand_slots.iter().map(|&i| hand[i]).chain(library_slots.iter().map(|&i| library[i])).collect();
            for i in (1..pool.len()).rev() {
                pool.swap(i, next(i + 1));
            }
            let mut next_card = pool.into_iter();
            let (mut new_hand, mut new_library) = (hand.clone(), library.clone());
            for &i in &hand_slots {
                new_hand[i] = next_card.next().expect("池子够");
            }
            for &i in &library_slots {
                new_library[i] = next_card.next().expect("池子够");
            }
            for &c in &new_hand {
                g.obj_mut(c).zone = Zone::Hand;
            }
            for &c in &new_library {
                g.obj_mut(c).zone = Zone::Library;
            }
            g.player_mut(p).hand = new_hand;
            g.player_mut(p).library = new_library;
        }
        g
    }
}
