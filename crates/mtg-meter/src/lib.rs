//! 引擎工作量计数器与 AI 的虚拟时钟。
//!
//! - [`bump`]：引擎在热点上记一笔（提交动作、算合法动作、重算层、查状态动作、复制局面）。按线程记，开销是一次 thread_local 加法。
//!   AI 性能闸（`ai_gate` 的 perf 那一栏）比的就是这些数：胜率闸看不见「棋力没变、慢了三倍」。
//! - [`now`]：AI 一律用它取时间，不直接 `Instant::now()`。平时就是真时间；测量模式下是「本线程到目前做了多少工作」
//!   折算的虚拟时间：机器快慢、忙闲都不影响 AI 想多深，同一份二进制、同一个种子逐字节复现（对标 phase-rs 的 measurement mode）。
//!
//! 测量模式由 [`set_measurement`] 或环境变量 `MTG_AI_MEASURE=1` 打开，只给基准与回归闸用；产品里永远是真时间。

use std::cell::Cell;
use std::collections::hash_map::DefaultHasher;
use std::hash::BuildHasherDefault;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

/// 遍历顺序固定的哈希表：标准库的默认 `HashMap` 每个实例随机播种，遍历顺序每次运行都不同：
/// AI 里「按遍历顺序挑第一个」就会让同种子的两遍走出不同的牌（10-06 测量模式自检抓到起手调度两遍不一样）。
/// 引擎与 AI 一律用这两个；构造用 `HashMap::default()`（没有 `new()`）。
pub type HashMap<K, V> = std::collections::HashMap<K, V, BuildHasherDefault<DefaultHasher>>;
pub type HashSet<T> = std::collections::HashSet<T, BuildHasherDefault<DefaultHasher>>;

/// 记哪几种工作。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Work {
    /// `Game::submit`：回答一个问题（含回答前的备份复制）
    Submit = 0,
    /// `Game::legal_actions`
    LegalActions = 1,
    /// 重算连续效果（层）
    Refresh = 2,
    /// 一轮状态动作检查
    Sba = 3,
    /// AI 推演复制一份局面
    Fork = 4,
}

pub const KINDS: usize = 5;
pub const NAMES: [&str; KINDS] = ["submit", "legal_actions", "refresh", "sba", "fork"];

/// 每种工作折成多少虚拟微秒（按本机 release 实测的量级定，只求同量级：测量模式下只要确定，不要求准）。
const COST_US: [u64; KINDS] = [40, 25, 15, 5, 60];

thread_local! {
    static COUNTS: Cell<[u64; KINDS]> = const { Cell::new([0; KINDS]) };
    static BASE: Instant = Instant::now();
}

/// 记一笔工作。
#[inline]
pub fn bump(w: Work) {
    COUNTS.with(|c| {
        let mut a = c.get();
        a[w as usize] += 1;
        c.set(a);
    });
}

/// 本线程到目前为止的计数。
pub fn snapshot() -> Snapshot {
    Snapshot(COUNTS.with(Cell::get))
}

/// 一份计数快照；两份相减是一段时间内的工作量。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Snapshot(pub [u64; KINDS]);

impl Snapshot {
    pub fn since(self, earlier: Snapshot) -> Snapshot {
        let mut out = [0; KINDS];
        for (i, o) in out.iter_mut().enumerate() {
            *o = self.0[i].saturating_sub(earlier.0[i]);
        }
        Snapshot(out)
    }
    pub fn add(&mut self, other: Snapshot) {
        for i in 0..KINDS {
            self.0[i] += other.0[i];
        }
    }
    pub fn get(&self, w: Work) -> u64 {
        self.0[w as usize]
    }
    /// 折算的虚拟耗时
    pub fn virtual_time(&self) -> Duration {
        Duration::from_micros(self.0.iter().zip(COST_US).map(|(n, c)| n * c).sum())
    }
}

// 0＝还没看环境变量，1＝关，2＝开
static MEASURE: AtomicU8 = AtomicU8::new(0);

/// 打开／关闭测量模式（整个进程）。
pub fn set_measurement(on: bool) {
    MEASURE.store(if on { 2 } else { 1 }, Ordering::Relaxed);
}

/// 现在是不是测量模式。
pub fn measurement() -> bool {
    match MEASURE.load(Ordering::Relaxed) {
        0 => {
            let on = std::env::var("MTG_AI_MEASURE").is_ok_and(|v| v == "1" || v.eq_ignore_ascii_case("true"));
            set_measurement(on);
            on
        }
        v => v == 2,
    }
}

/// AI 用的「现在」：平时是真时间；测量模式下是本线程的固定起点＋已做工作折算的虚拟时间。
pub fn now() -> Instant {
    if measurement() {
        let base = BASE.with(|b| *b);
        base + snapshot().virtual_time()
    } else {
        Instant::now()
    }
}

/// 从 `t`（[`now`] 取的）到现在过了多久。
pub fn since(t: Instant) -> Duration {
    now().saturating_duration_since(t)
}

/// 进程里只取一次的真时间起点（报告里算墙钟用）。
pub fn wall_start() -> Instant {
    static START: OnceLock<Instant> = OnceLock::new();
    *START.get_or_init(Instant::now)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn virtual_clock_advances_only_with_work() {
        set_measurement(true);
        let t = now();
        assert_eq!(since(t), Duration::ZERO);
        bump(Work::Submit);
        bump(Work::Fork);
        assert_eq!(since(t), Duration::from_micros(100));
        let s = snapshot();
        bump(Work::Sba);
        assert_eq!(snapshot().since(s).get(Work::Sba), 1);
        set_measurement(false);
    }
}

// ---------- 分段计时（查「大场面慢在哪一步」用，平时关着） ----------

thread_local! {
    static SPANS: std::cell::RefCell<Option<std::collections::BTreeMap<&'static str, (std::time::Duration, u64)>>> = const { std::cell::RefCell::new(None) };
}

/// 开始按名字累计各段耗时（本线程）。没开时 [`span`] 只是一次线程局部变量的读。
pub fn spans_on() {
    SPANS.with(|s| *s.borrow_mut() = Some(Default::default()));
}

/// 分段计时开着没有。
pub fn spans_enabled() -> bool {
    SPANS.with(|s| s.borrow().is_some())
}

/// 取走到目前为止各段的（名字、累计耗时、次数），耗时多的在前；接着从零累计。没开过是空的。
pub fn spans_take() -> Vec<(&'static str, std::time::Duration, u64)> {
    let mut out: Vec<_> = SPANS.with(|s| s.borrow_mut().as_mut().map(std::mem::take)).unwrap_or_default().into_iter().map(|(k, (d, n))| (k, d, n)).collect();
    out.sort_by_key(|(_, d, _)| std::cmp::Reverse(*d));
    out
}

/// 一段工作的计时：守卫离开作用域时记进去。段可以套着段（外面的含里面的）。
pub struct Span(Option<(&'static str, Instant)>);

#[inline]
pub fn span(name: &'static str) -> Span {
    Span(SPANS.with(|s| s.borrow().is_some()).then(|| (name, Instant::now())))
}

impl Drop for Span {
    fn drop(&mut self) {
        if let Some((name, at)) = self.0.take() {
            let took = at.elapsed();
            SPANS.with(|s| {
                if let Some(m) = s.borrow_mut().as_mut() {
                    let e = m.entry(name).or_default();
                    e.0 += took;
                    e.1 += 1;
                }
            });
        }
    }
}
