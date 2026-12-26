//! 计数表达式取值（card/count/mod.rs 编译出来的 [`CountExpr`]）。

pub(crate) mod history;
pub(crate) mod turn_stats;


use crate::card::count::{CountExpr, MathOp, PlayerQty, PlayerSet, Qty, TurnStat};
use crate::card::CardType;
use crate::ids::{ObjectId, PlayerId};
use crate::state::{Game, Target, TriggerCtx};

impl Game {
    pub(crate) fn eval_expr(&self, e: &CountExpr, source: ObjectId, you: PlayerId, x: u32, ctx: &TriggerCtx) -> i32 {
        let _filter_ctx = crate::track::FilterCtxGuard::enter_if_nonempty(source, x, ctx);
        let ev = |e: &CountExpr| self.eval_expr(e, source, you, x, ctx);
        match e {
            CountExpr::Num(n) => *n,
            CountExpr::Simple(a) => self.eval_amount(a, source, you, x, ctx),
            CountExpr::Math(inner, op) => math(ev(inner), op, &ev),
            CountExpr::InZones { zones, valid, per } => {
                let cards: Vec<ObjectId> = self.cards_in_zones(zones).into_iter().filter(|&id| self.card_matches(valid, id, source, you)).collect();
                match per {
                    // 只数个数时，筛选里写了牌手的（`Player.You+hasInitiative`）也把符合的牌手数进去
                    None => cards.len() as i32 + self.count_valid_players(valid, source, you),
                    Some(q) => self.qty(&cards, q, source, you),
                }
            }
            CountExpr::Of { who, qty } => {
                let targets = self.who_at(who, source, you, x, ctx);
                let cards: Vec<ObjectId> = targets.iter().filter_map(|t| if let Target::Object(o) = t { Some(*o) } else { None }).collect();
                match qty {
                    // `Count$RememberedSize` 数记住的全部条目（含牌手，如苦髅畸、探索诱惑）；
                    // `Remembered$Amount` 只数牌（黑暗交易等 RepeatPlayers$ 场景不能把当前牌手算进弃牌数）
                    Qty::TotalSize if matches!(who, crate::card::Who::Defined(crate::card::Defined::Mem(crate::card::effects::flow::MemRef::Remembered))) => {
                        targets.len() as i32 + self.fxp_counted(source)
                    }
                    Qty::TotalSize => targets.len() as i32,
                    // 张数把牌手也算上（点名的牌手）；但「记住的」只数牌：按牌手重复（RepeatPlayers$）时当前那位牌手也记在里面，
                    // Forge 的 Remembered$Amount 也只数牌。黑暗交易「抓弃掉的张数减一」把牌手算进去，多抓了一张
                    Qty::Amount if matches!(who, crate::card::Who::Defined(crate::card::Defined::Mem(crate::card::effects::flow::MemRef::Remembered))) => {
                        cards.len() as i32 + self.fxp_counted(source)
                    }
                    Qty::Amount => targets.len() as i32,
                    // 点名的是牌手（`TriggeredCardController$Valid Land.YouCtrl`）：数的是战场上相对他符合的，
                    // 不是拿牌手自己去对（古语术士地图「若该牌手操控的地比你多」永远不成立）
                    Qty::Valid(v) if !v.is_players_only() && matches!(who, crate::card::Who::Defined(d) if crate::card::filter::players_defined::is_player_defined(d)) => {
                        let players: Vec<PlayerId> = targets.iter().filter_map(|t| if let Target::Player(p) = t { Some(*p) } else { None }).collect();
                        self.player_qty(&players, &crate::card::count::PlayerQty::Valid(v.clone()), source)
                    }
                    q => self.qty(&cards, q, source, you),
                }
            }
            CountExpr::Compare { lhs, cmp, rhs, then, els } => {
                if cmp.test(ev(lhs), ev(rhs)) {
                    ev(then)
                } else {
                    ev(els)
                }
            }
            CountExpr::Cond { cond, then, els } => {
                let o = self.obj(source);
                if self.condition_at(cond, source, you, o.kicked, x, ctx) {
                    ev(then)
                } else {
                    ev(els)
                }
            }
            CountExpr::Players { set, qty } => {
                let players: Vec<PlayerId> = match set {
                    PlayerSet::All => self.alive(),
                    PlayerSet::Opponents => self.opponents(you),
                    PlayerSet::Lost => self.players.iter().filter(|p| p.lost).map(|p| p.id).collect(),
                    PlayerSet::You => vec![you],
                    PlayerSet::Defined(w) => self.who_at(w, source, you, x, ctx).into_iter().filter_map(|t| if let Target::Player(p) = t { Some(p) } else { None }).collect(),
                };
                self.player_qty(&players, qty, source)
            }
            CountExpr::Kicked(a, b) => {
                let kicked = self.resolving.as_ref().filter(|r| r.item.source == source).map_or(self.obj(source).kicked, |r| r.item.kicked);
                if kicked {
                    *a
                } else {
                    *b
                }
            }
            CountExpr::Domain => {
                let basics = ["Plains", "Island", "Swamp", "Mountain", "Forest"];
                basics.iter().filter(|b| self.permanents_of(you).into_iter().any(|p| self.chars(p).is(CardType::Land) && self.chars(p).types.has_subtype(b))).count() as i32
            }
            CountExpr::Devotion(cols) => {
                self.permanents_of(you)
                    .into_iter()
                    .map(|p| {
                        let cost = &self.obj(p).def.mana_cost;
                        // 混血、菲瑞克西亚符号也是那色的符号；一个符号只数一次（700.5、700.5a）
                        cols.iter().map(|c| cost.colored[c.index()] as i32).sum::<i32>()
                            + cost.shards.iter().filter(|s| s.colors().iter().any(|c| cols.contains(c))).count() as i32
                    })
                    .sum::<i32>()
                    // 「献身多 1」（crate::statics）
                    + self.stx_devotion_bonus(you)
            }
            CountExpr::ChosenNumber => self.memory(source).and_then(|m| m.chosen_number).unwrap_or(0),
            CountExpr::Stored { name, default } => match self.memory(source).and_then(|m| m.stored.get(name)) {
                Some(v) => *v,
                None => ev(default),
            },
            CountExpr::StartingLife => self.starting_life(you),
            CountExpr::Kw(k) => self.kw_count(k, source),
            CountExpr::Seat(s) => self.seat_count(s, source, you),
            CountExpr::ThisTurn(s) => {
                let t = &self.mem.turn;
                let get = |m: &std::collections::BTreeMap<PlayerId, i32>, p: PlayerId| m.get(&p).copied().unwrap_or(0);
                match s {
                    TurnStat::LifeYouGained => get(&t.life_gained, you),
                    TurnStat::LifeYouLost => get(&t.life_lost, you),
                    TurnStat::LifeOppsLost => self.opponents(you).into_iter().map(|p| get(&t.life_lost, p)).sum(),
                    TurnStat::YouDrew => get(&t.drew, you),
                    TurnStat::YouFacedDilemma => get(&t.dilemmas, you),
                    TurnStat::YouBegunExtraTurnThisGame => get(&self.fx.extra_turns_begun, you),
                    TurnStat::Cast(v) => t.cast.iter().filter(|&&c| self.card_matches(v, c, source, you)).count() as i32,
                    TurnStat::DiedOrPutIntoGraveyard(v, per) => {
                        let cards: Vec<ObjectId> = t.to_graveyard.iter().copied().filter(|&c| self.card_matches(v, c, source, you)).collect();
                        match per {
                            None => cards.len() as i32,
                            Some(q) => self.qty(&cards, q, source, you),
                        }
                    }
                }
            }
            CountExpr::More(m) => self.eval_more(m, source, you, x, ctx),
            CountExpr::Cnt(c) => self.eval_cnt(c, source, you, x, ctx),
        }
    }

    pub(crate) fn qty_of(&self, cards: &[ObjectId], q: &Qty, source: ObjectId, you: PlayerId) -> i32 {
        self.qty(cards, q, source, you)
    }

    pub(crate) fn player_qty_of(&self, players: &[PlayerId], q: &PlayerQty, source: ObjectId) -> i32 {
        self.player_qty(players, q, source)
    }

    fn qty(&self, cards: &[ObjectId], q: &Qty, source: ObjectId, you: PlayerId) -> i32 {
        let one = |id: ObjectId, q: &Qty| -> i32 {
            let c = self.chars(id);
            match q {
                Qty::Power => c.power.unwrap_or(0),
                Qty::Toughness => c.toughness.unwrap_or(0),
                Qty::ManaValue => self.mana_value_of(id) as i32,
                // `CardCounters.ALL`：身上各种指示物的总数
                Qty::Counters(k) if k.is_total() => self.obj(id).counters.values().filter(|&&n| n > 0).sum(),
                Qty::Counters(k) => self.obj(id).counters.get(k).copied().unwrap_or(0),
                Qty::SumPT => c.power.unwrap_or(0) + c.toughness.unwrap_or(0),
                Qty::ManaSpent => self.mana_spent_of(id, None, you),
                Qty::Converge => self.converge_of(id),
                Qty::Cnt(c) => self.cnt_qty(&[id], c, source, you),
                Qty::NotedTypes => self.memory(id).map_or(0, |m| m.stored.keys().filter(|k| k.starts_with(crate::card::effects::flow::NOTED_TYPE)).count() as i32),
                Qty::StickerPower => self.sticker_pt_sum(id).0,
                Qty::StickerToughness => self.sticker_pt_sum(id).1,
                Qty::GenericMana => self.obj(id).def.mana_cost.generic as i32,
                _ => 0,
            }
        };
        match q {
            Qty::Lki(inner) => {
                let was: Vec<ObjectId> = cards.iter().map(|&id| self.left_battlefield_as(id).unwrap_or(id)).collect();
                self.qty(&was, inner, source, you)
            }
            Qty::Amount => cards.len() as i32,
            Qty::Cnt(c) => self.cnt_qty(cards, c, source, you),
            Qty::Valid(v) => cards.iter().filter(|&&id| self.card_matches(v, id, source, you)).count() as i32,
            Qty::Greatest(inner) => cards.iter().map(|&id| one(id, inner)).max().unwrap_or(0),
            Qty::Least(inner) => cards.iter().map(|&id| one(id, inner)).min().unwrap_or(0),
            Qty::CardTypes => {
                let mut types: Vec<CardType> = cards.iter().flat_map(|&id| self.chars(id).types.types.clone()).collect();
                types.sort();
                types.dedup();
                types.len() as i32
            }
            Qty::Colors => {
                let mut cols: Vec<usize> = cards.iter().flat_map(|&id| self.chars(id).colors.iter().map(|c| c.index()).collect::<Vec<_>>()).collect();
                cols.sort();
                cols.dedup();
                cols.len() as i32
            }
            Qty::SharesCardTypes => {
                let first = cards.first().map(|&id| self.chars(id).types.types.clone()).unwrap_or_default();
                if first.iter().any(|t| cards.iter().all(|&id| self.chars(id).is(*t))) { cards.len() as i32 } else { 0 }
            }
            Qty::DifferentNames => {
                let mut names: Vec<&str> = cards.iter().map(|&id| self.chars(id).name.as_str()).collect();
                names.sort();
                names.dedup();
                names.len() as i32
            }
            Qty::DifferentPowers | Qty::DifferentManaValues => {
                let mut v: Vec<i32> = cards
                    .iter()
                    .map(|&id| if *q == Qty::DifferentPowers { self.chars(id).power.unwrap_or(0) } else { self.mana_value_of(id) as i32 })
                    .collect();
                v.sort();
                v.dedup();
                v.len() as i32
            }
            Qty::DifferentManaCosts => {
                let mut costs: Vec<&crate::mana::ManaCost> = Vec::new();
                for &id in cards {
                    let def = &self.obj(id).def;
                    if !def.ext.no_mana_cost && !costs.contains(&&def.mana_cost) {
                        costs.push(&def.mana_cost);
                    }
                }
                costs.len() as i32
            }
            q => cards.iter().map(|&id| one(id, q)).sum(),
        }
    }

    fn player_qty(&self, players: &[PlayerId], q: &PlayerQty, source: ObjectId) -> i32 {
        // 正在算施放费用的牌已当作在堆叠上（601.2a），不算它原来那个区的张数
        let costing = crate::track::costing_spell();
        let len = |list: &[ObjectId]| list.iter().filter(|&&id| Some(id) != costing).count() as i32;
        let one = |p: PlayerId, q: &PlayerQty| -> i32 {
            let pl = self.player(p);
            match q {
                PlayerQty::Life => pl.life,
                PlayerQty::CardsInHand => len(&pl.hand),
                PlayerQty::CardsInLibrary => len(&pl.library),
                PlayerQty::CardsInGraveyard => len(&pl.graveyard),
                // 「YouCtrl」相对这位牌手
                PlayerQty::Valid(v) => self.battlefield.iter().filter(|&&id| self.card_matches(v, id, source, p)).count() as i32,
                PlayerQty::More(m) => self.eval_more_pqty(m, p, source),
                _ => 0,
            }
        };
        match q {
            PlayerQty::Amount => players.len() as i32,
            PlayerQty::Highest(inner) => players.iter().map(|&p| one(p, inner)).max().unwrap_or(0),
            PlayerQty::Lowest(inner) => players.iter().map(|&p| one(p, inner)).min().unwrap_or(0),
            q => players.iter().map(|&p| one(p, q)).sum(),
        }
    }
}

// 一律饱和：千年风暴叠几层伤害翻倍，5 亿多再翻两次会越过 i32 上限，普通乘法在正式版回绕成负数、整笔伤害被当 0 丢掉
fn math(n: i32, op: &MathOp, ev: &dyn Fn(&CountExpr) -> i32) -> i32 {
    match op {
        MathOp::Plus(e) => n.saturating_add(ev(e)),
        MathOp::Minus(e) => n.saturating_sub(ev(e)),
        MathOp::NMinus(e) => ev(e).saturating_sub(n),
        MathOp::Times(e) => n.saturating_mul(ev(e)),
        MathOp::Twice => n.saturating_mul(2),
        MathOp::Thrice => n.saturating_mul(3),
        MathOp::HalfUp => (n + 1).div_euclid(2),
        MathOp::HalfDown => n.div_euclid(2),
        MathOp::ThirdUp => (n + 2).div_euclid(3),
        MathOp::ThirdDown => n.div_euclid(3),
        MathOp::Negative => n.saturating_neg(),
        MathOp::Abs => n.saturating_abs(),
        MathOp::Mod(e) => {
            let d = ev(e);
            if d == 0 {
                0
            } else {
                n.checked_rem(d).unwrap_or(0)
            }
        }
        MathOp::Pow(e) => n.saturating_pow(ev(e).clamp(0, 31) as u32),
        MathOp::LimitMax(e) => n.min(ev(e)),
        MathOp::LimitMin(e) => n.max(ev(e)),
        MathOp::DivDown(e) => {
            let d = ev(e);
            if d == 0 {
                0
            } else {
                n.saturating_div(d)
            }
        }
        MathOp::DivUp(e) => {
            let d = ev(e);
            if d == 0 {
                0
            } else {
                n.saturating_div(d).saturating_add(if n.checked_rem(d).unwrap_or(0) == 0 { 0 } else { 1 })
            }
        }
    }
}
