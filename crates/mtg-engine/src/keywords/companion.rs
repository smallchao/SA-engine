//! 行侣（702.139）。
//!
//! 开局洗牌之前，每位牌手可以从备牌里展示一张行侣：前提是起始套牌符合它的条件（103.2b）。
//! 展示的行侣放在命令区（人人看得见，界面本来就画命令区），整局里可以在能施放法术的时机
//! 付 {3} 把它拿到手上，只有一次；这是特殊动作，不用堆叠（116.2g）。

use crate::card::seat::CompanionRule;
use crate::card::CardType;
use crate::decision::{Decision, Purpose};
use crate::events::Event;
use crate::ids::{ObjectId, PlayerId};
use crate::mana::ManaCost;
use crate::pipeline::MoveOpts;
use crate::state::{Game, Zone};

/// 法术力费用里有没有同一个符号出现两次（通用法术力整个算一个符号）。
fn repeats_symbol(cost: &ManaCost) -> bool {
    if cost.colored.iter().any(|&n| n > 1) || cost.colorless > 1 || cost.x > 1 || cost.snow > 1 {
        return true;
    }
    cost.shards.iter().enumerate().any(|(i, s)| cost.shards[..i].contains(s))
}

const CORE_TYPES: [CardType; 9] = [CardType::Artifact, CardType::Battle, CardType::Creature, CardType::Enchantment, CardType::Instant, CardType::Kindred, CardType::Land, CardType::Planeswalker, CardType::Sorcery];

impl Game {
    /// 构筑的最少套牌张数（悠里翁的条件按它算）。在 `start` 之前调。
    pub fn set_min_deck_size(&mut self, n: usize) {
        self.kw.min_deck = Some(n);
    }

    /// 这位牌手展示了、还没拿上手的行侣。
    pub fn companion_of(&self, p: PlayerId) -> Option<ObjectId> {
        self.kw.companions.get(&p).copied().filter(|&c| self.obj(c).zone == Zone::Command)
    }

    pub(crate) fn is_waiting_companion(&self, id: ObjectId) -> bool {
        self.obj(id).zone == Zone::Command && self.kw.companions.get(&self.obj(id).owner) == Some(&id)
    }

    /// 起始套牌（此刻的牌库，指挥官赛制含命令区指挥官）符不符合这张行侣的条件。
    fn companion_fits(&self, p: PlayerId, companion: ObjectId, rule: &CompanionRule) -> bool {
        let deck = &self.player(p).library;
        let commanders: Vec<ObjectId> = self.seat.commanders.iter().filter(|&&(o, _)| o == p).map(|&(_, c)| c).collect();
        let starting_len = deck.len() + commanders.len();
        let all_cards = || deck.iter().chain(commanders.iter()).copied();
        let nonland = || all_cards().map(|c| &self.obj(c).def).filter(|d| !d.types.has(CardType::Land));
        match rule {
            CompanionRule::Each(valid) => all_cards().all(|c| self.card_matches(valid, c, companion, p)),
            CompanionRule::UniqueNames => {
                let mut names: Vec<&str> = nonland().map(|d| d.name.as_str()).collect();
                let n = names.len();
                names.sort_unstable();
                names.dedup();
                names.len() == n
            }
            CompanionRule::UniqueManaSymbols => all_cards().all(|c| {
                let d = &self.obj(c).def;
                !repeats_symbol(&d.mana_cost) && d.faces.iter().all(|f| !repeats_symbol(&f.mana_cost))
            }),
            CompanionRule::SharesCardType => CORE_TYPES.iter().any(|&t| nonland().all(|d| d.types.has(t))),
            // 约力昂：起始套牌张数比赛制最少张数多至少 20 张（普通指挥官受 100 张上限所限凑不够，
            // 但爱书狂瓦兹等解除上限的指挥官可以带 120+ 张并合法展示约力昂）
            CompanionRule::DeckSizePlus20 => {
                let min_deck = self.kw.min_deck.unwrap_or_else(|| if self.seat.rules.is_some() { 100 } else { 60 });
                starting_len >= min_deck + 20
            }
        }
    }

    fn companion_candidates(&self, p: PlayerId) -> Vec<ObjectId> {
        self.player(p).sideboard.iter().copied().filter(|&c| self.obj(c).def.seat.companion.as_ref().is_some_and(|rule| self.companion_fits(p, c, rule))).collect()
    }

    /// 开局洗牌之前：按座次问每位牌手要不要展示行侣。有要问的返回 true（问完由 [`Game::after_companions`] 接着开局）。
    pub(crate) fn begin_companions(&mut self, opening_hand: usize) -> bool {
        // 定先后手之前已经问过了（begin_pregame_companions）
        if self.kw.companions_asked {
            return false;
        }
        self.kw.companion_queue = self.apnap_from(self.first_player);
        self.kw.companion_hand = Some(opening_hand);
        if self.ask_next_companion() {
            return true;
        }
        self.kw.companion_hand = None;
        false
    }

    /// 定先后手之前展示行侣（比赛规则开局程序：先展示行侣，再决定先后手）。比赛层建好这一局、
    /// 还没定谁先时调；按座位号依次问，有要问的返回 true。问完停住，等 `start` 接着开局（那时不再问）。
    pub fn begin_pregame_companions(&mut self) -> bool {
        self.kw.companions_asked = true;
        self.kw.companion_queue = (0..self.players.len()).map(|i| PlayerId(i as u8)).collect();
        self.kw.companion_hand = None;
        self.kw.pregame = self.ask_next_companion();
        self.kw.pregame
    }

    /// 开局之前还没答的那一问（行侣）；没有就是问完了，可以定先后手。
    pub fn pregame_question(&self) -> Option<&Decision> {
        if self.kw.pregame { self.awaiting.as_ref() } else { None }
    }

    fn ask_next_companion(&mut self) -> bool {
        while !self.kw.companion_queue.is_empty() {
            let p = self.kw.companion_queue.remove(0);
            let options = self.companion_candidates(p);
            if !options.is_empty() {
                self.awaiting = Some(Decision::PickCards { player: p, source: None, purpose: Purpose::Companion, options, min: 0, max: 1 });
                return true;
            }
        }
        false
    }

    /// 回答了展示哪张（或不展示）：展示的那张放到命令区、亮给所有人，问下一位；都问完了接着开局。
    pub(crate) fn answer_companion(&mut self, player: PlayerId, cards: Vec<ObjectId>) {
        self.awaiting = None;
        if let Some(&card) = cards.first() {
            if let Some(id) = self.move_object(card, Zone::Command, MoveOpts::default()) {
                self.kw.companions.insert(player, id);
                self.emit(Event::Revealed { player, cards: vec![id] });
            }
        }
        if !self.ask_next_companion() {
            if let Some(n) = self.kw.companion_hand.take() {
                self.after_companions(n);
            }
        }
    }

    /// 行侣都定了：做「从牌库里展示这张牌」的效果，然后洗牌抓起手。
    pub(crate) fn after_companions(&mut self, opening_hand: usize) {
        self.pending_triggers.clear();
        if !self.begin_opening_deck(opening_hand) {
            self.deal_opening_hands(opening_hand);
        }
    }

    /// 付完 {3}：把行侣拿到手上（702.139c）。拿过就不再是行侣，这一局不能再做第二次。
    pub(crate) fn companion_to_hand(&mut self, source: ObjectId) {
        if !self.is_waiting_companion(source) {
            return;
        }
        let owner = self.obj(source).owner;
        self.kw.companions.remove(&owner);
        self.move_object(source, Zone::Hand, MoveOpts::default());
    }
}
