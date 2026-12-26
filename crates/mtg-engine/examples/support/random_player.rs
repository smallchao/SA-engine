//! 随机牌手：性能测试与 Python 接口的随机对打共用这一份，两边的速度才可比。

use mtg_engine::{Action, Decision, Game, PlayerId};

/// 小而快的伪随机数（xorshift），同种子同结果。
pub struct Rand(u64);
impl Rand {
    pub fn new(seed: u64) -> Rand {
        Rand(seed.wrapping_add(1).wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }
    pub fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    pub fn below(&mut self, n: usize) -> usize {
        ((self.next() >> 11) % n.max(1) as u64) as usize
    }
}

/// 随机牌手对当前问题的回答；对局已结束时为 None。
pub fn answer(g: &Game, r: &mut Rand) -> Option<(PlayerId, Action)> {
    let d = g.pending();
    let who = d.player()?;
    let a = match d {
        Decision::Priority { player } => {
            let mut acts = g.legal_actions(player);
            let i = r.below(acts.len());
            acts.swap_remove(i)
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
        Decision::PickCards { mut options, min, max, .. } => {
            let n = min + r.below(max - min + 1);
            for i in (1..options.len()).rev() {
                options.swap(i, r.below(i + 1));
            }
            options.truncate(n);
            Action::PickCards { cards: options }
        }
        _ => return mtg_engine::scenario::default_answer(g),
    };
    Some((who, a))
}

/// 走一步；答案被拒就换缺省答案，再被拒返回 false。
pub fn step(g: &mut Game, r: &mut Rand) -> bool {
    let Some((who, a)) = answer(g, r) else { return false };
    if g.submit(who, a).is_ok() {
        return true;
    }
    mtg_engine::scenario::default_answer(g).is_some_and(|(who, a)| g.submit(who, a).is_ok())
}
