//! 费用这一块的长尾写法：数量到付费时才定的项（`Sac<X/…>`、`PayLife<X>`、`Sac<All/…>`），
//! 以及主表之外的费用项（凋零、注视、从任意坟场放逐、移去任意指示物……）。规则层的做法在 crate::casting::variable_costs。

use serde::Serialize;

use crate::card::cost::CostPart;
use crate::card::filter::valid::ValidExpr;
use crate::card::{CounterKind, Unsupported};
use crate::state::Zone;

/// 主表之外的费用项。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum MorePart {
    /// 在一个符合的永久物上放 n 个指示物（凋零 N：你操控的一个生物上放 N 个 -1/-1）
    PutCounter { n: u32, kind: CounterKind, valid: ValidExpr },
    /// 从任意坟场放逐 n 张符合的牌；`same`：都得出自同一个坟场
    ExileAnyGrave { n: u32, valid: ValidExpr, same: bool },
    /// 展示放逐区里 n 张符合的牌（不动它们；RevealFromExile<n/类别>，Caller of the Untamed 展示「被它放逐的」牌）
    RevealFromExile { n: u32, valid: ValidExpr },
    /// 把放逐区里 n 张符合的牌置入拥有者的坟场
    ExiledToGrave { n: u32, valid: ValidExpr },
    /// 注视（behold）：选你操控的一个符合的永久物，或从手里展示一张；`exile`：还要把它放逐
    Behold { n: u32, valid: ValidExpr, exile: bool },
    /// 从你操控的符合的永久物上一共移去 n 个指示物（kind 为 None＝任意种类）
    RemoveAnyCounter { n: u32, kind: Option<CounterKind>, valid: ValidExpr },
    /// 把 n 张符合的牌从某区放到拥有者的牌库顶（top）或底；`same`：都得出自同一个坟场
    ToLibrary { n: u32, from: Zone, valid: ValidExpr, top: bool, same: bool },
    /// 重置 n 个符合的已横置永久物
    UntapType { n: u32, valid: ValidExpr },
    /// 一位对手得到 n 点生命
    OpponentGainsLife(u32),
    /// 每位其他牌手各得到 n 点生命
    OthersGainLife(u32),
    /// 你得到 n 个某种指示物（毒性……）
    YouGetCounters { n: u32, kind: CounterKind },
    /// 水弯 {n}（702.xx）：付 {n}，付的时候可以横置你的神器和生物，每个付 {1}。付费前落成通用法术力＋下面的记号
    Waterbend(u32),
    /// 已并进法术力费用的水弯：付法术力时最多这么多点可以横置神器、生物来付
    Waterbent(u32),
    /// 觅食：从你坟场放逐三张牌，或牺牲一个食物
    Forage,
    /// 「费用等于它的法术力费用」（赋予的逃脱、涂香、复制……）：付费前换成来源的法术力费用
    CardManaCost,
    /// 「这个异能少付 {N}」：付费前从通用部分减掉
    ReduceGeneric(crate::card::Amount),
    /// 「这个异能多付 {N}」（`RaiseCost$`）：付费前加到通用部分
    RaiseGeneric(crate::card::Amount),
    /// 「这个异能费用里的每点法术力都可以改为横置一个你未横置的生物来付」（`TapCreaturesForMana$`，只管通用部分）
    TapCreatures,
    /// 「只能用选定颜色的法术力来付」（`ManaRestriction$ ChosenColor`）：付费前通用部分全换成那种颜色
    OnlyChosenColor,
    /// 解下赋予这条异能的那件装备（`Unattach<OriginalHost/名字>`，名字用来在几件里认）
    UnattachHost(String),
    /// 把这件装备自己解下来（`Unattach<CARDNAME/CARDNAME>`）
    UnattachSelf,
    /// 「{X}，X 是它的法术力值」：付费前换成那么多通用法术力
    CardManaValue,
    /// 让某位牌手抓 n 张（「除非……让你抓一张牌」）；`who` 在结算中途的费用闸门里按这次结算落定
    DrawBy { n: u32, who: crate::card::Who },
    /// 已落定的：这位牌手抓 n 张
    PlayerDraws { n: u32, player: crate::ids::PlayerId },
    /// 掷 n 次硬币（累积维持「掷一次硬币」）
    FlipCoin(u32),
    /// 加 n 点这种颜色的法术力（累积维持「加 {R}」）
    AddMana { n: u32, color: crate::mana::Color },
    /// 得到 n 个符合的永久物的操控权（累积维持「获得一块你不操控的地的操控权」）
    GainControl { n: u32, valid: ValidExpr },
    /// 付一半生命，向上取整（付费前落成具体点数）
    HalfLife,
    /// 在点名的永久物（目标）上放 n 个指示物；`who` 在结算中途的费用闸门里落定
    CounterOnTarget { n: u32, kind: CounterKind, who: crate::card::Who },
    /// 已落定的：在这个永久物上放 n 个指示物
    CounterOn { n: u32, kind: CounterKind, target: crate::ids::ObjectId },
    /// 点名的那张牌的法术力费用，通用部分少 `less`（「付被结附生物的法术力费用」「付它的法术力费用减 {2}」）；付费前落成法术力
    ManaCostOf { who: crate::card::Who, less: u32 },
    /// 这笔法术力付若干次（`Mana<1\NumTimes>`：每有一个指示物付 {1}）；付费前落成法术力
    ManaTimes { mana: crate::mana::ManaCost, times: crate::card::Amount },
    /// 水弯 {X}，X 是它的法术力值；付费前落成水弯
    WaterbendCardValue,
    /// 把你操控的 n 个符合的咒语从堆叠上放逐（那些咒语不会结算）
    ExileFromStack { n: u32, valid: ValidExpr },
    /// 把这个（正在结算的）咒语自己从堆叠上放逐
    ExileSelfFromStack,
    /// 任意张数、合计够数（`ExileFromGrave<1+/Card.Historic+withTotalCMCGE30>`、`tapXType<Any/Creature.Other+withTotalPowerGE10>`）：
    /// `tap` 为真是横置你的永久物，否则从 `from`（你的坟场或你的永久物）放逐；`exact_x`：合计正好等于宣告的 X
    Total { tap: bool, valid: ValidExpr, stat: TotalStat, min: u32, from: Zone, exact_x: bool },
    /// 从赋予这条异能的那件装备（名字用来在几件里认）上移去 n 个（None＝全部，付费前落成此刻的数）指示物
    SubCounterHost { n: Option<u32>, kind: CounterKind, name: String },
    /// 展示秘密选定的牌手（`player`）或类别：选过才付得起；引擎里的选择本来对谁都不藏，展示不改局面
    RevealChosen { player: bool },
    /// 「作为附加费用，选一个生物类别」：施放完、有人拿优先权之前问（选的记在咒语上，进场后永久物接着认）
    ChooseCreatureType,
    /// 同一笔费用里后面还要挑「所选类别」的牌：类别在施放时宣告（crate::casting::announce），这一项本身不付什么
    AnnounceCreatureType,
    /// 从来源身上解下一个符合的装备（`Unattach<Equipment.Attached+cmcEQX/…>`）
    Unattach { valid: ValidExpr },
    /// 掷一颗 n 面骰，掷出的数就是这条异能的 X（`RollDice<1/8/X>`）
    RollDice { sides: u32 },
    /// 选一张符合的牌（你操控的永久物，或放逐区里你拥有的牌）；选的记成「展示的」（`Revealed$…` 读它）
    ChooseCard { valid: ValidExpr },
    /// 付这笔费用里放逐的那张牌的法术力费用（`Mana<0\Exiled>`）
    PickedManaCost,
    /// 从你操控的永久物或放逐区里你拥有的牌上移去 n 个指示物（`SubCounter<1/TIME/…/Battlefield,Exile>`）
    RemoveCounterAnywhere { n: u32, kind: CounterKind, valid: ValidExpr },
}

/// 「合计」按什么加。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum TotalStat {
    ManaValue,
    Power,
    /// 费用里这种颜色的法术力符号数
    Symbols(crate::mana::Color),
    /// 这几张合起来有几种牌类别（不是逐张相加）
    CardTypes,
}

/// `…+withTotalCMCGE30`、`…+withTotalPowerGE10`、`…+withTotalManaSymbols_Black_GE15`：拆出筛选与合计的要求。
fn with_total(v: &str) -> Option<(String, TotalStat, u32)> {
    let (base, total) = v.split_once("+withTotal")?;
    let (stat, n) = if let Some(n) = total.strip_prefix("CMCGE") {
        (TotalStat::ManaValue, n)
    } else if let Some(n) = total.strip_prefix("PowerGE") {
        (TotalStat::Power, n)
    } else if let Some(rest) = total.strip_prefix("ManaSymbols_") {
        let (color, n) = rest.split_once("_GE")?;
        let c = match color {
            "White" => crate::mana::Color::W,
            "Blue" => crate::mana::Color::U,
            "Black" => crate::mana::Color::B,
            "Red" => crate::mana::Color::R,
            "Green" => crate::mana::Color::G,
            _ => return None,
        };
        (TotalStat::Symbols(c), n)
    } else {
        return None;
    };
    Some((base.to_string(), stat, n.parse().ok()?))
}

impl MorePart {
    /// 同一项付 k 次（数量待定的项落地时用）。不能按数量放大的返回 None。
    pub fn times(&self, k: u32) -> Option<MorePart> {
        let mut m = self.clone();
        match &mut m {
            MorePart::Behold { .. } | MorePart::Waterbent(_) | MorePart::Forage | MorePart::CardManaCost | MorePart::ReduceGeneric(_) | MorePart::RaiseGeneric(_) | MorePart::TapCreatures | MorePart::OnlyChosenColor => return None,
            MorePart::UnattachHost(_) | MorePart::UnattachSelf | MorePart::CardManaValue => return None,
            MorePart::DrawBy { n, .. } | MorePart::PlayerDraws { n, .. } => *n *= k,
            MorePart::FlipCoin(n) | MorePart::AddMana { n, .. } | MorePart::GainControl { n, .. } | MorePart::CounterOnTarget { n, .. } | MorePart::CounterOn { n, .. } => *n *= k,
            MorePart::HalfLife | MorePart::ManaCostOf { .. } | MorePart::ManaTimes { .. } | MorePart::WaterbendCardValue => return None,
            MorePart::ExileFromStack { n, .. } => *n *= k,
            // 「凋零 X」是在一个生物上放 X 个，不是 X 个生物各放一个
            MorePart::PutCounter { n, .. } => *n *= k,
            MorePart::ExileSelfFromStack | MorePart::Total { .. } | MorePart::SubCounterHost { .. } | MorePart::RevealChosen { .. } | MorePart::ChooseCreatureType => return None,
            MorePart::AnnounceCreatureType | MorePart::Unattach { .. } | MorePart::RollDice { .. } | MorePart::ChooseCard { .. } | MorePart::PickedManaCost => return None,
            MorePart::RemoveCounterAnywhere { n, .. } => *n *= k,
            MorePart::Waterbend(n) => *n *= k,
            MorePart::ExileAnyGrave { n, .. } | MorePart::ExiledToGrave { n, .. } | MorePart::RevealFromExile { n, .. } | MorePart::RemoveAnyCounter { n, .. } | MorePart::ToLibrary { n, .. } | MorePart::UntapType { n, .. } => *n *= k,
            MorePart::OpponentGainsLife(n) | MorePart::OthersGainLife(n) | MorePart::YouGetCounters { n, .. } => *n *= k,
        }
        Some(m)
    }
}

fn is_self(f: Option<&&str>) -> bool {
    matches!(f, Some(&"CARDNAME") | Some(&"NICKNAME"))
}

/// 费用里「或」写成分号（`Sac<1/Artifact;Creature/…>`）。
fn valid_of(f: Option<&&str>, what: &str) -> Result<ValidExpr, Unsupported> {
    ValidExpr::parse(&f.ok_or_else(|| Unsupported(format!("费用 {what} 缺筛选")))?.replace(';', ","))
}

/// 数量是 X、SVar 名或 All 的一项：按数量 1 编出底子，数量留到付费时。认不出返回 None。
pub fn scaled_part(name: &str, first: &str, rest: &[&str]) -> Result<Option<CostPart>, Unsupported> {
    // 从宿主装备上移去的由 parse_more 认
    if name == "SubCounter" && rest.get(1) == Some(&"OriginalHost") {
        return Ok(None);
    }
    // `ExileFromGrave<X/…+withTypesGE4>`（阴间耶夫）：X 只是「任意张」的写法，要求在合起来的类别数上，由 parse_more 认
    if rest.first().is_some_and(|f| f.contains("+withTypesGE")) {
        return Ok(None);
    }
    let n = match first {
        "All" => None,
        v => match crate::card::filter::props::var_amount(v) {
            Some(a) => Some(a),
            None => return Ok(None),
        },
    };
    // `Discard<X/Random>` 之类：底子照数量 1 的写法编
    let mut fields = vec!["1"];
    fields.extend_from_slice(rest);
    let text = format!("{name}<{}>", fields.join("/"));
    let base = crate::card::cost::Cost::parse(&text)?;
    let [base] = base.parts.as_slice() else { return Err(Unsupported(format!("费用 {name}<{first}>"))) };
    if matches!(base, CostPart::SacSelf | CostPart::ExileSelf | CostPart::ReturnSelf | CostPart::DiscardSelf | CostPart::Scaled { .. }) {
        return Err(Unsupported(format!("费用 {name}<{first}>")));
    }
    // 「全部」只用在挑牌的项和自己身上的指示物上
    if n.is_none() && !matches!(base, CostPart::Sacrifice { .. } | CostPart::SubCounter { .. } | CostPart::TapType { .. } | CostPart::Discard { .. } | CostPart::ExileFromGrave { .. } | CostPart::ExileFromHand { .. } | CostPart::Reveal { .. }) {
        return Err(Unsupported(format!("费用 {name}<All>")));
    }
    Ok(Some(CostPart::Scaled { base: Box::new(base.clone()), n }))
}

/// 主表之外的费用项；认不出返回 None。`fields` 是尖括号里按 `/` 切开的几段（没有尖括号时为空）。
pub fn parse_more(name: &str, fields: &[&str]) -> Result<Option<CostPart>, Unsupported> {
    let bad = || Unsupported(format!("费用 {name}<{}>", fields.join("/")));
    let num = |i: usize| -> Result<u32, Unsupported> { fields.get(i).and_then(|f| f.parse().ok()).ok_or_else(bad) };
    let more = |m: MorePart| Ok(Some(CostPart::More(m)));
    match name {
        // 凋零 N（701.63）：在你操控的一个生物上放 N 个 -1/-1 指示物
        "Blight" if fields.len() == 1 => more(MorePart::PutCounter { n: num(0)?, kind: CounterKind::M1M1, valid: ValidExpr::parse("Creature.YouCtrl")? }),
        // 第三段是放到哪个永久物上（自己的由主表处理）
        "AddCounter" if fields.len() > 2 && is_self(fields.get(2)) => Ok(Some(CostPart::AddCounter { n: num(0)?, kind: CounterKind::parse(fields[1]) })),
        "AddCounter" if fields.len() > 2 && !fields[2].contains("targetedBy") => more(MorePart::PutCounter { n: num(0)?, kind: CounterKind::parse(fields[1]), valid: valid_of(fields.get(2), name)? }),
        "AddCounterYou" if fields.len() == 2 => more(MorePart::YouGetCounters { n: num(0)?, kind: CounterKind::parse(fields[1]) }),
        "ExileAnyGrave" => more(MorePart::ExileAnyGrave { n: num(0)?, valid: valid_of(fields.get(1), name)?, same: false }),
        "ExileSameGrave" => more(MorePart::ExileAnyGrave { n: num(0)?, valid: valid_of(fields.get(1), name)?, same: true }),
        "RevealFromExile" => more(MorePart::RevealFromExile { n: num(0)?, valid: valid_of(fields.get(1), name)? }),
        "ExiledMoveToGrave" => more(MorePart::ExiledToGrave { n: num(0)?, valid: valid_of(fields.get(1), name)? }),
        "Behold" => more(MorePart::Behold { n: num(0)?, valid: valid_of(fields.get(1), name)?, exile: false }),
        // 注视并放逐：放逐的牌记成「被这张牌放逐的」，咒语进场后由永久物接着认（crate::track）
        "BeholdExile" => more(MorePart::Behold { n: num(0)?, valid: valid_of(fields.get(1), name)?, exile: true }),
        // 「从手里展示一张，或选你操控的一个」就是注视（不放逐）
        "RevealOrChoose" => more(MorePart::Behold { n: num(0)?, valid: valid_of(fields.get(1), name)?, exile: false }),
        // `SubCounter<All/AIM/OriginalHost/Hankyu>`：从赋予这条异能的装备上移去（全部）指示物
        "SubCounter" if fields.len() == 4 && fields[2] == "OriginalHost" => {
            let n = if fields[0] == "All" { None } else { Some(num(0)?) };
            more(MorePart::SubCounterHost { n, kind: CounterKind::parse(fields[1]), name: fields[3].to_string() })
        }
        // 第五段是区：「从你操控的永久物或你的暂停牌上移去」（放逐区里的也能挑）
        "SubCounter" if fields.len() == 5 && fields[4] == "Battlefield,Exile" => {
            more(MorePart::RemoveCounterAnywhere { n: num(0)?, kind: CounterKind::parse(fields[1]), valid: valid_of(fields.get(2), name)? })
        }
        // 第三段是「从别的永久物上移去」：同「移去任意指示物」的挑法；从别的区移去的不认
        "SubCounter" if fields.len() >= 3 && !is_self(fields.get(2)) => {
            if fields[2] == "OriginalHost" || fields.len() > 4 {
                return Err(bad());
            }
            let kind = (fields[1] != "Any").then(|| CounterKind::parse(fields[1]));
            more(MorePart::RemoveAnyCounter { n: num(0)?, kind, valid: valid_of(fields.get(2), name)? })
        }
        "RemoveAnyCounter" if fields.len() >= 3 => {
            let kind = match fields[1] {
                "Any" => None,
                k => Some(CounterKind::parse(k)),
            };
            let valid = if is_self(fields.get(2)) { ValidExpr::parse("Card.Self")? } else { valid_of(fields.get(2), name)? };
            more(MorePart::RemoveAnyCounter { n: num(0)?, kind, valid })
        }
        "PutCardToLibFromHand" | "PutCardToLibFromGrave" | "PutCardToLibFromSameGrave" | "PutCardToLibFromBattlefield" if fields.len() >= 3 => {
            let top = match fields[1] {
                "0" => true,
                "-1" => false,
                _ => return Err(bad()),
            };
            let from = match name {
                "PutCardToLibFromHand" => Zone::Hand,
                "PutCardToLibFromBattlefield" => Zone::Battlefield,
                _ => Zone::Graveyard,
            };
            let valid = if is_self(fields.get(2)) { ValidExpr::parse("Card.Self")? } else { valid_of(fields.get(2), name)? };
            more(MorePart::ToLibrary { n: num(0)?, from, valid, top, same: name == "PutCardToLibFromSameGrave" })
        }
        "untapYType" => more(MorePart::UntapType { n: num(0)?, valid: valid_of(fields.get(1), name)? }),
        "Waterbend" if fields.len() == 1 && fields[0] != "ConvertedManaCost" => more(MorePart::Waterbend(num(0)?)),
        "Forage" if fields.is_empty() => more(MorePart::Forage),
        // `Draw<1/Player.Activator>`：抓牌的不是付费者（付费者是谁在闸门里才知道；是同一人就是普通的抓牌）
        "Draw" if fields.len() == 2 && fields[1].starts_with("Player.") => {
            use crate::card::{Defined, Who};
            let who = match fields[1] {
                "Player.Activator" => Who::Defined(Defined::You),
                "Player.TriggeredPlayer" => crate::card::ability::parse_defined("TriggeredPlayer", None)?,
                "Player.TriggeredTarget" => crate::card::ability::parse_defined("TriggeredTarget", None)?,
                // 目标牌手：先记第 0 个目标位，除非费用读完后按所在异能的目标位改（additions::take_unless）
                "Player.targetedBy" => Who::Slot(0),
                _ => return Err(bad()),
            };
            more(MorePart::DrawBy { n: num(0)?, who })
        }
        "FlipCoin" if fields.len() == 1 => more(MorePart::FlipCoin(num(0)?)),
        "RevealChosen" if fields == ["Player"] => more(MorePart::RevealChosen { player: true }),
        "ChooseCreatureType" if fields == ["1"] => more(MorePart::ChooseCreatureType),
        "RevealChosen" if fields.first() == Some(&"Type") => more(MorePart::RevealChosen { player: false }),
        "AddMana" if fields.len() == 2 => more(MorePart::AddMana { n: num(0)?, color: crate::mana::Color::from_symbol(fields[1]).ok_or_else(bad)? }),
        "GainControl" if fields.len() >= 2 => more(MorePart::GainControl { n: num(0)?, valid: valid_of(fields.get(1), name)? }),
        "LifeTotalHalfUp" if fields.is_empty() => more(MorePart::HalfLife),
        // `AddCounter<1/Stun/Card.targetedBy/说明>`：放在这条异能的目标上（目标位先记第 0 个，additions::take_unless 再改）
        "AddCounter" if fields.len() >= 3 && fields[2] == "Card.targetedBy" => more(MorePart::CounterOnTarget { n: num(0)?, kind: CounterKind::parse(fields[1]), who: crate::card::Who::Slot(0) }),
        "Unattach" if fields.len() == 2 && fields[0] == "OriginalHost" => more(MorePart::UnattachHost(fields[1].to_string())),
        "Unattach" if fields.len() == 2 && is_self(fields.first()) && is_self(fields.get(1)) => more(MorePart::UnattachSelf),
        // 从来源身上解下一个符合的装备（第二段是说明）
        "Unattach" if fields.len() == 2 && fields[0].contains("Attached") => more(MorePart::Unattach { valid: valid_of(fields.first(), name)? }),
        // 掷一颗骰子当费用，结果就是 X
        "RollDice" if fields.len() == 3 && fields[0] == "1" && fields[2] == "X" => more(MorePart::RollDice { sides: num(1)? }),
        "ChooseCard" if fields.len() >= 2 && fields[0] == "1" => more(MorePart::ChooseCard { valid: valid_of(fields.get(1), name)? }),
        "CardManaCost" | "DefinedCost_Self" | "ManaCost" if fields.is_empty() => more(MorePart::CardManaCost),
        // `DefinedCost_Remembered_Minus2`、`DefinedCost_ChosenCard`、`DefinedSACost_TriggeredSpellAbility`：点名的那张牌的法术力费用
        n if fields.is_empty() && (n.starts_with("DefinedCost_") || n.starts_with("DefinedSACost_")) => {
            let rest = n.split_once('_').map(|(_, r)| r).unwrap_or_default();
            let (d, less) = match rest.split_once("_Minus") {
                Some((d, k)) => (d, k.parse::<u32>().map_err(|_| bad())?),
                None => (rest, 0),
            };
            let d = if d == "TriggeredSpellAbility" { "TriggeredCard" } else { d };
            more(MorePart::ManaCostOf { who: crate::card::ability::parse_defined(d, None)?, less })
        }
        // `Mana<0\EnchantedCost>`：被结附生物的法术力费用；`Mana<1\NumTimes>`：{1} 付 SVar 那么多次
        "Mana" if fields.len() == 1 && fields[0].contains('\\') => {
            let (m, v) = fields[0].split_once('\\').unwrap_or_default();
            match v {
                "EnchantedCost" if m == "0" => more(MorePart::ManaCostOf { who: crate::card::ability::parse_defined("Enchanted", None)?, less: 0 }),
                // 这笔费用里放逐的那张牌的法术力费用（挑好牌才知道，付法术力时再并进来）
                "Exiled" if m == "0" => more(MorePart::PickedManaCost),
                v => {
                    let times = crate::card::filter::props::var_amount(v).ok_or_else(bad)?;
                    more(MorePart::ManaTimes { mana: crate::mana::ManaCost::parse(m).map_err(|_| bad())?, times })
                }
            }
        }
        "Waterbend" if fields == ["ConvertedManaCost"] => more(MorePart::WaterbendCardValue),
        "ExileFromGrave" | "tapXType" if fields.len() >= 2 && matches!(fields[0], "1+" | "Any") && fields[1].contains("+withTotal") => {
            let (base, stat, min) = with_total(fields[1]).ok_or_else(bad)?;
            let from = if name == "tapXType" { Zone::Battlefield } else { Zone::Graveyard };
            more(MorePart::Total { tap: name == "tapXType", valid: ValidExpr::parse(&base)?, stat, min, from, exact_x: false })
        }
        // 从坟场放逐任意张，合起来至少 n 种牌类别（张数不用宣告）
        "ExileFromGrave" if fields.len() >= 2 && fields[0] == "X" && fields[1].contains("+withTypesGE") => {
            let (base, n) = fields[1].split_once("+withTypesGE").ok_or_else(bad)?;
            more(MorePart::Total { tap: false, valid: ValidExpr::parse(base)?, stat: TotalStat::CardTypes, min: n.parse().map_err(|_| bad())?, from: Zone::Graveyard, exact_x: false })
        }
        // 放逐你操控的一个或多个永久物，总法术力值正好是宣告的 X
        "Exile" if fields.len() >= 2 && fields[0] == "1+" && fields[1].ends_with("+withTotalCMCEQX") => {
            let base = fields[1].trim_end_matches("+withTotalCMCEQX");
            more(MorePart::Total { tap: false, valid: ValidExpr::parse(base)?, stat: TotalStat::ManaValue, min: 0, from: Zone::Battlefield, exact_x: true })
        }
        "ExileFromStack" if fields.len() >= 2 && fields[1] == "Card.Self" && num(0)? == 1 => more(MorePart::ExileSelfFromStack),
        // 堆叠上的咒语就是牌：`Spell.Instant` 按 `Card.Instant` 筛
        "ExileFromStack" if fields.len() >= 2 => more(MorePart::ExileFromStack { n: num(0)?, valid: ValidExpr::parse(&fields[1].replace(';', ",").replace("Spell.", "Card."))? }),
        "GainLife" if fields.get(1) == Some(&"Player.Opponent") => more(MorePart::OpponentGainsLife(num(0)?)),
        "GainLife" if fields.get(1) == Some(&"Player.Other") => more(MorePart::OthersGainLife(num(0)?)),
        _ => Ok(None),
    }
}
/// 落在这条异能某个目标位上的费用项（让目标牌手抓牌、在目标上放指示物）：它的目标位下标。
pub fn target_slot_mut(p: &mut CostPart) -> Option<&mut usize> {
    match p {
        CostPart::More(MorePart::DrawBy { who: crate::card::Who::Slot(i), .. } | MorePart::CounterOnTarget { who: crate::card::Who::Slot(i), .. }) => Some(i),
        _ => None,
    }
}

/// 「作为施放这个咒语的附加费用，……」写成这张牌自己的加费静态能力（`Mode$ RaiseCost | ValidCard$ Card.Self | Cost$ …`）。
/// 不是这种写法返回 None。
pub fn self_additional(line: &str) -> Result<Option<crate::card::Cost>, Unsupported> {
    let mut p = crate::card::script::Params::parse(line)?;
    if p.peek("Mode") != Some("RaiseCost") || p.peek("ValidCard") != Some("Card.Self") || p.peek("Cost").is_none() || p.peek("EffectZone") != Some("All") {
        return Ok(None);
    }
    if !matches!(p.peek("Type"), None | Some("Spell")) || !matches!(p.peek("Activator"), None | Some("You")) {
        return Ok(None);
    }
    // 按次数加的（「每多一个目标多付 {W}{U}」）是费用改变，不是一笔附加费用
    if p.peek("Amount").is_some() {
        return Ok(None);
    }
    for k in ["Mode", "ValidCard", "EffectZone", "Type", "Activator"] {
        p.take(k);
    }
    let cost = crate::card::Cost::parse(&p.take("Cost").unwrap_or_default())?;
    if cost.tap || cost.untap {
        return Err(Unsupported("附加费用里有横置符号".into()));
    }
    p.finish("附加费用")?;
    Ok(Some(cost))
}

/// 把都要付的附加费用并进「几选一」的每一种里（没有几选一时就是唯一的一种）。
pub fn merge_additional(additional: &mut Vec<crate::card::Cost>, all: Vec<crate::card::Cost>) {
    for c in all {
        if additional.is_empty() {
            additional.push(crate::card::Cost::default());
        }
        for a in additional.iter_mut() {
            a.mana = a.mana.plus(&c.mana);
            a.parts.extend(c.parts.iter().cloned());
        }
    }
}
/// 加法术力效果的附加规矩：到回合结束前不会消失（`PersistentMana$`）、只能用来施放某些咒语（`RestrictValid$`）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ManaMore {
    /// 被包着的加法术力效果（Effect::AddMana）
    pub effect: crate::card::Effect,
    pub persist: bool,
    pub restrict: Option<ValidExpr>,
    /// 用这份法术力时的好处与触发
    pub perks: Option<Box<crate::mana::ManaPerks>>,
}

/// 加法术力效果的附加规矩。
pub struct ManaRules {
    persist: bool,
    restrict: Option<ValidExpr>,
    /// 到战斗结束前不会消失的红色法术力（与御火同一套，KwEffect::CombatMana）
    combat: bool,
    perks: Option<Box<crate::mana::ManaPerks>>,
}

impl ManaRules {
    /// 并进用时好处与触发（没有别的规矩时单独成一份）。
    pub fn with_perks(rules: Option<ManaRules>, perks: Option<crate::mana::ManaPerks>) -> Option<ManaRules> {
        let Some(perks) = perks else { return rules };
        let mut r = rules.unwrap_or(ManaRules { persist: false, restrict: None, combat: false, perks: None });
        r.perks = Some(Box::new(perks));
        Some(r)
    }
}

/// 读加法术力效果的附加规矩；都没有返回 None。
pub fn take_mana_more(p: &mut crate::card::script::Params) -> Result<Option<ManaRules>, Unsupported> {
    if p.flag("CombatMana") {
        if p.peek("Produced") != Some("R") || p.peek("Defined").is_some() || p.peek("PersistentMana").is_some() || p.peek("RestrictValid").is_some() {
            return Err(Unsupported("到战斗结束不消失的法术力".into()));
        }
        return Ok(Some(ManaRules { persist: false, restrict: None, combat: true, perks: None }));
    }
    let persist = p.flag("PersistentMana");
    let restrict = match p.take("RestrictValid") {
        None => None,
        // 只给咒语用的照老写法；其余用途（起动异能、不能施放非神器咒语、含 X 的费用……）池里按用途记（crate::casting::variable_costs）
        Some(v) if v.split(',').all(|a| a == "Spell" || a.starts_with("Spell.")) => Some(ValidExpr::parse(&v)?),
        Some(v) => Some(crate::card::filter::players_defined::parse_restrict(&v).map_err(|_| Unsupported(format!("法术力的用途 {v}")))?),
    };
    Ok((persist || restrict.is_some()).then_some(ManaRules { persist, restrict, combat: false, perks: None }))
}

/// 按附加规矩包一层（没有规矩就原样返回）。
pub fn wrap_mana(effect: crate::card::Effect, more: &Option<ManaRules>) -> crate::card::Effect {
    match (more, effect) {
        (None, e) => e,
        (Some(r), crate::card::Effect::AddMana { amount, .. }) if r.combat => crate::card::Effect::Keyword(crate::card::keyword::additions::KwEffect::CombatMana(amount)),
        (Some(r), e) => crate::card::Effect::Keyword(crate::card::keyword::additions::KwEffect::ManaMore(Box::new(ManaMore { effect: e, persist: r.persist, restrict: r.restrict.clone(), perks: r.perks.clone() }))),
    }
}
// ---------- 费用改变的另几种写法（落成 card::cost::change::CostMod） ----------

/// 另加有色或别的费用、只管某种施放或某类异能的写法，落成 CostMod；`Spell,Activated…` 拆成两行交回主读法。不是这类返回 None。
pub fn cost_statics(line: &str, svars: &std::collections::BTreeMap<String, String>) -> Result<Option<Vec<crate::card::StaticAbility>>, Unsupported> {
    let mut p = crate::card::script::Params::parse(line)?;
    if !matches!(p.peek("Mode"), Some("RaiseCost" | "ReduceCost")) {
        return Ok(None);
    }
    // 「咒语与非法术力异能都多付」：拆成两条老写法
    if p.peek("ValidSpell") == Some("Spell,Activated.!ManaAbility") {
        let mut out = Vec::new();
        for (vs, ty) in [("Spell", "Spell"), ("Activated.!ManaAbility", "Ability")] {
            let mut q = p.clone();
            q.take("ValidSpell");
            q.take("Type");
            q.map_insert("ValidSpell", vs);
            q.map_insert("Type", ty);
            out.extend(crate::card::StaticAbility::compile(&q.to_line(), svars)?);
        }
        return Ok(Some(out));
    }
    if p.peek("ValidSpell") == Some("Spell") {
        p.take("ValidSpell");
        if p.peek("Type").is_none() {
            p.map_insert("Type", "Spell");
        }
        return crate::card::StaticAbility::compile(&p.to_line(), svars).map(Some);
    }
    use crate::card::cost::change::{AbilityWay, SpellWay};
    // (改咒语的哪种施放, 改哪类起动式异能)
    let way: Option<(Option<SpellWay>, Option<AbilityWay>)> = match p.peek("ValidSpell") {
        Some("Spell.Flashback") => Some((Some(SpellWay::Flashback), None)),
        Some("Spell.Dash") => Some((Some(SpellWay::Dash), None)),
        Some("Spell.isCastFaceDown") => Some((Some(SpellWay::FaceDown), None)),
        Some("Activated.Loyalty") => Some((None, Some(AbilityWay::Loyalty))),
        Some("Activated.Ninjutsu") => Some((None, Some(AbilityWay::Ninjutsu))),
        Some("Activated.Exhaust") => Some((None, Some(AbilityWay::Exhaust))),
        Some("Activated.PowerUp") => Some((None, Some(AbilityWay::PowerUp))),
        Some("Spell.Buyback") if p.peek("ReducePart") == Some("Buyback") => Some((Some(SpellWay::Buyback), None)),
        _ => None,
    };
    let extra_cost = p.peek("Cost").is_some() && p.peek("Amount").is_none();
    if way.is_none() && !extra_cost {
        return Ok(None);
    }
    // 自己的附加费用由 self_additional 认；起动的法术力异能加费不认
    if p.peek("ValidSpell") == Some("Activated.ManaAbility") {
        return Ok(None);
    }
    let raise = p.take("Mode").as_deref() == Some("RaiseCost");
    let (spell, ability) = match (way, p.take("Type").as_deref()) {
        (Some(w), _) => w,
        (None, None | Some("Spell")) => (Some(SpellWay::Any), None),
        (None, Some("Ability")) => (None, Some(AbilityWay::AnyWithMana)),
        (None, Some(t)) => return Err(Unsupported(format!("费用改变的对象 {t}"))),
    };
    p.take("ValidSpell");
    p.take("ReducePart");
    let valid = ValidExpr::parse(&p.take("ValidCard").unwrap_or_else(|| "Card".into()))?;
    let activator = p.take("Activator").map(|v| ValidExpr::parse(&v)).transpose()?;
    let target = p.take("ValidTarget").map(|v| ValidExpr::parse(&v)).transpose()?;
    let amount = p.take("Amount").map(|v| crate::card::Amount::parse(&v, svars)).transpose()?;
    let extra = match p.take("Cost") {
        None => None,
        Some(c) => {
            let c = crate::card::Cost::parse(&c)?;
            // 数量待定的项（`PayLife<X>`）落在咒语上时由 concrete_cost 照来源算（Liesa：2 点生命乘以先前从指挥官区施放的次数）
            if c.tap || c.untap || c.mana.x > 0 || c.parts.iter().any(|p| matches!(p, CostPart::Scaled { n: Some(crate::card::Amount::X), .. } | CostPart::Scaled { n: None, .. })) {
                return Err(Unsupported("费用改变加的费用".into()));
            }
            if !raise {
                return Err(Unsupported("减费却写了费用".into()));
            }
            Some(c)
        }
    };
    let per_shard = match p.take("ForEachShard").as_deref() {
        None => None,
        Some("Black") => Some(crate::mana::Color::B),
        Some(s) => return Err(Unsupported(format!("ForEachShard {s}"))),
    };
    // 起动式异能：加的费用只认不挑牌、牺牲、指示物这几种
    let anywhere = match p.take("EffectZone").as_deref() {
        None | Some("Battlefield") | Some("All") => false,
        // 咒语自己在堆叠上时改自己的费用（Liesa）：和 All 里自己的一样，只在这个咒语上起作用
        Some("Stack") if valid.alts.len() == 1 && valid.alts[0].props.contains(&crate::card::filter::valid::Prop::Itself) => true,
        Some(z) => return Err(Unsupported(format!("费用改变在 {z} 起作用"))),
    };
    match p.take("AffectedZone").as_deref() {
        None | Some("Battlefield") => {}
        Some(z) => return Err(Unsupported(format!("费用改变作用于 {z}"))),
    }
    let condition = crate::card::keyword::additions::take_trigger_condition(&mut p, svars)?;
    p.finish("费用改变")?;
    // 既加通用点数又另加费用的：把通用点数并进每次另加的法术力里
    let (amount, mana, parts) = match (amount, extra) {
        (a, None) => (a.unwrap_or(crate::card::Amount::Fixed(0)), None, None),
        (None, Some(c)) => (crate::card::Amount::Fixed(1), (c.mana != crate::mana::ManaCost::default()).then(|| c.mana.clone()), (!c.parts.is_empty()).then(|| crate::card::Cost { parts: c.parts.clone(), ..crate::card::Cost::default() })),
        (Some(crate::card::Amount::Fixed(n)), Some(c)) if n >= 0 => {
            let mana = crate::mana::ManaCost { generic: c.mana.generic + n as u32, ..c.mana.clone() };
            (crate::card::Amount::Fixed(1), Some(mana), (!c.parts.is_empty()).then(|| crate::card::Cost { parts: c.parts.clone(), ..crate::card::Cost::default() }))
        }
        (Some(_), Some(_)) => return Err(Unsupported("费用改变既加变量点数又另加费用".into())),
    };
    let mut m = crate::card::cost::change::CostMod::generic(raise, valid, amount);
    m.spell = spell;
    m.ability = ability;
    m.activator = activator;
    m.target = target;
    m.mana = mana;
    m.parts = parts;
    m.per_shard = per_shard;
    let def = crate::card::StaticDef::CostChange(Box::new(m));
    Ok(Some(vec![crate::card::StaticAbility { def, condition, anywhere }]))
}
/// 「少付 {N}」：N 是数字或这张牌的 SVar。
pub fn reduce_generic(v: &str) -> Result<CostPart, Unsupported> {
    let a = crate::card::filter::props::var_amount(v).ok_or_else(|| Unsupported(format!("减费的数量 {v}")))?;
    Ok(CostPart::More(MorePart::ReduceGeneric(a)))
}
/// 法术力异能的附带效果能不能当场做完（不用停下来问人）：牺牲它自己不用选。
pub fn mana_then_ok(ab: &crate::card::Ability) -> bool {
    use crate::card::{Defined, Effect, Who};
    if !ab.slots.is_empty() || ab.modes.is_some() {
        return false;
    }
    ab.nodes.iter().all(|n| match &n.effect {
        Effect::Sacrifice { valid, amount: crate::card::Amount::Fixed(1), who: Who::Defined(Defined::You) } if valid.is_self_only() && !n.optional => true,
        _ => !crate::card::Ability { slots: vec![], nodes: vec![n.clone()], modes: None }.needs_decisions(),
    })
}
/// 法术力异能的起动时机与区域：金属术、只能法术时机、「只能如同瞬间」（本来就只在有优先权时起动）、在手里或坟场起动。
pub fn take_mana_timing(p: &mut crate::card::script::Params, ext: &mut crate::card::activated::ManaExt) -> Result<(), Unsupported> {
    match p.take("Activation").as_deref() {
        None => {}
        Some("Metalcraft") => {
            ext.condition = Some(match ext.condition.take() {
                None => crate::card::ability::Condition::Metalcraft,
                Some(c) => crate::card::ability::Condition::All(vec![c, crate::card::ability::Condition::Metalcraft]),
            })
        }
        Some(a) => return Err(Unsupported(format!("法术力异能的起动条件 {a}"))),
    }
    ext.sorcery = p.flag("SorcerySpeed");
    ext.instant_speed = p.flag("InstantSpeed");
    if let Some(s) = p.take("ActivationPhases") {
        ext.steps = Some(crate::card::activated::limits::parse_steps(&s)?);
    }
    ext.zone = match p.take("ActivationZone").as_deref() {
        None | Some("Battlefield") => None,
        Some("Hand") => Some(crate::state::Zone::Hand),
        Some("Graveyard") => Some(crate::state::Zone::Graveyard),
        // 面朝上的时空上的（美食广场）：时空操控者起动
        Some("Command") => Some(crate::state::Zone::Command),
        Some(z) => return Err(Unsupported(format!("法术力异能的起动区域 {z}"))),
    };
    Ok(())
}
/// 「当这份法术力被用来施放……（或起动……）时」：认施放咒语、「施放咒语或起动异能」两种触发。
pub fn take_spent_trigger(p: &mut crate::card::script::Params, svars: &std::collections::BTreeMap<String, String>, ext: &mut crate::card::activated::ManaExt) -> Result<(), Unsupported> {
    ext.spent_trigger = spent_trigger(p, svars)?;
    Ok(())
}

fn spent_trigger(p: &mut crate::card::script::Params, svars: &std::collections::BTreeMap<String, String>) -> Result<Option<Box<crate::card::TriggerDef>>, Unsupported> {
    use crate::card::trigger::params::TrxTrigger;
    let Some(name) = p.take("TriggersWhenSpent") else { return Ok(None) };
    let body = svars.get(&name).ok_or_else(|| Unsupported(format!("找不到 {name}")))?;
    let t = crate::card::TriggerDef::compile(body, svars)?;
    let ok = match &t.mode {
        crate::card::TriggerMode::SpellCast { .. } => true,
        crate::card::TriggerMode::Trx(x) => matches!(&**x, TrxTrigger::More(m) if matches!(**m, crate::card::trigger::modes::TrxMode::SpellAbilityCast { .. })),
        _ => false,
    };
    if !ok {
        return Err(Unsupported("用这份法术力时的触发不是施放咒语或起动异能".into()));
    }
    Ok(Some(Box::new(t)))
}

/// 效果加的法术力带的用时好处与触发（忠诚异能产的：「这份法术力用来施放生物咒语时……」）。
pub fn take_mana_perks(p: &mut crate::card::script::Params, svars: &std::collections::BTreeMap<String, String>) -> Result<Option<crate::mana::ManaPerks>, Unsupported> {
    let spent_trigger = spent_trigger(p, svars)?;
    let riders = take_mana_riders(p, svars)?;
    Ok((spent_trigger.is_some() || !riders.is_empty()).then_some(crate::mana::ManaPerks { riders, spent_trigger }))
}
/// 持续效果「获得某关键字」：关键字表认得的照常加；不认得、但 `K:` 行会编成触发的（制造、挑衅、模块、动员……），
/// 赋予那几条触发（加上它带的关键字记号）。编成替代、静态、起动的不认。
pub fn granted_keyword_mods(k: &str, svars: &std::collections::BTreeMap<String, String>) -> Result<Vec<crate::card::Mod>, Unsupported> {
    let err = match crate::card::Keyword::parse(k) {
        Ok(kw) => return Ok(vec![crate::card::Mod::AddKeyword(kw)]),
        Err(e) => e,
    };
    let mut acc = crate::card::keyword::rare::KwAcc::default();
    if !matches!(crate::card::keyword::rare::take(k, svars, &mut acc), Ok(true)) {
        return Err(err);
    }
    if acc.triggers.is_empty() || !acc.statics.is_empty() || !acc.replacements.is_empty() || !acc.activated.is_empty() || acc.gift.is_some() || !acc.opening_hand.is_empty() || !acc.opening_deck.is_empty() || acc.mulligan_exile || acc.haunt.is_some() {
        return Err(err);
    }
    let mut out: Vec<crate::card::Mod> = acc.keywords.into_iter().map(crate::card::Mod::AddKeyword).collect();
    out.extend(acc.triggers.into_iter().map(|t| crate::card::Mod::Grant(Box::new(crate::card::activated::Granted::Trigger(t)))));
    Ok(out)
}
/// 用这份法术力施放符合的咒语时给它的附带好处。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum ManaRider {
    /// 它带额外的指示物进场
    Counters { valid: ValidExpr, kind: CounterKind, amount: crate::card::Amount },
    /// 它不能被反击
    Uncounterable { valid: Option<ValidExpr> },
    /// 它获得关键字（`until_eot`：到回合结束）
    Keywords { valid: ValidExpr, keywords: Vec<crate::card::Keyword>, until_eot: bool },
}

/// `AddsCounters$ 筛选_种类_数量`、`AddsNoCounter$ True|筛选`、`AddsKeywords$ 关键字 | AddsKeywordsValid$ 筛选 | AddsKeywordsUntil$ UntilEOT`。
pub fn take_mana_riders(p: &mut crate::card::script::Params, svars: &std::collections::BTreeMap<String, String>) -> Result<Vec<ManaRider>, Unsupported> {
    let mut out = Vec::new();
    if let Some(v) = p.take("AddsCounters") {
        let parts: Vec<&str> = v.rsplitn(3, '_').collect();
        let [n, kind, valid] = parts.as_slice() else { return Err(Unsupported(format!("AddsCounters {v}"))) };
        out.push(ManaRider::Counters { valid: ValidExpr::parse(valid)?, kind: CounterKind::parse(kind), amount: crate::card::Amount::parse(n, svars)? });
    }
    if let Some(v) = p.take("AddsNoCounter") {
        let valid = match v.as_str() {
            "True" => None,
            // 「!Permanent」：瞬间、法术
            "!Permanent" => Some(ValidExpr::parse("Instant,Sorcery")?),
            other => Some(ValidExpr::parse(other)?),
        };
        out.push(ManaRider::Uncounterable { valid });
    }
    if let Some(list) = p.take("AddsKeywords") {
        let keywords = list.split('&').map(|k| crate::card::Keyword::parse(k.trim())).collect::<Result<Vec<_>, _>>()?;
        let valid = ValidExpr::parse(&p.take("AddsKeywordsValid").unwrap_or_else(|| "Card".into()))?;
        let until_eot = match p.take("AddsKeywordsUntil").as_deref() {
            None => false,
            Some("UntilEOT") => true,
            Some(u) => return Err(Unsupported(format!("AddsKeywordsUntil {u}"))),
        };
        out.push(ManaRider::Keywords { valid, keywords, until_eot });
    }
    Ok(out)
}
