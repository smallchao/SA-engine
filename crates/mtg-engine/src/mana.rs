use serde::{Deserialize, Serialize};

use crate::ids::{ObjectId, PlayerId};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Color {
    W,
    U,
    B,
    R,
    G,
}

impl Color {
    pub const ALL: [Color; 5] = [Color::W, Color::U, Color::B, Color::R, Color::G];

    /// 脚本里的颜色词（`White`……），拼筛选条件用。
    pub fn word(self) -> &'static str {
        match self {
            Color::W => "White",
            Color::U => "Blue",
            Color::B => "Black",
            Color::R => "Red",
            Color::G => "Green",
        }
    }

    pub fn index(self) -> usize {
        self as usize
    }

    pub fn from_symbol(s: &str) -> Option<Color> {
        match s {
            "W" => Some(Color::W),
            "U" => Some(Color::U),
            "B" => Some(Color::B),
            "R" => Some(Color::R),
            "G" => Some(Color::G),
            _ => None,
        }
    }

    /// 基本地类别产的颜色（305.6）。
    pub fn of_basic_land_type(subtype: &str) -> Option<Color> {
        match subtype {
            "Plains" => Some(Color::W),
            "Island" => Some(Color::U),
            "Swamp" => Some(Color::B),
            "Mountain" => Some(Color::R),
            "Forest" => Some(Color::G),
            _ => None,
        }
    }
}

/// 一个「可以这样也可以那样付」的法术力符号（107.4e–f）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum Shard {
    /// {W/U}：两色之一
    Hybrid(Color, Color),
    /// {2/W}：该色一点，或两点通用
    TwoOr(Color),
    /// {W/P}：该色一点，或 2 点生命
    Phyrexian(Color),
    /// {G/W/P}
    PhyrexianHybrid(Color, Color),
    /// {C/W}：一点无色，或该色一点
    ColorlessOr(Color),
}

impl Shard {
    pub fn colors(self) -> Vec<Color> {
        match self {
            Shard::Hybrid(a, b) | Shard::PhyrexianHybrid(a, b) => vec![a, b],
            Shard::TwoOr(c) | Shard::Phyrexian(c) | Shard::ColorlessOr(c) => vec![c],
        }
    }

    pub fn is_phyrexian(self) -> bool {
        matches!(self, Shard::Phyrexian(_) | Shard::PhyrexianHybrid(..))
    }

    /// `WU`、`2R`、`2/R`、`WP`、`GWP` 这类写法。
    fn parse(tok: &str) -> Option<Shard> {
        let t = tok.replace('/', "");
        if let Some(c) = t.strip_prefix('2') {
            return Color::from_symbol(c).map(Shard::TwoOr);
        }
        // `CW`：{C/W}
        if let Some(c) = t.strip_prefix('C').filter(|c| c.len() == 1) {
            return Color::from_symbol(c).map(Shard::ColorlessOr);
        }
        let phyrexian = t.contains('P');
        let cols: Vec<Color> = t.chars().filter(|&c| c != 'P').map(|c| Color::from_symbol(&c.to_string())).collect::<Option<_>>()?;
        match (phyrexian, cols.as_slice()) {
            (true, [c]) => Some(Shard::Phyrexian(*c)),
            (true, [a, b]) if a != b => Some(Shard::PhyrexianHybrid(*a, *b)),
            (false, [a, b]) if a != b => Some(Shard::Hybrid(*a, *b)),
            _ => None,
        }
    }
}

/// 法术力费用。支持通用、五色单色、{C}、{X}、混血、单色混血、菲瑞克西亚、雪。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct ManaCost {
    pub generic: u32,
    pub colored: [u32; 5],
    pub colorless: u32,
    /// {X} 的个数
    pub x: u32,
    /// 混血与菲瑞克西亚符号
    pub shards: Vec<Shard>,
    /// {S}：要用雪永久物产的法术力付
    pub snow: u32,
    /// 「X 只能用这几种颜色的法术力付」（XColor$）：空＝不限
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub x_colors: Vec<Color>,
    /// X 定下来之后，其中这么多点是替 X 付的（付费时要记下「X 用了什么法术力」）
    #[serde(skip_serializing_if = "is_zero")]
    pub x_part: u32,
    /// 有色要求也可以用雪境来源产的任意法术力付（「雪境来源的法术力可以当任意颜色用」，MayPlaySnowIgnoreColor$）
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub snow_any: bool,
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}

impl ManaCost {
    /// 解析卡牌脚本 `ManaCost:` 的写法，如 `1 G`、`4 R`、`no cost`。
    pub fn parse(s: &str) -> Result<ManaCost, String> {
        let s = s.trim();
        let mut cost = ManaCost::default();
        if s.is_empty() || s.eq_ignore_ascii_case("no cost") {
            return Ok(cost);
        }
        for tok in s.split_whitespace() {
            if let Ok(n) = tok.parse::<u32>() {
                cost.generic += n;
            } else if let Some(c) = Color::from_symbol(tok) {
                cost.colored[c.index()] += 1;
            } else if tok == "C" {
                cost.colorless += 1;
            } else if tok == "X" {
                cost.x += 1;
            } else if tok == "S" {
                cost.snow += 1;
            } else if let Some(s) = Shard::parse(tok) {
                cost.shards.push(s);
            } else {
                return Err(format!("费用符号 {tok}"));
            }
        }
        Ok(cost)
    }

    pub fn mana_value(&self) -> u32 {
        let shards: u32 = self.shards.iter().map(|s| if matches!(s, Shard::TwoOr(_)) { 2 } else { 1 }).sum();
        self.generic + self.colorless + self.colored.iter().sum::<u32>() + shards + self.snow
    }

    /// 至少要付多少点法术力（算上用生命付的菲瑞克西亚符号；`{2/W}` 按有色付只要 1 点）。
    pub fn min_mana(&self, phyrexian_life: u32) -> u32 {
        let paid_by_life = phyrexian_life.min(self.shards.iter().filter(|s| s.is_phyrexian()).count() as u32);
        self.generic + self.colorless + self.colored.iter().sum::<u32>() + (self.shards.len() as u32 - paid_by_life) + self.snow
    }

    /// 去掉用生命付掉的那几个菲瑞克西亚符号（剩余要付的法术力）。
    pub fn without_phyrexian_life(&self, mut phyrexian_life: u32) -> ManaCost {
        if phyrexian_life == 0 {
            return self.clone();
        }
        let mut c = self.clone();
        c.shards.retain(|s| {
            if s.is_phyrexian() && phyrexian_life > 0 {
                phyrexian_life -= 1;
                false
            } else {
                true
            }
        });
        c
    }

    /// 是不是一个法术力也不用付（混血等符号也算要付）。
    pub fn is_free(&self) -> bool {
        self.generic == 0 && self.colorless == 0 && self.x == 0 && self.snow == 0 && self.shards.is_empty() && self.colored.iter().all(|&n| n == 0)
    }

    /// 把 X 定下来：每个 {X} 变成 x 点通用。
    pub fn with_x(&self, x: u32) -> ManaCost {
        if self.x == 0 {
            return self.clone();
        }
        let n = self.x * x;
        if self.x_colors.is_empty() {
            return ManaCost { generic: self.generic + n, x: 0, x_part: self.x_part + n, ..self.clone() };
        }
        // X 限色：每一点 X 变成那种颜色（两种就是混血符号）；限色留着，付费时认得出哪几点是 X
        let mut c = ManaCost { x: 0, x_part: self.x_part + n, ..self.clone() };
        match self.x_colors[..] {
            [one] => c.colored[one.index()] += n,
            [a, b, ..] => c.shards.extend(std::iter::repeat(Shard::Hybrid(a, b)).take(n as usize)),
            [] => {}
        }
        c
    }

    pub fn plus(&self, other: &ManaCost) -> ManaCost {
        let mut c = self.clone();
        c.generic += other.generic;
        c.colorless += other.colorless;
        c.x += other.x;
        c.snow += other.snow;
        c.snow_any |= other.snow_any;
        c.shards.extend(other.shards.iter().copied());
        c.x_part += other.x_part;
        if c.x_colors.is_empty() {
            c.x_colors = other.x_colors.clone();
        }
        for i in 0..5 {
            c.colored[i] += other.colored[i];
        }
        c
    }

    /// 比 `less` 多出来的那部分（逐项相减，不会到负）：「再付增幅要多付多少」＝带增幅的总费用减去不带的。
    pub fn minus(&self, less: &ManaCost) -> ManaCost {
        let mut c = self.clone();
        c.generic = c.generic.saturating_sub(less.generic);
        c.colorless = c.colorless.saturating_sub(less.colorless);
        c.x = c.x.saturating_sub(less.x);
        c.snow = c.snow.saturating_sub(less.snow);
        c.x_part = c.x_part.saturating_sub(less.x_part);
        for i in 0..5 {
            c.colored[i] = c.colored[i].saturating_sub(less.colored[i]);
        }
        for s in &less.shards {
            if let Some(k) = c.shards.iter().position(|t| t == s) {
                c.shards.remove(k);
            }
        }
        c
    }

    /// 减费：只减通用部分，最少到 0（601.2f）。
    pub fn reduce_generic(&self, n: u32) -> ManaCost {
        ManaCost { generic: self.generic.saturating_sub(n), ..self.clone() }
    }

    pub fn colors(&self) -> Vec<Color> {
        Color::ALL.into_iter().filter(|c| self.colored[c.index()] > 0 || self.shards.iter().any(|s| s.colors().contains(c))).collect()
    }
}

/// 法术力是怎么产的（605、106.3）：法术力异能（第几条，下标同 `Game::mana_abilities_of`），还是效果
/// （咒语、用堆叠的异能与触发、忠诚异能产的都算效果）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum ManaVia {
    Ability(usize),
    Effect,
}

/// 池里的法术力留到什么时候（500.4 的例外）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub enum ManaKeep {
    /// 步骤、阶段结束就清空
    #[default]
    Step,
    /// 到战斗结束前不会消失
    EndOfCombat,
    /// 到这个回合结束前不会消失（记着是第几回合）
    EndOfTurn(u32),
}

/// 用这份法术力时才生效的东西：附带好处（带指示物进场、不能被反击、获得关键字）与「用它施放……时」的触发。
/// 产出时从异能上抄来，来源离场了也还认得。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct ManaPerks {
    pub riders: Vec<crate::card::cost::parts::ManaRider>,
    pub spent_trigger: Option<Box<crate::card::trigger::TriggerDef>>,
}

/// 一点法术力：颜色，加上规则还要回头看的来历，谁产的、怎么产的、是不是雪境来源、只能用在哪、留到什么时候。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Mana {
    /// 颜色下标（按 [`Color::index`]，5＝无色）
    pub color: usize,
    /// 产它的来源；None＝来历不明（测试直接放进池的）
    pub source: Option<ObjectId>,
    pub via: ManaVia,
    /// 雪境来源产的（{S}、「用雪境法术力付的」）
    pub snow: bool,
    /// 只能用来付符合的（`RestrictValid$`，crate::casting::variable_costs 判）
    pub restrict: Option<Box<crate::card::ValidExpr>>,
    pub keep: ManaKeep,
    pub perks: Option<Box<ManaPerks>>,
}

impl Mana {
    pub fn new(color: usize, source: Option<ObjectId>, via: ManaVia) -> Mana {
        Mana { color, source, via, snow: false, restrict: None, keep: ManaKeep::Step, perks: None }
    }

    pub fn color(&self) -> Option<Color> {
        Color::ALL.get(self.color).copied()
    }

    /// 普通法术力：没有用途限制。
    pub fn is_free(&self) -> bool {
        self.restrict.is_none()
    }
}

/// 付掉的一点法术力：它本身，加上谁付的、是不是替 X 付的。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PaidMana {
    pub mana: Mana,
    pub payer: PlayerId,
    pub x: bool,
}

/// 法术力池：一点一点记（106.4），每点带来历。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct ManaPool {
    units: Vec<Mana>,
}

/// 一次产法术力最多产几点（和循环捷径、X 的上限一样是 999）：一张牌一次性爆出几千点（难测先知 5500 绿）也到 999 为止。
/// 只封单次，池里的总数不封：循环一圈产几点、做满 999 圈照样能攒得比这多。
pub const MANA_ADD_MAX: u32 = 999;

impl ManaPool {
    pub const COLORLESS: usize = 5;

    /// 各颜色几点（W U B R G 无色），连有用途限制的也算。
    pub fn counts(&self) -> [u32; 6] {
        let mut out = [0u32; 6];
        for m in &self.units {
            out[m.color] += 1;
        }
        out
    }

    /// 某种颜色几点（连有用途限制的）。
    pub fn count(&self, color: usize) -> u32 {
        self.units.iter().filter(|m| m.color == color).count() as u32
    }

    /// 没有用途限制的各颜色点数。
    pub fn free_counts(&self) -> [u32; 6] {
        let mut out = [0u32; 6];
        for m in self.units.iter().filter(|m| m.is_free()) {
            out[m.color] += 1;
        }
        out
    }

    pub fn total(&self) -> u32 {
        self.units.len() as u32
    }

    pub fn units(&self) -> &[Mana] {
        &self.units
    }

    pub fn units_mut(&mut self) -> &mut [Mana] {
        &mut self.units
    }

    pub fn add(&mut self, m: Mana) {
        self.units.push(m);
    }

    /// 加 n 点一样的（一次最多 [`MANA_ADD_MAX`] 点）。
    pub fn add_n(&mut self, m: Mana, n: u32) {
        self.units.extend(std::iter::repeat(m).take(n.min(MANA_ADD_MAX) as usize));
    }

    /// 取走这几点（下标）。
    pub fn take(&mut self, idx: &[usize]) -> Vec<Mana> {
        let mut idx = idx.to_vec();
        idx.sort_unstable();
        idx.dedup();
        let mut out = Vec::with_capacity(idx.len());
        for &i in idx.iter().rev() {
            if i < self.units.len() {
                out.push(self.units.remove(i));
            }
        }
        out.reverse();
        out
    }

    /// 取走某色 n 点：先取没有用途限制的，同类里先取后进的。
    pub fn take_color(&mut self, color: usize, n: u32) -> Vec<Mana> {
        let mut idx: Vec<usize> = (0..self.units.len()).rev().filter(|&i| self.units[i].color == color && self.units[i].is_free()).collect();
        idx.extend((0..self.units.len()).rev().filter(|&i| self.units[i].color == color && !self.units[i].is_free()));
        idx.truncate(n as usize);
        self.take(&idx)
    }

    /// 全部取走。
    pub fn drain(&mut self) -> Vec<Mana> {
        std::mem::take(&mut self.units)
    }

    pub fn retain(&mut self, f: impl FnMut(&Mana) -> bool) {
        self.units.retain(f);
    }
}
