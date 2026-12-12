//! 牌的形态：多面牌（双面、模态双面、分割、冒险、预兆、翻转）怎么拆面编译，
//! 以及这一块机制在卡面上的写法（忠诚、防御、章节、职业、搭乘、变身／伪装、神授……）。
//! 规则层的做法在 src/faces.rs。

use std::collections::BTreeMap;
use std::sync::Arc;

use serde::Serialize;

use crate::card::ability::{self, Ability, Amount, Who};
use crate::card::cost::Cost;
use crate::card::replacement::ReplacementDef;
use crate::card::script::{Params, RawCard};
use crate::card::statics::StaticAbility;
use crate::card::trigger::TriggerDef;
use crate::card::filter::valid::ValidExpr;
use crate::card::{CardDef, CardType, TypeLine, Unsupported};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub enum Layout {
    #[default]
    Normal,
    /// 转化双面牌（712）：`faces[0]` 是背面，只能从正面施放，靠转化翻过去
    Transform,
    /// 模态双面牌（712）：`faces[0]` 是背面，两面都能打
    Modal,
    /// 分割牌（709）：本体是堆叠外的合并特征，`faces` 是左右两半
    Split,
    /// 冒险者（715）：`faces[0]` 是冒险咒语
    Adventure,
    /// 预兆：`faces[0]` 是预兆咒语，结算后洗回牌库
    Omen,
    /// 翻转牌（710）：`faces[0]` 是翻过来那一面
    Flip,
    /// 预备：`faces[0]` 是它的咒语，预备好时可以施放那张咒语的复制品
    Prepare,
    /// 融合（712.4）：主牌的 `faces[0]` 是融合后的那一面；副牌没有另一面
    Meld,
    /// 复仇：`faces[0]` 是它的咒语，只能从坟场施放，离开堆叠时放逐
    Vengeance,
    /// 专精（炼金）：`faces` 是专精后的各面，颜色与 `extra.specialize` 一一对应；专精时这张牌永久换成那一面
    Specialize,
}

impl Layout {
    /// 能转化（701.28）：转化双面牌，以及模态双面牌（2025 年起的规则：漫威系列 Bruce Banner 这类「转化 CARDNAME」的
    /// 模态双面牌，月雾也能翻它们）。翻转牌、融合牌不算。
    pub fn transforms(self) -> bool {
        matches!(self, Layout::Transform | Layout::Modal)
    }
}

/// 变身一族：面朝下 2/2 施放，付翻面费用翻回来。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum MorphKind {
    /// 变身（702.37）
    Morph,
    /// 超级变身（702.37b）：翻面时放一个 +1/+1 指示物
    Megamorph,
    /// 伪装（702.168）：面朝下时是有结界守护 {2} 的 2/2
    Disguise,
}

/// 职业的一级（716）：升到这一级的费用，以及这一级起得到的异能。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ClassLevel {
    pub level: u32,
    pub cost: Cost,
    pub triggers: Vec<TriggerDef>,
    pub statics: Vec<StaticAbility>,
    pub replacements: Vec<ReplacementDef>,
}

/// 这一块机制在卡面上带出的东西。都是印刷值：失去所有异能时由规则层一并关掉。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Extra {
    /// 章节异能（714）：第 i 项是第 i+1 章
    pub chapters: Vec<Ability>,
    /// 搭乘 N（702.122）
    pub crew: Option<u32>,
    /// 每回合只能搭乘一次
    pub crew_once: bool,
    /// 可以改付这笔费用而不横置生物搭乘（克朗心脏）
    pub crew_alt: Option<Cost>,
    pub morph: Option<(MorphKind, Cost)>,
    /// 职业第 2 级起的各级（第 1 级就是卡面本身）
    pub class_levels: Vec<ClassLevel>,
    /// 昼出／夜出（702.145）：这一面在昼／夜时朝上
    pub daybound: bool,
    pub nightbound: bool,
    /// 惊扰（702.146）：从坟场以背面施放的费用
    pub disturb: Option<Cost>,
    /// 神授（702.103）
    pub bestow: Option<Cost>,
    /// 重组（702.151）
    pub reconfigure: Option<Cost>,
    /// 连体（702.102）：分割牌可以两半一起从手里施放
    pub fuse: bool,
    /// 余波（702.127）：这一半只能从坟场施放，之后放逐
    pub aftermath: bool,
    /// 预读（702.155）：章节进场时选从第几章开始
    pub read_ahead: bool,
    /// 多于表象（702.162）：以转化状态从手里施放的费用
    pub converted_cost: Option<Cost>,
    /// 身份牌（身份局，crate::seat::identity）：亮出费用；主公没有
    pub unveil: Option<Cost>,
    /// 身份牌的卧底：有别人攻击过主公、或有非主公的身份亮出过之后才能亮出
    pub undercover: bool,
    /// 身份牌开局带的指示物：种类、每几位牌手一个（1＝人数，2＝人数的一半向下取整）
    pub start_counters: Option<(String, u32)>,
    /// 印刷攻防原文，只在有 `*` 时记（塔鳖 `*/1+*`）：`pt` 里那一边记 0，界面的汉化覆面照这行画
    pub printed_pt: Option<String>,
    /// 专精的各面颜色（与 `faces` 一一对应，卡面的 `SPECIALIZE:颜色` 段）
    pub specialize: Vec<crate::mana::Color>,
    /// 鹏洛客的大招：脚本标了 `Ultimate$ True` 的那条忠诚异能在 `activated` 里的下标
    pub ultimate: Option<usize>,
}

impl Extra {
    pub fn abilities(&self) -> impl Iterator<Item = &Ability> {
        self.chapters.iter().chain(self.class_levels.iter().flat_map(|l| l.triggers.iter().map(|t| &t.ability)))
    }
}

/// 有 `AlternateMode:` 的牌：拆成几面分别编译，再按形态拼起来。普通的牌返回 None。
pub(crate) fn parse_multi(text: &str) -> Option<Result<CardDef, Unsupported>> {
    let mode = text.lines().find_map(|l| l.trim().strip_prefix("AlternateMode:"))?.trim().to_string();
    Some(build(text, &mode))
}

fn build(text: &str, mode: &str) -> Result<CardDef, Unsupported> {
    let layout = match mode {
        "DoubleFaced" => Layout::Transform,
        "Modal" => Layout::Modal,
        "Split" => Layout::Split,
        "Adventure" => Layout::Adventure,
        "Omen" => Layout::Omen,
        "Flip" => Layout::Flip,
        "Meld" => Layout::Meld,
        "Prepare" => Layout::Prepare,
        "Vengeance" => Layout::Vengeance,
        "Specialize" => return specialize(text),
        other => return Err(Unsupported(format!("多面牌形态 {other}"))),
    };
    let mut parts: Vec<String> = vec![String::new()];
    for line in text.lines() {
        if line.trim() == "ALTERNATE" {
            parts.push(String::new());
            continue;
        }
        if line.trim_start().starts_with("AlternateMode:") {
            continue;
        }
        let cur = parts.last_mut().unwrap();
        cur.push_str(line);
        cur.push('\n');
    }
    // 融合的副牌只有一面
    if layout == Layout::Meld && parts.len() == 1 {
        let mut d = CardDef::parse_face(&parts[0])?;
        d.layout = layout;
        return Ok(d);
    }
    let [front, back] = parts.as_slice() else { return Err(Unsupported("多面牌的面数".into())) };
    // `CopyFaceFrom:牌名`：这一面照抄另一张牌（card/script/copy_face.rs）
    let mut front = CardDef::parse_face(&crate::card::script::copy_face::resolve_copied_face(front)?)?;
    let mut back = CardDef::parse_face(&crate::card::script::copy_face::resolve_copied_face(back)?)?;
    front.layout = layout;
    back.layout = layout;
    match layout {
        Layout::Split => {
            let (l, r) = (Arc::new(front), Arc::new(back));
            Ok(combined_split(l, r))
        }
        Layout::Adventure | Layout::Omen | Layout::Prepare | Layout::Vengeance => {
            if back.types.is_permanent() {
                return Err(Unsupported("冒险／预兆那一面不是瞬间或法术".into()));
            }
            front.faces = vec![Arc::new(back)];
            Ok(front)
        }
        _ => {
            front.faces = vec![Arc::new(back)];
            Ok(front)
        }
    }
}

/// 专精牌：本体一段，后面每个 `SPECIALIZE:颜色` 起一段专精后的面。
fn specialize(text: &str) -> Result<CardDef, Unsupported> {
    use crate::mana::Color;
    let mut parts: Vec<(Option<Color>, String)> = vec![(None, String::new())];
    for line in text.lines() {
        let t = line.trim();
        if let Some(c) = t.strip_prefix("SPECIALIZE:") {
            let color = match c.trim() {
                "WHITE" => Color::W,
                "BLUE" => Color::U,
                "BLACK" => Color::B,
                "RED" => Color::R,
                "GREEN" => Color::G,
                other => return Err(Unsupported(format!("专精的颜色 {other}"))),
            };
            parts.push((Some(color), String::new()));
            continue;
        }
        if t.starts_with("AlternateMode:") {
            continue;
        }
        let cur = &mut parts.last_mut().unwrap().1;
        cur.push_str(line);
        cur.push('\n');
    }
    if parts.len() < 2 {
        return Err(Unsupported("专精牌没有专精后的面".into()));
    }
    let mut front = CardDef::parse_face(&parts[0].1)?;
    front.layout = Layout::Specialize;
    for (color, body) in &parts[1..] {
        let mut face = CardDef::parse_face(body)?;
        face.layout = Layout::Specialize;
        front.faces.push(Arc::new(face));
        front.extra.specialize.push(color.expect("专精段都带颜色"));
    }
    Ok(front)
}

/// 分割牌在堆叠以外的特征：两半合起来（709.4）。
fn combined_split(l: Arc<CardDef>, r: Arc<CardDef>) -> CardDef {
    let mut types = TypeLine::default();
    for t in l.types.types.iter().chain(r.types.types.iter()) {
        if !types.types.contains(t) {
            types.types.push(*t);
        }
    }
    for s in l.types.subtypes.iter().chain(r.types.subtypes.iter()) {
        if !types.subtypes.contains(s) {
            types.subtypes.push(s.clone());
        }
    }
    for s in l.types.supertypes.iter().chain(r.types.supertypes.iter()) {
        if !types.supertypes.contains(s) {
            types.supertypes.push(*s);
        }
    }
    let mut colors = l.colors.clone();
    for c in &r.colors {
        if !colors.contains(c) {
            colors.push(*c);
        }
    }
    CardDef {
        ext: Default::default(),
        name: format!("{} // {}", l.name, r.name),
        mana_cost: l.mana_cost.plus(&r.mana_cost),
        types,
        colors,
        pt: None,
        keywords: vec![],
        spell: None,
        activated: vec![],
        mana_abilities: vec![],
        triggers: vec![],
        statics: vec![],
        replacements: vec![],
        tokens: BTreeMap::new(),
        loyalty: None,
        defense: None,
        layout: Layout::Split,
        faces: vec![l, r],
        extra: Extra::default(),
        seat: Default::default(),
        source: None,
        border: crate::card::Border::Black,
    }
}

/// 鹏洛客的忠诚、战役的防御。
pub(crate) fn parse_loyalty(raw: &RawCard, types: &TypeLine) -> Result<(Option<i32>, Option<i32>), Unsupported> {
    let num = |v: &Option<String>, what: &str| -> Result<Option<i32>, Unsupported> {
        v.as_ref().map(|s| s.trim().parse::<i32>().map_err(|_| Unsupported(format!("{what} {s}")))).transpose()
    };
    // 忠诚 X（「以等同于你生命的忠诚进场」）：印的是 0，进场时照 X 放（card/mod.rs 补成进场指示物）
    let loyalty = if raw.loyalty.as_deref().map(str::trim) == Some("X") { Some(0) } else { num(&raw.loyalty, "忠诚")? };
    let defense = num(&raw.defense, "防御")?;
    if types.has(CardType::Planeswalker) && loyalty.is_none() {
        return Err(Unsupported("鹏洛客缺忠诚".into()));
    }
    if types.has(CardType::Battle) && defense.is_none() {
        return Err(Unsupported("战役缺防御".into()));
    }
    Ok((loyalty, defense))
}

/// 「你可以改为……而不付这张载具的搭乘费用」（`Mode$ AlternativeCost | ValidSA$ Activated.Crew+Vehicle | ValidCard$ Card.Self`）。
/// 不是这种写法返回 None。
pub(crate) fn crew_alt_cost(line: &str) -> Result<Option<Cost>, Unsupported> {
    let mut p = crate::card::script::Params::parse(line)?;
    if p.peek("Mode") != Some("AlternativeCost") || p.peek("ValidSA") != Some("Activated.Crew+Vehicle") || p.peek("ValidCard") != Some("Card.Self") {
        return Ok(None);
    }
    for k in ["Mode", "ValidSA", "ValidCard"] {
        p.take(k);
    }
    match p.take("ValidPlayer").as_deref() {
        None | Some("You") => {}
        Some(v) => return Err(Unsupported(format!("搭乘替代费用的 ValidPlayer {v}"))),
    }
    let cost = Cost::parse(&p.take("Cost").ok_or_else(|| Unsupported("搭乘替代费用缺 Cost".into()))?)?;
    if cost.tap || cost.untap || cost.parts.is_empty() {
        return Err(Unsupported("搭乘替代费用".into()));
    }
    p.finish("搭乘替代费用")?;
    Ok(Some(cost))
}

/// 认领这一块的关键字行；认了返回 true。
pub(crate) fn take_keyword(k: &str, svars: &BTreeMap<String, String>, extra: &mut Extra, types: &TypeLine) -> Result<bool, Unsupported> {
    let parts: Vec<&str> = k.split(':').collect();
    let bad = || Unsupported(format!("关键字 {}", parts[0]));
    let cost = |i: usize| -> Result<Cost, Unsupported> { Cost::parse(parts.get(i).ok_or_else(bad)?) };
    match parts[0] {
        "Chapter" => {
            let [_, n, list] = parts.as_slice() else { return Err(bad()) };
            let n: usize = n.parse().map_err(|_| bad())?;
            let names: Vec<&str> = list.split(',').map(str::trim).collect();
            if names.len() != n || !types.has_subtype("Saga") {
                return Err(bad());
            }
            for (i, name) in names.into_iter().enumerate() {
                let body = svars.get(name).ok_or_else(|| Unsupported(format!("找不到章节 {name}")))?;
                // 模式章节照模式触发的办法放上堆叠时选模式（603.3c，triggers）
                // 原因带上第几章：DIY 体检把整行挂在 K:Chapter 上，不说是哪章没法改
                extra.chapters.push(ability::compile(body, svars).map_err(|e| Unsupported(format!("第 {} 章 {name}：{}", i + 1, e.0)))?);
            }
        }
        "Crew" => {
            // `Crew:1:ActivationLimit$ 1`：每回合只能搭乘一次
            let n = match parts.as_slice() {
                [_, n] => n,
                [_, n, "ActivationLimit$ 1"] => {
                    extra.crew_once = true;
                    n
                }
                _ => return Err(bad()),
            };
            extra.crew = Some(n.parse().map_err(|_| bad())?);
        }
        // 身份牌（身份局）：`Unveil:费用`、`Undercover`，只认类别里有 Identity 的
        "Unveil" if types.has_subtype("Identity") => extra.unveil = Some(cost(1)?),
        "Undercover" if types.has_subtype("Identity") && parts.len() == 1 => extra.undercover = true,
        "StartCounters" if types.has_subtype("Identity") => {
            let [_, kind, per] = parts.as_slice() else { return Err(bad()) };
            let per = match *per {
                "Players" => 1,
                "HalfPlayers" => 2,
                _ => return Err(bad()),
            };
            extra.start_counters = Some((kind.to_string(), per));
        }
        "Morph" | "Megamorph" | "Disguise" if parts.len() == 2 || (parts.len() == 4 && svars.contains_key(parts[2])) => {
            let kind = match parts[0] {
                "Morph" => MorphKind::Morph,
                "Megamorph" => MorphKind::Megamorph,
                _ => MorphKind::Disguise,
            };
            let mut c = cost(1)?;
            // `Disguise:5 R:X:说明`：翻面费用少付 {X}（付费前落定，card/cost/parts.rs）
            if parts.len() == 4 {
                c.parts.push(crate::card::cost::parts::reduce_generic(parts[2])?);
            }
            extra.morph = Some((kind, c));
        }
        "Class" => {
            let [_, level, c, params] = parts.as_slice() else { return Err(bad()) };
            let level: u32 = level.parse().map_err(|_| bad())?;
            let mut p = crate::card::script::Params::parse(params)?;
            let lookup = |name: &str| svars.get(name.trim()).ok_or_else(|| Unsupported(format!("找不到 {name}")));
            let mut lv = ClassLevel { level, cost: Cost::parse(c)?, triggers: vec![], statics: vec![], replacements: vec![] };
            if let Some(list) = p.take("AddTrigger") {
                for name in list.split('&') {
                    lv.triggers.push(TriggerDef::compile(lookup(name)?, svars)?);
                }
            }
            if let Some(list) = p.take("AddStaticAbility") {
                for name in list.split('&') {
                    lv.statics.extend(StaticAbility::compile(lookup(name)?, svars)?);
                }
            }
            if let Some(list) = p.take("AddReplacementEffect") {
                for name in list.split('&') {
                    lv.replacements.push(ReplacementDef::compile(lookup(name)?, svars)?);
                }
            }
            p.finish("职业等级")?;
            if !types.has_subtype("Class") || level != extra.class_levels.len() as u32 + 2 {
                return Err(bad());
            }
            extra.class_levels.push(lv);
        }
        "Daybound" if parts.len() == 1 => extra.daybound = true,
        "Nightbound" if parts.len() == 1 => extra.nightbound = true,
        "Disturb" if parts.len() == 2 => extra.disturb = Some(cost(1)?),
        "Bestow" if parts.len() == 2 => extra.bestow = Some(cost(1)?),
        // 第三段是给 AI 的提示（`GainControl`：结附到对手的生物上）
        "Bestow" if parts.len() == 3 => extra.bestow = Some(cost(1)?),
        "Reconfigure" if parts.len() == 2 => extra.reconfigure = Some(cost(1)?),
        // `Reconfigure:2:PayEnergy<3>`：费用写成两段
        "Reconfigure" if parts.len() == 3 => {
            let mut c = cost(1)?;
            let more = cost(2)?;
            c.mana = c.mana.plus(&more.mana);
            c.parts.extend(more.parts);
            extra.reconfigure = Some(c);
        }
        "Read ahead" if parts.len() == 1 => extra.read_ahead = true,
        "More Than Meets the Eye" if parts.len() == 2 => extra.converted_cost = Some(cost(1)?),
        "Fuse" if parts.len() == 1 => extra.fuse = true,
        "Aftermath" if parts.len() == 1 => extra.aftermath = true,
        _ => return Ok(false),
    }
    Ok(true)
}

/// 这一块的关键字里本身就是静态能力的，编成静态能力：活金属（702.161）＝在你的回合里也是生物。
pub(crate) fn keyword_statics(k: &str, svars: &BTreeMap<String, String>) -> Result<Option<Vec<StaticAbility>>, Unsupported> {
    Ok(match k {
        "Living metal" => Some(StaticAbility::compile("Mode$ Continuous | Affected$ Card.Self | AddType$ Creature | Condition$ PlayerTurn", svars)?),
        _ => None,
    })
}

/// 这一块的效果（结算时由规则层 src/faces.rs 执行）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum FormEffect {
    /// 转化（701.28）
    Transform(Who),
    /// 翻转（701.29）
    Flip(Who),
    /// 取消专精（炼金）：专精过的牌（不论在哪个区）换回专精前那张；`remember`：换了的记在来源上（`RememberChanged$`）
    Unspecialize { who: Who, remember: bool },
    /// 翻成面朝上（效果让它翻面，不用付费）
    TurnFaceUp(Who),
    /// 显化（701.40）／斗篷（701.58，面朝下时有结界守护 {2}）：把牌面朝下放进战场
    Manifest(Box<ManifestSpec>),
    /// 翻成面朝下（双面牌不会）；`as_`：面朝下时的类别与攻防（不写＝2/2 生物）
    TurnFaceDown { who: Who, as_: Option<(String, i32, i32)> },
    /// 结算时从战场上选几个，对每个做 `then`（`then` 的作用对象不用）
    ChooseThen { valid: ValidExpr, min: Option<Amount>, max: Amount, then: Box<FormEffect> },
    /// 亮出面朝下的永久物；是 `valid` 这类牌就可以把它翻成面朝上
    RevealTurnUp { who: Who, valid: ValidExpr },
    /// 搭乘结算：这台载具成为神器生物直到回合结束（702.122a）
    Crewed,
    /// 职业升到这一级（716.2a）
    ClassLevel(u32),
    /// 变身一族的特殊行动：付翻面费用翻成面朝上（116.2b，不用堆叠）
    TurnUpSpecial,
    /// 重组：结附到目标（702.151a）
    ReconfigureAttach(Who),
    /// 重组：解除结附
    ReconfigureUnattach,
    /// 攻城战被击败（310.11b）
    SiegeDefeated,
    /// 以转化状态放进战场（712.14）；不是转化双面牌的留在原处
    EnterTransformed { who: Who, tapped: bool },
    /// 付这扇门的法术力费用打开它（特殊行动，709.5f）
    UnlockDoor(usize),
    /// 预读：选从第几章开始
    ReadAhead,
}

impl FormEffect {
    /// 结算中途要不要问人（替代效果里执行时不能停）。
    pub fn needs_decisions(&self) -> bool {
        matches!(self, FormEffect::ChooseThen { .. } | FormEffect::RevealTurnUp { .. } | FormEffect::ReadAhead | FormEffect::SiegeDefeated)
            || matches!(self, FormEffect::Manifest(m) if matches!(m.from, ManifestFrom::Choose { .. }))
    }

    pub(crate) fn shift(&mut self, offset: usize) {
        match self {
            FormEffect::Transform(w)
            | FormEffect::Flip(w)
            | FormEffect::TurnFaceUp(w)
            | FormEffect::ReconfigureAttach(w)
            | FormEffect::EnterTransformed { who: w, .. }
            | FormEffect::TurnFaceDown { who: w, .. }
            | FormEffect::RevealTurnUp { who: w, .. }
            | FormEffect::Unspecialize { who: w, .. } => {
                if let Who::Slot(i) = w {
                    *i += offset;
                }
            }
            FormEffect::Manifest(m) => {
                let from = match &mut m.from {
                    ManifestFrom::TopOf(w) | ManifestFrom::Cards(w) => Some(w),
                    _ => None,
                };
                for w in [m.player.as_mut(), from].into_iter().flatten() {
                    if let Who::Slot(i) = w {
                        *i += offset;
                    }
                }
            }
            _ => {}
        }
    }
}

/// 显化／斗篷的写法。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ManifestSpec {
    pub amount: Amount,
    pub cloak: bool,
    pub from: ManifestFrom,
    /// 由谁显化（`DefinedPlayer$`；牌库顶的也从他的牌库拿）；不写＝你
    pub player: Option<Who>,
    /// 记住显化出来的（`RememberManifested$`／`RememberCloaked$`）
    pub remember: bool,
    pub tapped: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum ManifestFrom {
    /// 显化者牌库顶的 n 张
    Top,
    /// 某位牌手牌库顶的那张（「显化那位牌手牌库顶的牌」）
    TopOf(Who),
    /// 点名的牌（放逐区、牌库里记住的……）
    Cards(Who),
    /// 从显化者的某个区里选 n 张（「显化你手上的一张牌」）
    Choose { valid: ValidExpr, zone: crate::state::Zone },
}

/// 这一块的触发。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum FormTrigger {
    /// 翻成面朝上时（702.37）
    TurnFaceUp { valid: Option<ValidExpr> },
    /// 转化时
    Transformed { valid: Option<ValidExpr> },
    /// 职业升到某一级时（716.2c）
    ClassLevelGained { level: u32 },
    /// 老狼人：每个维持开始时，若上回合没人施放咒语（`untransform`：有人施放了两个以上）就转化。
    /// 「若」是插入的条件（603.4），触发时判
    Werewolf { steps: Vec<crate::state::Step>, untransform: bool },
    /// 你打开这扇门时（709.5）。`door` 在房间上战场时填上是哪一扇
    UnlockDoor { door: Option<usize> },
    /// 你把一个房间的门全打开时
    FullyUnlock { valid: Option<ValidExpr> },
}

/// 老狼人触发的条件参数。
pub(crate) fn werewolf_condition(p: &mut Params) -> Option<bool> {
    if p.flag("WerewolfTransformCondition") {
        Some(false)
    } else if p.flag("WerewolfUntransformCondition") {
        Some(true)
    } else {
        None
    }
}

pub(crate) fn compile_trigger(mode: &str, p: &mut Params) -> Result<Option<FormTrigger>, Unsupported> {
    let valid = |p: &mut Params| p.take("ValidCard").map(|v| ValidExpr::parse(&v)).transpose();
    Ok(Some(match mode {
        "TurnFaceUp" => FormTrigger::TurnFaceUp { valid: valid(p)? },
        "Transformed" => FormTrigger::Transformed { valid: valid(p)? },
        "ClassLevelGained" => {
            let level = p.take("ClassLevel").and_then(|v| v.parse().ok()).ok_or_else(|| Unsupported("ClassLevelGained 缺等级".into()))?;
            match p.take("ValidCard").as_deref() {
                None | Some("Card.Self") => {}
                Some(v) => return Err(Unsupported(format!("ClassLevelGained 的 ValidCard {v}"))),
            }
            FormTrigger::ClassLevelGained { level }
        }
        "UnlockDoor" | "FullyUnlock" => {
            match p.take("ValidPlayer").as_deref() {
                None | Some("You") => {}
                Some(v) => return Err(Unsupported(format!("{mode} 的 ValidPlayer {v}"))),
            }
            if mode == "FullyUnlock" {
                FormTrigger::FullyUnlock { valid: valid(p)? }
            } else {
                match p.take("ValidCard").as_deref() {
                    None | Some("Card.Self") => {}
                    Some(v) => return Err(Unsupported(format!("UnlockDoor 的 ValidCard {v}"))),
                }
                // 房间面上的触发只有这扇门开着时才在，「ValidCard$ Card.Self」（没写 ThisDoor 的脚本，
                // 如 Endless Corridor）按牌面「打开这扇门时」算：只认这扇门
                p.flag("ThisDoor");
                FormTrigger::UnlockDoor { door: None }
            }
        }
        _ => return Ok(None),
    }))
}

/// 这一块的效果行：SetState、Manifest。`who` 算作用对象（目标位或 Defined$，默认自己）。
pub(crate) fn compile_effect(
    api: &str,
    p: &mut Params,
    svars: &BTreeMap<String, String>,
    who: &mut dyn FnMut(&mut Params) -> Result<Who, Unsupported>,
) -> Result<Option<FormEffect>, Unsupported> {
    Ok(Some(match api {
        "SetState" => {
            let mode = match (p.take("Mode"), p.take("NewState").as_deref()) {
                (Some(m), None) => m,
                (None, Some("FaceDown")) => "TurnFaceDown".to_string(),
                _ => return Err(Unsupported("SetState 缺 Mode".into())),
            };
            if mode == "Unspecialize" {
                let remember = p.flag("RememberChanged");
                return Ok(Some(FormEffect::Unspecialize { who: who(p)?, remember }));
            }
            // 「翻成面朝下，它是 2/2 的赛博人神器生物」
            let as_ = match (p.take("FaceDownSetType"), p.take("FaceDownPower"), p.take("FaceDownToughness")) {
                (None, None, None) => None,
                (types, pw, th) => {
                    let n = |v: Option<String>| v.unwrap_or_else(|| "2".into()).trim().parse::<i32>().map_err(|_| Unsupported("面朝下的攻防".into()));
                    let types = types.map(|t| t.split('&').map(str::trim).collect::<Vec<_>>().join(" ")).unwrap_or_else(|| "Creature".into());
                    Some((types, n(pw)?, n(th)?))
                }
            };
            if as_.is_some() && mode != "TurnFaceDown" {
                return Err(Unsupported("FaceDownSetType 不是翻成面朝下".into()));
            }
            // 亮出面朝下的永久物，是某类牌才可以翻上来
            if p.flag("RevealFirst") {
                let valid = ValidExpr::parse(&p.take("ValidNewFace").unwrap_or_else(|| "Card".into()))?;
                if mode != "TurnFaceUp" {
                    return Err(Unsupported("RevealFirst 不是翻成面朝上".into()));
                }
                return Ok(Some(FormEffect::RevealTurnUp { who: who(p)?, valid }));
            }
            // 结算时选：「你可以把你操控的一个面朝下生物翻成面朝上」「转化任意数量……」
            let choose = match p.take("Choices") {
                Some(v) => {
                    p.take("ChoiceTitle");
                    p.take("Mandatory");
                    let max = p.take("Amount").map(|v| Amount::parse(&v, svars)).transpose()?.unwrap_or(Amount::Fixed(1));
                    let min = p.take("MinAmount").map(|v| Amount::parse(&v, svars)).transpose()?;
                    Some((ValidExpr::parse(&v)?, min, max))
                }
                None => None,
            };
            let w = match choose {
                Some(_) => Who::Defined(crate::card::Defined::Itself),
                None => who(p)?,
            };
            let f = match mode.as_str() {
                "Transform" => FormEffect::Transform(w),
                "Flip" => FormEffect::Flip(w),
                "TurnFaceUp" => FormEffect::TurnFaceUp(w),
                "TurnFaceDown" => FormEffect::TurnFaceDown { who: w, as_ },
                m => return Err(Unsupported(format!("SetState {m}"))),
            };
            match choose {
                Some((valid, min, max)) => FormEffect::ChooseThen { valid, min, max, then: Box::new(f) },
                None => f,
            }
        }
        "Manifest" | "Cloak" => {
            let amount = match p.take("Amount") {
                Some(v) => Amount::parse(&v, svars)?,
                None => Amount::Fixed(1),
            };
            let defined = p.take("Defined");
            let from = match (defined, p.take("Choices")) {
                (None, Some(v)) => {
                    let zone = match p.take("ChoiceZone").as_deref() {
                        None | Some("Hand") => crate::state::Zone::Hand,
                        Some(z) => return Err(Unsupported(format!("{api} 从 {z} 选"))),
                    };
                    ManifestFrom::Choose { valid: ValidExpr::parse(&v)?, zone }
                }
                (None, None) => ManifestFrom::Top,
                // 「你显化」（`Defined$ You` 写的是谁来显化）：就是你牌库顶的那张
                (Some(d), None) if d == "TopOfLibrary" || d == "You" => ManifestFrom::Top,
                (Some(d), None) => match d.strip_prefix("ValidLibrary Card.TopLibrary+") {
                    // 某位牌手牌库顶的那张
                    Some(rest) => {
                        let owner = match rest {
                            "ActivePlayerCtrl" => "ActivePlayer",
                            r => r.strip_prefix("ControlledBy ").or_else(|| r.strip_prefix("OwnedBy ")).ok_or_else(|| Unsupported(format!("{api} 的 Defined {d}")))?,
                        };
                        ManifestFrom::TopOf(crate::card::effects::variants::defined_at(owner, None, None)?)
                    }
                    None => ManifestFrom::Cards(crate::card::effects::flow::parse_any_defined(&d, None, None)?),
                },
                (Some(d), Some(_)) => return Err(Unsupported(format!("{api} 的 Defined {d} 又带 Choices"))),
            };
            // 由谁显化：借作用对象的读法（自己的目标位、`TargetedController`……）
            let player = match p.take("DefinedPlayer") {
                Some(d) => {
                    p.map_insert("Defined", &d);
                    let w = who(p)?;
                    // 有自己的目标位时点名只是重复说明
                    p.take("Defined");
                    Some(w)
                }
                None => None,
            };
            // 显化一叠洗过的面朝下牌：顺序本来就不公开
            p.take("Shuffle");
            let remember = p.flag("RememberManifested") | p.flag("RememberCloaked");
            let tapped = p.flag("Tapped");
            FormEffect::Manifest(Box::new(ManifestSpec { amount, cloak: api == "Cloak", from, player, remember, tapped }))
        }
        _ => return Ok(None),
    }))
}
