//! 第 3 层：文字改变效果（612、613.1c）。
//!
//! 引擎里的牌是编译好的定义，「文字」只在脚本原文里还在，所以文字改变＝改写原文再重编一份定义，
//! 换进对象（`Obj::def`）；之后第 4–7 层照常从它算起。多个文字改变按时间戳（crate::order）依次套。
//! 对象换了定义（复制、转化……）就以新的定义为底子重新套；效果都结束了就换回底子。

use std::collections::BTreeMap;
use std::sync::Arc;

use crate::card::effects::flow_rare::{replace_word, WordKind};
use crate::card::{CardDef, Who};
use crate::decision::{Action, Decision, EngineError, Opt, Purpose};
use crate::ids::ObjectId;
use crate::mana::Color;
use crate::resolve::NodeResult;
use crate::state::{Game, StackItem, Zone};

use crate::effects::Res;

#[derive(Clone, Debug)]
enum TextFx {
    /// 把一个词换成另一个
    Word { from: String, to: String, kind: WordKind },
    /// 换上另一个对象的规则文字框。`snapshot`：另一方（文字改变之前的）定义，它离场后照这份继续换着
    Box { other: ObjectId, snapshot: Arc<CardDef> },
    /// 有另一张牌的全部文字（名字、费用、颜色、类别、异能、攻防），另加几条起动式异能（crate::statics）
    Full { other: ObjectId, extra: Vec<crate::card::Activated> },
}

#[derive(Clone, Debug)]
struct TextEntry {
    timestamp: u64,
    obj: ObjectId,
    fx: TextFx,
    until_eot: bool,
    /// 「只要……还在战场上」：这个对象离场效果就结束
    while_present: Option<ObjectId>,
}

#[derive(Clone, Debug, Default)]
pub struct TextState {
    entries: Vec<TextEntry>,
    /// 对象 → (套文字改变之前的定义, 上次换进去的定义, 套了哪些效果（时间戳）)
    base: BTreeMap<ObjectId, (Arc<CardDef>, Arc<CardDef>, Vec<u64>)>,
    /// 结算到一半：已经选好的「换掉的词」
    pending_from: Option<String>,
}

fn color_word(c: Color) -> &'static str {
    match c {
        Color::W => "White",
        Color::U => "Blue",
        Color::B => "Black",
        Color::R => "Red",
        Color::G => "Green",
    }
}

fn words(kind: WordKind) -> Vec<String> {
    match kind {
        WordKind::Color => Color::ALL.iter().map(|&c| color_word(c).to_string()).collect(),
        WordKind::BasicLandType => ["Plains", "Island", "Swamp", "Mountain", "Forest"].iter().map(|s| s.to_string()).collect(),
        WordKind::CreatureType => include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/data/creature_types.txt")).lines().map(str::trim).filter(|l| !l.is_empty()).map(String::from).collect(),
    }
}

fn opt_of(kind: WordKind, w: &str) -> Opt {
    match kind {
        WordKind::Color => Color::ALL.iter().copied().find(|&c| color_word(c) == w).map(Opt::Color).unwrap_or(Opt::Subtype(w.to_string())),
        _ => Opt::Subtype(w.to_string()),
    }
}

impl Game {
    /// 结算「改写文字」：先选换掉的词、再选换成的词（固定的不问），然后登记。
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn text_change(&mut self, who: &Who, kind: WordKind, from: &Option<String>, to: &Option<String>, forbidden: &[String], permanent: bool, item: &StackItem, answer: Option<Action>) -> Res {
        let src = item.source;
        let you = item.controller;
        let all = words(kind);
        let mut answer = answer;
        let from = match from {
            Some(f) => f.clone(),
            None => match self.flow3.text.pending_from.clone() {
                Some(f) => f,
                None => match answer.take() {
                    None => return Ok(NodeResult::Need(Decision::PickOptions { player: you, source: Some(src), purpose: Purpose::TextFrom, options: all.iter().map(|w| opt_of(kind, w)).collect(), min: 1, max: 1 })),
                    Some(Action::PickOptions { picks }) if picks.len() == 1 && picks[0] < all.len() => {
                        let f = all[picks[0]].clone();
                        self.flow3.text.pending_from = Some(f.clone());
                        f
                    }
                    Some(a) => return Err(EngineError::Illegal(format!("要选换掉的词，不能 {a:?}"))),
                },
            },
        };
        let to = match to {
            Some(t) => t.clone(),
            None => {
                let cands: Vec<String> = all.iter().filter(|w| **w != from && !forbidden.contains(w)).cloned().collect();
                match answer.take() {
                    None => return Ok(NodeResult::Need(Decision::PickOptions { player: you, source: Some(src), purpose: Purpose::TextTo, options: cands.iter().map(|w| opt_of(kind, w)).collect(), min: 1, max: 1 })),
                    Some(Action::PickOptions { picks }) if picks.len() == 1 && picks[0] < cands.len() => cands[picks[0]].clone(),
                    Some(a) => return Err(EngineError::Illegal(format!("要选换成的词，不能 {a:?}"))),
                }
            }
        };
        self.flow3.text.pending_from = None;
        for obj in self.who_objects(who, item) {
            if matches!(self.obj(obj).zone, Zone::Battlefield | Zone::Stack) {
                let timestamp = self.next_timestamp();
                self.flow3.text.entries.push(TextEntry { timestamp, obj, fx: TextFx::Word { from: from.clone(), to: to.clone(), kind }, until_eot: !permanent, while_present: None });
            }
        }
        self.refresh();
        Ok(NodeResult::Done)
    }

    /// 两个对象互换规则文字框。`while_present`：只在这个对象（来源）在场期间有效；为空就一直有效，
    /// 一方离场另一方也不复原（集换卡牌死侍）。
    pub(crate) fn text_exchange(&mut self, a: ObjectId, b: ObjectId, while_present: Option<ObjectId>) {
        let timestamp = self.next_timestamp();
        let (sa, sb) = (self.text_base(a), self.text_base(b));
        self.flow3.text.entries.push(TextEntry { timestamp, obj: a, fx: TextFx::Box { other: b, snapshot: sb }, until_eot: false, while_present });
        self.flow3.text.entries.push(TextEntry { timestamp, obj: b, fx: TextFx::Box { other: a, snapshot: sa }, until_eot: false, while_present });
        self.refresh();
    }

    /// 文字改变之前的定义（第 1 层算完、第 3 层之前）：可复制值看这份（707.2，文字改变不是可复制值）。
    pub(crate) fn text_base(&self, id: ObjectId) -> Arc<CardDef> {
        match self.flow3.text.base.get(&id) {
            Some((b, last, _)) if Arc::ptr_eq(last, &self.pre_cost(id)) => b.clone(),
            _ => self.pre_cost(id),
        }
    }

    /// 这个永久物的规则文字框被交换过：(另一方还在场时的编号, 另一方的牌名)。界面据此挂「文字栏已交换」。
    pub fn text_exchanged_with(&self, id: ObjectId) -> Option<(Option<ObjectId>, String)> {
        let here = |o: ObjectId| matches!(self.obj(o).zone, Zone::Battlefield | Zone::Stack);
        self.flow3.text.entries.iter().filter(|e| e.obj == id).max_by_key(|e| e.timestamp).and_then(|e| match &e.fx {
            TextFx::Box { other, snapshot } => Some((here(*other).then_some(*other), if here(*other) { self.text_base(*other).name.clone() } else { snapshot.name.clone() })),
            _ => None,
        })
    }

    pub(crate) fn text_end_of_turn(&mut self) {
        if self.flow3.text.entries.iter().any(|e| e.until_eot) {
            self.flow3.text.entries.retain(|e| !e.until_eot);
            self.refresh();
        }
    }

    /// 第 3 层：把文字改变套进对象的定义。
    pub(crate) fn text_refresh(&mut self) {
        // 静态能力给的（「文字里的颜色词都换成选定的颜色」，crate::statics）：每次重算，不存进效果表
        let from_statics: Vec<TextEntry> = self
            .stx_color_word_changes()
            .into_iter()
            .map(|(obj, timestamp, from, to)| TextEntry { timestamp, obj, fx: TextFx::Word { from: color_word(from).to_string(), to: color_word(to).to_string(), kind: crate::card::effects::flow_rare::WordKind::Color }, until_eot: false, while_present: None })
            .collect();
        // 「有你坟场顶那张牌的全部文字」：看文字改变之前的定义
        let base_of = |id: ObjectId| self.flow3.text.base.get(&id).filter(|(_, last, _)| Arc::ptr_eq(last, &self.pre_cost(id))).map(|(b, _, _)| b.clone()).unwrap_or_else(|| self.pre_cost(id));
        let full: Vec<TextEntry> = self
            .stx_full_text_changes(&base_of)
            .into_iter()
            .map(|(obj, timestamp, other, extra)| TextEntry { timestamp, obj, fx: TextFx::Full { other, extra }, until_eot: false, while_present: None })
            .collect();
        let from_statics: Vec<TextEntry> = from_statics.into_iter().chain(full).collect();
        if self.flow3.text.entries.is_empty() && self.flow3.text.base.is_empty() && from_statics.is_empty() {
            return;
        }
        let here = |g: &Game, id: ObjectId| matches!(g.obj(id).zone, Zone::Battlefield | Zone::Stack);
        // 对象离开了（换区就是新对象，400.7），或「只要来源在场」的来源离开了：效果结束。
        // 交换的另一方离开不结束（611.2a：没说到何时为止就一直有效），之后照它离场前的文字框换着
        let entries: Vec<TextEntry> = std::mem::take(&mut self.flow3.text.entries)
            .into_iter()
            .filter(|e| here(self, e.obj) && e.while_present.map_or(true, |s| here(self, s)))
            .map(|mut e| {
                if let TextFx::Box { other, snapshot } = &mut e.fx {
                    if here(self, *other) {
                        *snapshot = self.text_base(*other);
                    }
                }
                e
            })
            .collect();
        // 底子：上次换进去的还在就沿用原来的底子，否则（别的效果换了定义）以现在的为底子
        let stored = entries;
        let entries: Vec<TextEntry> = stored.iter().cloned().chain(from_statics).collect();
        let mut ids: Vec<ObjectId> = entries.iter().map(|e| e.obj).collect();
        ids.extend(self.flow3.text.base.keys().copied());
        ids.sort();
        ids.dedup();
        let mut bases: BTreeMap<ObjectId, Arc<CardDef>> = BTreeMap::new();
        for &id in &ids {
            let cur = self.pre_cost(id);
            let base = match self.flow3.text.base.get(&id) {
                Some((b, last, _)) if Arc::ptr_eq(last, &cur) => b.clone(),
                _ => cur,
            };
            bases.insert(id, base);
        }
        let mut new_base = BTreeMap::new();
        for &id in &ids {
            let base = bases[&id].clone();
            let mut mine: Vec<&TextEntry> = entries.iter().filter(|e| e.obj == id).collect();
            if mine.is_empty() || !here(self, id) {
                // 都结束了：换回底子（离开了的对象不用管）
                if here(self, id) && !Arc::ptr_eq(&self.pre_cost(id), &base) {
                    self.text_put(id, base);
                }
                continue;
            }
            // 按时间戳依次套（613.7）
            mine.sort_by_key(|e| e.timestamp);
            // 「全部文字」换了哪张牌也算进记账（换了就重来）
            let applied: Vec<u64> = mine.iter().map(|e| match e.fx { TextFx::Full { other, .. } => e.timestamp ^ ((other.0 as u64) << 40), _ => e.timestamp }).collect();
            // 底子与效果都没变、也没有交换（另一方可能变了）：上次的结果照用，不重编
            if let Some((b, last, a)) = self.flow3.text.base.get(&id) {
                if Arc::ptr_eq(b, &base) && *a == applied && Arc::ptr_eq(last, &self.pre_cost(id)) && mine.iter().all(|e| !matches!(e.fx, TextFx::Box { .. })) {
                    new_base.insert(id, (base, last.clone(), applied));
                    continue;
                }
            }
            let mut def = base.clone();
            for e in mine {
                def = match &e.fx {
                    TextFx::Word { from, to, kind } => rewrite(&def, from, to, *kind).unwrap_or(def),
                    TextFx::Box { other, snapshot } => {
                        let theirs = if here(self, *other) { bases.get(other).cloned().unwrap_or_else(|| self.pre_cost(*other)) } else { snapshot.clone() };
                        Arc::new(swap_box(&def, &theirs))
                    }
                    TextFx::Full { other, extra } => {
                        let mut d = (*self.pre_cost(*other)).clone();
                        d.activated.extend(extra.iter().cloned());
                        // 自己的那条「有……的全部文字」留着（换了文字它也还在起作用）
                        d.statics.extend(def.statics.iter().filter(|s| matches!(&s.def, crate::card::StaticDef::Stx(b) if matches!(**b, crate::card::statics::restrictions::StxStatic::GainTextOfTop { .. }))).cloned());
                        Arc::new(d)
                    }
                };
            }
            if !Arc::ptr_eq(&self.pre_cost(id), &def) {
                self.text_put(id, def.clone());
            }
            new_base.insert(id, (base, self.pre_cost(id), applied));
        }
        self.flow3.text.base = new_base;
        self.flow3.text.entries = stored;
    }

    /// 换进定义；堆叠上的咒语连同它要结算的异能一起换（目标位数不变时）。
    fn text_put(&mut self, id: ObjectId, def: Arc<CardDef>) {
        if self.obj(id).zone == Zone::Stack {
            if let Some(sp) = def.spell.as_ref().filter(|s| s.modes.is_none()) {
                for s in self.stack.iter_mut().filter(|s| s.card == Some(id)) {
                    if s.ability.as_ref().is_some_and(|a| a.slots.len() == sp.slots.len()) {
                        s.ability = Some(Arc::new(sp.clone()));
                    }
                }
            }
        }
        self.set_face(id, def);
    }
}

/// 改写原文再重编；编不出来（没有原文、多面牌）就不改。
fn rewrite(def: &Arc<CardDef>, from: &str, to: &str, kind: WordKind) -> Option<Arc<CardDef>> {
    let src = def.source.as_ref()?;
    let text = replace_word(src, from, to, kind);
    if text == **src {
        return Some(def.clone());
    }
    // 多面牌存的是整张的原文，按整张重编（各面一起改）；单面牌按这一面
    let mut new = if def.faces.is_empty() { CardDef::parse_face(&text).ok()? } else { CardDef::parse(&text).ok()? };
    new.tokens = def.tokens.clone();
    new.border = def.border;
    for f in &mut new.faces {
        let f = Arc::make_mut(f);
        f.tokens = def.tokens.clone();
        f.border = def.border;
    }
    Some(Arc::new(new))
}

/// 换上另一个对象的规则文字框：关键字与各种异能（牌名、费用、类别、攻防不动）。
fn swap_box(mine: &CardDef, other: &CardDef) -> CardDef {
    let mut tokens = mine.tokens.clone();
    tokens.extend(other.tokens.iter().map(|(k, v)| (k.clone(), v.clone())));
    CardDef {
        keywords: other.keywords.clone(),
        spell: other.spell.clone(),
        activated: other.activated.clone(),
        mana_abilities: other.mana_abilities.clone(),
        triggers: other.triggers.clone(),
        statics: other.statics.clone(),
        replacements: other.replacements.clone(),
        tokens,
        source: None,
        ..mine.clone()
    }
}
