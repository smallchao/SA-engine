//! 诡局（阴谋牌，Conspiracy 类别，905）：开局放在命令区，异能在那里起作用。
//!
//! 隐秘议程（702.106）：开局面朝下，拥有者秘密说出一个牌名（双重议程两个不同的）。规则允许他随时翻开；
//! 这里不用他动手：异能一直照常算，对手看不到说的是什么，等那个名字的牌在他操控下上了堆叠或战场
//! （从这一刻起异能真的影响了局面）才公开。

use std::sync::Arc;

use crate::card::CardDef;
use crate::decision::{Action, Decision, Purpose};
use crate::events::Event;
use crate::ids::{ObjectId, PlayerId};
use crate::state::{Game, Zone};

/// 诡局牌上开局前就生效的那几条，和忠诚数随场面走的鹏洛客（B.O.B.）。
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize)]
pub struct SetupDef {
    /// 你是先手（多位都写了就随机一位）
    pub starting_player: bool,
    /// 起手张数
    pub hand_size: Option<i32>,
    /// 隐秘议程说几个牌名（双重议程 2）
    pub agenda: u8,
    /// 多抓一手，调度前留一手、其余洗回
    pub backup_hand: bool,
    /// 忠诚指示物数等于你操控的这种永久物数；(筛选, 忠诚增加时造的衍生物)
    pub loyalty_equals: Option<(crate::card::ValidExpr, String)>,
    /// 结附在它身上的灵气、武具，和它身上的指示物、贴纸，也影响你操控的其他生物（索拉弗洛拉）
    pub shares_worn: bool,
}

impl SetupDef {
    /// 认得这一行 `K:` 就记下来。
    pub fn take(&mut self, k: &str) -> Result<bool, crate::card::Unsupported> {
        let bad = || crate::card::Unsupported(format!("关键字 {k}"));
        match k.trim() {
            "Hidden agenda" => self.agenda = 1,
            "Double agenda" => self.agenda = 2,
            "StartingPlayer" => self.starting_player = true,
            "BackupHand" => self.backup_hand = true,
            "SharesWorn" => self.shares_worn = true,
            k => {
                if let Some(n) = k.strip_prefix("StartingHandSize:") {
                    self.hand_size = Some(n.trim().parse().map_err(|_| bad())?);
                } else if let Some(r) = k.strip_prefix("LoyaltyEquals:") {
                    let (v, t) = r.split_once(':').ok_or_else(bad)?;
                    self.loyalty_equals = Some((crate::card::ValidExpr::parse(v)?, t.trim().to_string()));
                } else {
                    return Ok(false);
                }
            }
        }
        Ok(true)
    }
}

impl Game {
    /// 把一张诡局放进这位牌手的命令区。在 `start` 之前调。
    pub fn add_conspiracy(&mut self, owner: PlayerId, def: Arc<CardDef>) -> ObjectId {
        self.put_in_command(owner, def)
    }

    fn conspiracies(&self) -> Vec<ObjectId> {
        self.command_cards().into_iter().filter(|&c| self.obj(c).def.ext.setup != SetupDef::default()).collect()
    }

    /// 「你是先手」：几位牌手都有就从里面随机一位；没人有返回 None。
    pub(crate) fn conspiracy_first_player(&mut self) -> Option<PlayerId> {
        let mut who: Vec<PlayerId> = self.conspiracies().into_iter().filter(|&c| self.obj(c).def.ext.setup.starting_player).map(|c| self.obj(c).owner).collect();
        who.sort();
        who.dedup();
        match who.len() {
            0 => None,
            1 => Some(who[0]),
            n => Some(who[self.rng.below(n as u64) as usize]),
        }
    }

    /// 隐秘议程：各自秘密说出牌名。
    pub(crate) fn choose_agendas(&mut self) {
        for c in self.conspiracies() {
            let (owner, n) = (self.obj(c).owner, self.obj(c).def.ext.setup.agenda);
            if n == 0 {
                continue;
            }
            self.seat.hidden_agendas.push(c);
            for _ in 0..n {
                let d = Decision::NameCard { player: owner, source: Some(c), purpose: Purpose::NameCard, filter: None };
                if let Some(Action::NameCard { name }) = self.mid_ask(d) {
                    let named = &mut self.memory_mut(c).named;
                    // 双重议程要两个不同的名字：说重了就只算一个
                    if !named.contains(&name) {
                        named.push(name);
                    }
                }
            }
        }
    }

    /// 这张诡局说的牌名还没公开。
    pub fn agenda_hidden(&self, c: ObjectId) -> bool {
        self.seat.hidden_agendas.contains(&c)
    }

    /// 说出的那个名字的牌上了堆叠或战场，异能影响到的东西人人看得见了：公开。
    pub(crate) fn agenda_observe(&mut self, ev: &Event) {
        if self.seat.hidden_agendas.is_empty() {
            return;
        }
        let card = match ev {
            Event::SpellCast { card, .. } => *card,
            Event::ZoneChanged { to, to_zone: Zone::Battlefield, .. } => *to,
            _ => return,
        };
        let (name, player) = (self.chars(card).name.clone(), self.obj(card).controller);
        if name.is_empty() {
            return;
        }
        let shown: Vec<ObjectId> = self.seat.hidden_agendas.iter().copied().filter(|&c| self.obj(c).owner == player && self.memory(c).is_some_and(|m| m.named.contains(&name))).collect();
        self.seat.hidden_agendas.retain(|c| !shown.contains(c));
    }

    /// 这位牌手起手抓几张：诡局改了起手张数的照它，再加先锋化身的修正。
    pub(crate) fn opening_hand_of(&self, p: PlayerId, base: usize) -> usize {
        let base = self.conspiracies().into_iter().filter(|&c| self.obj(c).owner == p).filter_map(|c| self.obj(c).def.ext.setup.hand_size).min().unwrap_or(base as i32);
        (base + self.hand_size_mod(p)).max(0) as usize
    }

    /// 备用起手：每张多抓一手，一手一手比，留一手，其余洗回牌库。调度之前做。
    pub(crate) fn deal_backup_hands(&mut self, p: PlayerId, n: usize) {
        let more = self.conspiracies().into_iter().filter(|&c| self.obj(c).owner == p && self.obj(c).def.ext.setup.backup_hand).collect::<Vec<_>>();
        if more.is_empty() {
            return;
        }
        let mut back: Vec<ObjectId> = Vec::new();
        for c in more {
            let kept = self.player(p).hand.clone();
            for _ in 0..n {
                self.draw(p);
            }
            let fresh: Vec<ObjectId> = self.player(p).hand.iter().copied().filter(|x| !kept.contains(x)).collect();
            self.tail.pile_question = Some([kept.clone(), fresh.clone()]);
            let d = Decision::PickOptions { player: p, source: Some(c), purpose: Purpose::ChoosePile, options: vec![crate::decision::Opt::Mode(0), crate::decision::Opt::Mode(1)], min: 1, max: 1 };
            let second = matches!(self.mid_ask(d), Some(Action::PickOptions { picks }) if picks == [1]);
            self.tail.pile_question = None;
            let drop = if second { kept } else { fresh };
            self.player_mut(p).hand.retain(|x| !drop.contains(x));
            back.extend(drop);
        }
        for &c in &back {
            self.obj_mut(c).zone = Zone::Library;
        }
        self.player_mut(p).library.extend(back);
        self.shuffle_library(p);
    }

    /// `host` 身上戴着的、放着的东西是不是也影响 `id`（索拉弗洛拉的其他生物）。
    pub(crate) fn worn_shared_with(&self, host: ObjectId, id: ObjectId) -> bool {
        let (h, o) = (self.obj(host), self.obj(id));
        h.def.ext.setup.shares_worn && h.zone == Zone::Battlefield && host != id && o.zone == Zone::Battlefield && h.controller == o.controller
    }

    /// 场上这种永久物（几乎总是空的）。
    pub(crate) fn worn_sharers(&self) -> Vec<ObjectId> {
        self.battlefield.iter().copied().filter(|&c| self.obj(c).def.ext.setup.shares_worn).collect()
    }

    /// 忠诚指示物数等于某种永久物数的鹏洛客：忠诚变了就造、牺牲那种永久物，永久物变了就改指示物。
    /// 要在「忠诚为 0 进坟场」之前做。
    pub(crate) fn loyalty_sync_actions(&mut self) -> bool {
        let list: Vec<ObjectId> = self.battlefield.iter().copied().filter(|&c| self.obj(c).def.ext.setup.loyalty_equals.is_some() && !self.chars(c).abilities_removed).collect();
        let mut acted = false;
        for id in list {
            let Some((v, token)) = self.obj(id).def.ext.setup.loyalty_equals.clone() else { continue };
            let you = self.obj(id).controller;
            let kind = crate::card::CounterKind::loyalty();
            let mine = |g: &Game| g.battlefield.iter().copied().filter(|&c| g.card_matches(&v, c, id, you)).collect::<Vec<_>>();
            let loyalty = self.obj(id).counters.get(&kind).copied().unwrap_or(0);
            let have = mine(self);
            let last = self.seat.loyalty_sync.get(&id).copied();
            if last == Some(loyalty) && have.len() as i32 == loyalty {
                continue;
            }
            acted = true;
            match last.map_or(0, |l| loyalty - l) {
                0 => {}
                up if up > 0 => {
                    if let Some(def) = self.token_def(id, &token) {
                        let n = self.token_count(you, &def, up);
                        for _ in 0..n {
                            self.create_token(you, def.clone(), false);
                        }
                    }
                }
                down => {
                    let n = (-down as usize).min(have.len());
                    let gone = if n == have.len() {
                        have
                    } else {
                        let d = Decision::PickCards { player: you, source: Some(id), purpose: Purpose::Sacrifice, options: have.clone(), min: n, max: n };
                        match self.mid_ask(d) {
                            Some(Action::PickCards { cards }) => cards,
                            _ => have.into_iter().take(n).collect(),
                        }
                    };
                    for c in gone {
                        self.sacrifice(c);
                    }
                }
            }
            let now = mine(self).len() as i32;
            let o = self.obj_mut(id);
            if now > 0 {
                o.counters.insert(kind, now);
            } else {
                o.counters.remove(&kind);
            }
            self.seat.loyalty_sync.insert(id, now);
        }
        acted
    }
}
