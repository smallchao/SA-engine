//! 模糊测试：从全部能跑的牌里随机组套牌，双方每一步随机选合法动作，每步检查不变量、抓崩溃。
//! cargo run --example fuzz -- <cardsfolder 目录> [局数] [起始种子]

use std::collections::HashSet;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::Path;
use std::sync::Arc;

use mtg_engine::card::CardType;
use mtg_engine::{Action, CardDb, CardDef, Decision, Game, PlayerId, Zone};

struct Rand(u64);
impl Rand {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
}

fn walk(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path();
        if p.is_dir() {
            walk(&p, out);
        } else if p.extension().is_some_and(|x| x == "txt") {
            out.push(p);
        }
    }
}

/// 局面自洽：每个对象在且只在它所在区的列表里；看得到的视图里没有别人的手牌。
fn check_invariants(g: &Game) -> Result<(), String> {
    let mut seen = HashSet::new();
    let mut listed = |id: mtg_engine::ObjectId, zone: Zone| -> Result<(), String> {
        if !seen.insert(id) {
            return Err(format!("{id:?} 出现在两个区"));
        }
        if g.obj(id).zone != zone {
            return Err(format!("{id:?}（{}）在 {zone:?} 列表里，但对象记的是 {:?}，后来成了 {:?}", g.obj(id).def.name, g.obj(id).zone, g.obj(id).moved_to.map(|m| (m, g.obj(m).zone))));
        }
        Ok(())
    };
    for &id in &g.battlefield {
        listed(id, Zone::Battlefield)?;
    }
    for p in &g.players {
        for (list, z) in [(&p.library, Zone::Library), (&p.hand, Zone::Hand), (&p.graveyard, Zone::Graveyard), (&p.exile, Zone::Exile), (&p.sideboard, Zone::Sideboard)] {
            for &id in list {
                listed(id, z)?;
                if g.obj(id).owner != p.id {
                    return Err(format!("{id:?} 在别人的 {z:?} 里"));
                }
            }
        }
    }
    for s in &g.stack {
        if let Some(c) = s.card {
            listed(c, Zone::Stack)?;
        }
    }
    for o in &g.objects {
        if matches!(o.zone, Zone::Battlefield | Zone::Library | Zone::Hand | Zone::Graveyard | Zone::Exile | Zone::Sideboard) && !seen.contains(&o.id) {
            return Err(format!("{:?}（{}）在 {:?} 但不在列表里", o.id, o.def.name, o.zone));
        }
    }
    // 视图里出现过的牌（带 owner 的对象才是牌；牌手也有 id，不能混）
    fn shown(v: &serde_json::Value, out: &mut std::collections::BTreeSet<u64>) {
        match v {
            serde_json::Value::Object(m) => {
                if let (Some(id), true) = (m.get("id").and_then(|x| x.as_u64()), m.contains_key("owner")) {
                    out.insert(id);
                }
                m.values().for_each(|x| shown(x, out));
            }
            serde_json::Value::Array(a) => a.iter().for_each(|x| shown(x, out)),
            _ => {}
        }
    }
    let mut seen_ids = std::collections::BTreeSet::new();
    shown(&serde_json::to_value(g.view_for(PlayerId(0))).unwrap(), &mut seen_ids);
    // 操控着对手回合时看得到他的手牌（722）
    // 「对手亮着手牌」一类静态能力（crate::statics）也看得到
    let sees_hand = g.controls_player(PlayerId(0), PlayerId(1)) || g.stx_hand_visible(PlayerId(1), PlayerId(0));
    // 从手里起动异能（忍术、循环……）时那张牌要亮出来（602.2a），它作为堆叠上的来源是公开的
    let revealed: Vec<_> = g.stack.iter().map(|s| s.source).collect();
    // 知识模型说他知道的（被亮出过、摆出来挑过）可以出现；其余一张都不许
    for &id in g.player(PlayerId(1)).hand.iter().filter(|&&id| !sees_hand && !revealed.contains(&id) && !g.knows(PlayerId(0), id)) {
        if seen_ids.contains(&(id.0 as u64)) {
            return Err(format!("座位 0 的视图里有对手手牌 {id:?}"));
        }
    }
    // 牌库：视图里出现的牌库牌必须是他知道的
    for p in [PlayerId(0), PlayerId(1)] {
        for &id in g.player(p).library.iter().filter(|&&id| !g.knows(PlayerId(0), id) && g.player(p).library.last() != Some(&id)) {
            if seen_ids.contains(&(id.0 as u64)) {
                return Err(format!("座位 0 的视图里有没看过的牌库牌 {id:?}"));
            }
        }
    }
    // 对手面朝下的牌只看得到面朝下的样子
    let view = g.view_for(PlayerId(0));
    for c in view.battlefield.iter().chain(view.stack.iter().map(|s| &s.source)) {
        if g.obj(c.id).form.face_down && !g.knows(PlayerId(0), c.id) && !g.stx_may_look(c.id, PlayerId(0)) && (c.real_name.is_some() || !c.name.is_empty()) {
            return Err(format!("座位 0 看得到对手面朝下的 {:?}", c.id));
        }
    }
    Ok(())
}

fn random_answer(g: &Game, r: &mut Rand) -> Option<(PlayerId, Action)> {
    let d = g.pending();
    let who = d.player()?;
    let a = match d {
        Decision::Priority { player } => {
            let acts = g.legal_actions(player);
            // 偏向做点事，免得一直让过
            if acts.len() > 1 && r.below(3) > 0 {
                acts[1 + r.below(acts.len() - 1)].clone()
            } else {
                Action::Pass
            }
        }
        Decision::DeclareAttackers { candidates, defenders, .. } => {
            Action::DeclareAttackers { attackers: candidates.iter().filter(|_| r.below(2) == 0).map(|c| (*c, defenders[0])).collect() }
        }
        Decision::DeclareBlockers { candidates, attackers, .. } => {
            let mut blocks = Vec::new();
            for &b in &candidates {
                let ok: Vec<_> = attackers.iter().copied().filter(|&a| g.can_block(b, a)).collect();
                if !ok.is_empty() && r.below(2) == 0 {
                    blocks.push((b, ok[r.below(ok.len())]));
                }
            }
            Action::DeclareBlockers { blocks }
        }
        Decision::PickCards { options, min, max, .. } => {
            let n = min + r.below(max - min + 1);
            let mut o = options.clone();
            for i in (1..o.len()).rev() {
                o.swap(i, r.below(i + 1));
            }
            Action::PickCards { cards: o[..n].to_vec() }
        }
        Decision::PickOptions { options, min, max, .. } => {
            let n = min + r.below(max - min + 1);
            let mut o: Vec<usize> = (0..options.len()).collect();
            for i in (1..o.len()).rev() {
                o.swap(i, r.below(i + 1));
            }
            Action::PickOptions { picks: o[..n].to_vec() }
        }
        Decision::Arrange { cards, piles, .. } => {
            let mut out = vec![vec![]; piles.len()];
            for c in cards {
                out[r.below(piles.len())].push(c);
            }
            Action::Arrange { piles: out }
        }
        _ => return mtg_engine::scenario::default_answer(g),
    };
    Some((who, a))
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let root = args.get(1).expect("用法：fuzz <cardsfolder 目录> [局数] [起始种子]");
    let games: u64 = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(200);
    let seed0: u64 = args.get(3).and_then(|s| s.parse().ok()).unwrap_or(1);

    let mut files = Vec::new();
    walk(Path::new(root), &mut files);
    let mut db = CardDb::from_dir(root);
    let mut pool: Vec<Arc<CardDef>> = Vec::new();
    let mut lands: Vec<Arc<CardDef>> = Vec::new();
    for f in &files {
        let Ok(text) = std::fs::read_to_string(f) else { continue };
        let Some(name) = text.lines().find_map(|l| l.strip_prefix("Name:")) else { continue };
        // 分割牌整张的名字是「左 // 右」
        let name = if text.lines().any(|l| l.trim() == "AlternateMode:Split") {
            text.lines().filter_map(|l| l.strip_prefix("Name:")).map(str::trim).collect::<Vec<_>>().join(" // ")
        } else {
            name.trim().to_string()
        };
        if let Ok(def) = db.get(&name) {
            // FUZZ_POOL=faces：只用多面牌、鹏洛客、章节、搭乘、变身这一类（加上地）
            if std::env::var("FUZZ_POOL").as_deref() == Ok("faces")
                && !def.types.has(CardType::Land)
                && def.layout == mtg_engine::card::Layout::Normal
                && def.loyalty.is_none()
                && def.defense.is_none()
                && def.extra == Default::default()
            {
                continue;
            }
            if def.types.has(CardType::Land) {
                lands.push(def);
            } else {
                pool.push(def);
            }
        }
    }
    println!("可用牌 {} 张、地 {} 张；跑 {games} 局", pool.len(), lands.len());
    let basics: Vec<Arc<CardDef>> = ["Plains", "Island", "Swamp", "Mountain", "Forest"].iter().map(|n| db.get(n).unwrap()).collect();
    // 卡牌库装进每一局：随机造牌、按说出的牌名复制从它取牌
    let lib = Arc::new(mtg_engine::db::CardLibrary::new(db));

    let mut failures = 0;
    let mut decisions = 0u64;
    for seed in seed0..seed0 + games {
        let mut r = Rand(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        let mut g = Game::new(2, seed);
        g.set_card_library(lib.clone());
        let mut deck_names = Vec::new();
        for p in [PlayerId(0), PlayerId(1)] {
            for _ in 0..24 {
                let d = pool[r.below(pool.len())].clone();
                deck_names.push(d.name.clone());
                g.create_card(p, d, Zone::Library);
            }
            for i in 0..16 {
                let d = if i < 3 { lands[r.below(lands.len())].clone() } else { basics[r.below(5)].clone() };
                g.create_card(p, d, Zone::Library);
            }
        }
        let result = catch_unwind(AssertUnwindSafe(|| -> Result<u64, String> {
            g.start(PlayerId(0), 7);
            let mut steps = 0u64;
            while g.game_over.is_none() && steps < 3000 && g.turn < 40 {
                let Some((who, a)) = random_answer(&g, &mut r) else { break };
                let submitted = g.submit(who, a.clone());
                let events = submitted.as_ref().map(|evs| evs.iter().map(|e| format!("{e:?}")).collect::<Vec<_>>()).unwrap_or_default();
                if let Err(e) = submitted {
                    // 列出来的合法动作被拒是 bug；随机答案（选牌数量等）不会越界
                    if matches!(g.pending(), Decision::Priority { .. }) {
                        return Err(format!("合法动作被拒：{a:?} → {e}"));
                    }
                    let (w, d) = mtg_engine::scenario::default_answer(&g).unwrap();
                    g.submit(w, d).map_err(|e| format!("默认答案被拒：{e}"))?;
                }
                if let Err(e) = check_invariants(&g) {
                    return Err(format!("{e}\n  最后的动作 {who:?} {a:?}\n  这一步的事件 {}", events.join("；").chars().take(1500).collect::<String>()));
                }
                steps += 1;
            }
            Ok(steps)
        }));
        match result {
            Ok(Ok(steps)) => decisions += steps,
            Ok(Err(e)) => {
                failures += 1;
                println!("✗ 种子 {seed}：{e}\n  第 {} 回合 {:?}", g.turn, g.step);
            }
            Err(p) => {
                failures += 1;
                let msg = p.downcast_ref::<String>().cloned().or_else(|| p.downcast_ref::<&str>().map(|s| s.to_string())).unwrap_or_default();
                println!("✗ 种子 {seed}：崩溃 {msg}\n  套牌含：{}", deck_names.join("、").chars().take(400).collect::<String>());
            }
        }
    }
    println!("\n{games} 局、{decisions} 个决定，出错 {failures} 局");
    if failures > 0 {
        std::process::exit(1);
    }
}
