//! 贴纸与门票（Unfinity，CR 123）：每位牌手每局 3 张贴纸页、门票指示物（TICKET / {TK}）、
//! 贴贴纸（Name / Art / Ability / PT）、公开区域保留／隐藏区域退回贴纸页（123.5）、
//! 第 6 层异能贴纸与第 7b 层攻防贴纸。

use std::sync::Arc;

use mtg_meter::HashMap;

use crate::card::seat::{CardStickerQuery, PutStickerSpec, StickerKind, StickerSpec};
use crate::card::{CardDef, CardType, CounterKind};
use crate::decision::{Action, Decision, EngineError, Opt, Purpose};
use crate::events::Event;
use crate::ids::{ObjectId, PlayerId};
use crate::resolve::NodeResult;
use crate::state::{Game, StackItem, Target, Zone};
use crate::statics::layers::Characteristics;

/// 贴纸页里的一格贴纸。
#[derive(Clone, Debug)]
pub struct StickerEntry {
    pub spec: StickerSpec,
    pub used: bool,
}

/// 已经贴在某个对象身上的贴纸。
#[derive(Clone, Debug)]
pub struct AppliedSticker {
    pub owner: PlayerId,
    pub sheet_idx: usize,
    pub entry_idx: usize,
    pub spec: StickerSpec,
}

pub fn ticket_counter() -> CounterKind {
    CounterKind::Named("TICKET".into())
}

/// 统计一个名称贴纸里的不同元音字母数（A, E, I, O, U, Y，不区分大小写；Unfinity 规则）。
pub fn unique_vowels(word: &str) -> i32 {
    let mut seen = [false; 6];
    for ch in word.chars() {
        match ch.to_ascii_lowercase() {
            'a' => seen[0] = true,
            'e' => seen[1] = true,
            'i' => seen[2] = true,
            'o' => seen[3] = true,
            'u' => seen[4] = true,
            'y' => seen[5] = true,
            _ => {}
        }
    }
    seen.iter().filter(|&&b| b).count() as i32
}

fn sticker_label(spec: &StickerSpec) -> String {
    match spec.kind {
        StickerKind::Name => format!("[Name] {}", spec.word.as_deref().unwrap_or("")),
        StickerKind::Art => "[Art] Sticker".into(),
        StickerKind::Ability => format!("[Ability {}TK] {}", spec.tickets, spec.text),
        StickerKind::PT => {
            let (p, t) = spec.pt.unwrap_or((0, 0));
            format!("[P/T {}TK] {p}/{t}", spec.tickets)
        }
    }
}

impl Game {
    /// 给这位牌手指定本局的贴纸页（通常 3 张；超过 3 张时按 rng 抽 3 张）。
    pub fn set_sticker_sheets(&mut self, p: PlayerId, mut defs: Vec<Arc<CardDef>>) {
        if defs.len() > 3 {
            self.rng.shuffle(&mut defs);
            defs.truncate(3);
        }
        let sheets: Vec<Vec<StickerEntry>> = defs
            .into_iter()
            .map(|d| d.seat.sticker_sheet.iter().cloned().map(|spec| StickerEntry { spec, used: false }).collect())
            .collect();
        self.seat.sticker_sheets.insert(p, sheets);
    }

    /// 牌手当前的门票指示物数量（{TK}）。
    pub fn tickets_of(&self, p: PlayerId) -> i32 {
        self.player(p).counters.get(&ticket_counter()).copied().unwrap_or(0)
    }

    /// 某个对象身上当前的贴纸列表。
    pub fn stickers_on(&self, id: ObjectId) -> &[AppliedSticker] {
        self.seat.stickers.get(&id).map_or(&[], |v| v.as_slice())
    }

    /// 没配贴纸页时，从卡牌库随机抽 3 张贴纸页（SUNF）自动补齐。
    fn ensure_sticker_sheets(&mut self, p: PlayerId) {
        if self.seat.sticker_sheets.contains_key(&p) {
            return;
        }
        let Some(lib) = self.card_library.clone() else { return };
        let mut names: Vec<String> = lib
            .index
            .faces
            .iter()
            .filter(|(_, f)| f.types.has_subtype("Stickers"))
            .map(|(n, _)| n.clone())
            .collect();
        names.sort();
        self.rng.shuffle(&mut names);
        let mut defs = Vec::new();
        for n in names {
            if let Some(d) = lib.get(&n) {
                if !d.seat.sticker_sheet.is_empty() {
                    defs.push(d);
                    if defs.len() >= 3 {
                        break;
                    }
                }
            }
        }
        self.set_sticker_sheets(p, defs);
    }

    /// 列出 `p` 的三张贴纸页上当前可用且门票够付的贴纸：(sheet_idx, entry_idx, &StickerSpec)。
    fn available_stickers(&self, p: PlayerId, kind: Option<StickerKind>, max_tickets: Option<i32>, no_ticket_cost: bool) -> Vec<(usize, usize, StickerSpec)> {
        let budget = if no_ticket_cost { i32::MAX } else { self.tickets_of(p) };
        let cap = max_tickets.unwrap_or(i32::MAX);
        let Some(sheets) = self.seat.sticker_sheets.get(&p) else { return vec![] };
        let mut out = Vec::new();
        for (si, sheet) in sheets.iter().enumerate() {
            for (ei, entry) in sheet.iter().enumerate() {
                if entry.used {
                    continue;
                }
                if kind.is_some_and(|k| k != entry.spec.kind) {
                    continue;
                }
                if entry.spec.tickets > budget || entry.spec.tickets > cap {
                    continue;
                }
                out.push((si, ei, entry.spec.clone()));
            }
        }
        out
    }

    /// 结算 `PutSticker`。
    pub(crate) fn exec_put_sticker(&mut self, item: &StackItem, spec: &PutStickerSpec, mut answer: Option<Action>) -> Result<NodeResult, EngineError> {
        let you = item.controller;
        let src = item.source;
        self.ensure_sticker_sheets(you);
        let max_t = spec.max_tickets.as_ref().map(|a| self.amount(a, item).max(0));

        // 1. 先确定要贴在哪个对象身上
        let target = if let Some(t) = self.seat.sticker_target {
            t
        } else if let Some(who) = &spec.defined {
            let Some(&Target::Object(id)) = self.who(who, item).first() else {
                return Ok(NodeResult::Done);
            };
            self.seat.sticker_target = Some(id);
            id
        } else if let Some(valid) = &spec.choices {
            let candidates: Vec<ObjectId> = self
                .cards_in_zones(&[spec.choice_zone])
                .into_iter()
                .filter(|&id| self.card_matches(valid, id, src, you))
                .collect();
            if candidates.is_empty() {
                return Ok(NodeResult::Done);
            }
            // 先看看有没有任何贴得上的贴纸，没贴纸可贴就直接结束
            if self.available_stickers(you, spec.kind, max_t, spec.no_ticket_cost).is_empty() {
                return Ok(NodeResult::Done);
            }
            match answer.take() {
                None => {
                    return Ok(NodeResult::Need(Decision::PickCards {
                        player: you,
                        source: Some(src),
                        purpose: Purpose::ChooseStickerTarget,
                        options: candidates,
                        min: if spec.optional { 0 } else { 1 },
                        max: 1,
                    }));
                }
                Some(Action::PickCards { cards }) => {
                    let Some(&chosen) = cards.first() else {
                        return Ok(NodeResult::Done);
                    };
                    self.seat.sticker_target = Some(chosen);
                    chosen
                }
                Some(a) => return Err(EngineError::Illegal(format!("要选贴贴纸的对象，不能 {a:?}"))),
            }
        } else {
            return Ok(NodeResult::Done);
        };

        // 2. 从可用贴纸里挑一张贴上去
        let avail = self.available_stickers(you, spec.kind, max_t, spec.no_ticket_cost);
        if avail.is_empty() {
            self.seat.sticker_target = None;
            return Ok(NodeResult::Done);
        }
        let pick = match answer.take() {
            None => {
                let options: Vec<Opt> = avail.iter().map(|(_, _, s)| Opt::Text(sticker_label(s))).collect();
                return Ok(NodeResult::Need(Decision::PickOptions {
                    player: you,
                    source: Some(src),
                    purpose: Purpose::ChooseSticker,
                    options,
                    min: if spec.optional { 0 } else { 1 },
                    max: 1,
                }));
            }
            Some(Action::PickOptions { picks }) => picks.first().copied(),
            Some(a) => return Err(EngineError::Illegal(format!("要选一张贴纸，不能 {a:?}"))),
        };
        self.seat.sticker_target = None;
        let Some(idx) = pick.filter(|&i| i < avail.len()) else {
            return Ok(NodeResult::Done);
        };
        let (si, ei, chosen_spec) = avail[idx].clone();
        if !spec.no_ticket_cost && chosen_spec.tickets > 0 {
            let tk = ticket_counter();
            let entry = self.player_mut(you).counters.entry(tk).or_insert(0);
            *entry = (*entry - chosen_spec.tickets).max(0);
        }
        if let Some(sheet) = self.seat.sticker_sheets.get_mut(&you).and_then(|s| s.get_mut(si)) {
            if let Some(e) = sheet.get_mut(ei) {
                e.used = true;
            }
        }
        let kind = chosen_spec.kind;
        let vowels = chosen_spec.word.as_deref().map(unique_vowels).unwrap_or(0);
        self.seat.stickers.entry(target).or_default().push(AppliedSticker {
            owner: you,
            sheet_idx: si,
            entry_idx: ei,
            spec: chosen_spec,
        });
        let mem = self.memory_mut(src);
        let placed = mem.stored.get("StickersPlaced").copied().unwrap_or(0) + 1;
        mem.stored.insert("StickersPlaced".into(), placed);
        mem.stored.insert("StickerUniqueVowels".into(), vowels);
        self.refresh();
        self.emit(Event::StickerPlaced { player: you, card: target, kind });
        Ok(NodeResult::Done)
    }

    /// 123.5：对象换区时，去公开区域（战场、坟场、放逐区、堆叠、命令区）保留贴纸；
    /// 去隐藏区域（手牌、牌库）时贴纸脱落并返回原贴纸页。
    pub(crate) fn carry_stickers(&mut self, old: ObjectId, new: ObjectId, to: Zone) {
        let Some(stks) = self.seat.stickers.remove(&old) else { return };
        if matches!(to, Zone::Battlefield | Zone::Graveyard | Zone::Exile | Zone::Stack | Zone::Command | Zone::PhasedOut) {
            self.seat.stickers.insert(new, stks);
        } else {
            for s in stks {
                if let Some(sheet) = self.seat.sticker_sheets.get_mut(&s.owner).and_then(|v| v.get_mut(s.sheet_idx)) {
                    if let Some(entry) = sheet.get_mut(s.entry_idx) {
                        entry.used = false;
                    }
                }
            }
        }
    }

    /// 第 6 层：把对象自身贴着的异能贴纸套进特征值。
    pub(crate) fn sticker_abilities_layer(&self, cur: &mut HashMap<ObjectId, Characteristics>) {
        if self.seat.stickers.is_empty() {
            return;
        }
        for (id, c) in cur.iter_mut() {
            let Some(stks) = self.seat.stickers.get(id) else { continue };
            for s in stks.iter().filter(|s| s.spec.kind == StickerKind::Ability) {
                apply_ability_sticker(c, &s.spec);
            }
        }
    }

    /// 第 7b 层（CR 123.3d）：最新贴上的攻防贴纸设定生物的基础力量和防御力。
    pub(crate) fn sticker_pt_layer(&self, cur: &mut HashMap<ObjectId, Characteristics>) {
        if self.seat.stickers.is_empty() {
            return;
        }
        let sharers = self.worn_sharers();
        for (id, c) in cur.iter_mut() {
            if !c.is(CardType::Creature) {
                continue;
            }
            // 自己身上没贴的，看索拉弗洛拉身上的
            let host = std::iter::once(*id).chain(sharers.iter().copied().filter(|&h| self.worn_shared_with(h, *id))).find(|h| self.seat.stickers.get(h).is_some_and(|v| v.iter().any(|s| s.spec.kind == StickerKind::PT)));
            let Some(stks) = host.and_then(|h| self.seat.stickers.get(&h)) else { continue };
            if let Some((pw, th)) = stks.iter().rev().find_map(|s| (s.spec.kind == StickerKind::PT).then_some(s.spec.pt).flatten()) {
                c.power = Some(pw);
                c.toughness = Some(th);
            }
        }
    }

    /// 一个永久物上所有攻防贴纸的力量总和、防御力总和（Ambassador Blorpityblorpboop）。
    pub(crate) fn sticker_pt_sum(&self, id: ObjectId) -> (i32, i32) {
        let Some(stks) = self.seat.stickers.get(&id) else { return (0, 0) };
        let mut p = 0;
        let mut t = 0;
        for s in stks {
            if s.spec.kind == StickerKind::PT {
                if let Some((pw, th)) = s.spec.pt {
                    p += pw;
                    t += th;
                }
            }
        }
        (p, t)
    }

    /// 评估 `Count$CardStickers.*`。
    pub(crate) fn count_card_stickers(&self, source: ObjectId, q: &CardStickerQuery) -> i32 {
        let stks = self.stickers_on(source);
        match q {
            CardStickerQuery::All => stks.len() as i32,
            CardStickerQuery::Kind(k) => stks.iter().filter(|s| s.spec.kind == *k).count() as i32,
            CardStickerQuery::NameMinLetters(min) => stks
                .iter()
                .filter(|s| s.spec.kind == StickerKind::Name)
                .filter(|s| s.spec.word.as_deref().map_or(0, |w| w.chars().filter(|c| c.is_ascii_alphabetic()).count()) >= *min)
                .count() as i32,
            CardStickerQuery::NameMaxLetters(max) => stks
                .iter()
                .filter(|s| s.spec.kind == StickerKind::Name)
                .filter(|s| s.spec.word.as_deref().map_or(0, |w| w.chars().filter(|c| c.is_ascii_alphabetic()).count()) <= *max)
                .count() as i32,
            CardStickerQuery::NameLetter(ch) => stks
                .iter()
                .filter(|s| s.spec.kind == StickerKind::Name)
                .map(|s| s.spec.word.as_deref().map_or(0, |w| w.chars().filter(|c| c.to_ascii_lowercase() == *ch).count()) as i32)
                .sum(),
            CardStickerQuery::NameStartsWithChosenType => {
                let chosen = self.memory(source).and_then(|m| m.chosen_types.first()).and_then(|s| s.chars().next()).map(|c| c.to_ascii_lowercase());
                let Some(ch) = chosen else { return 0 };
                stks.iter()
                    .filter(|s| s.spec.kind == StickerKind::Name)
                    .filter(|s| s.spec.word.as_deref().and_then(|w| w.chars().next()).is_some_and(|c| c.to_ascii_lowercase() == ch))
                    .count() as i32
            }
        }
    }

    /// 把对象 `o` 身上的所有异能贴纸复制给 `c`（`GainsStickerAbilitiesOf` / `GainsStickerAbilitiesOfDefined`）。
    pub(crate) fn copy_sticker_abilities_to(&self, o: ObjectId, c: &mut Characteristics) {
        let Some(stks) = self.seat.stickers.get(&o) else { return };
        for s in stks.iter().filter(|s| s.spec.kind == StickerKind::Ability) {
            apply_ability_sticker(c, &s.spec);
        }
    }
}

pub(crate) fn apply_ability_sticker(c: &mut Characteristics, spec: &StickerSpec) {
    for k in &spec.keywords {
        if !c.keywords.contains(k) {
            c.keywords.push(k.clone());
        }
    }
    for a in &spec.activated {
        c.granted.push(crate::card::activated::Granted::Activated(a.clone()));
    }
    for m in &spec.mana_abilities {
        c.granted.push(crate::card::activated::Granted::Mana(m.clone()));
    }
    for t in &spec.triggers {
        c.granted.push(crate::card::activated::Granted::Trigger(t.clone()));
    }
    for st in &spec.statics {
        c.granted.push(crate::card::activated::Granted::Static(st.clone()));
    }
}
