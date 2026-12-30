//! 静态能力（604）。`S:Mode$ Continuous | Affected$ … | AddPower$ 1` 之类。

pub mod layer_mods;
pub mod restrictions;


use std::collections::BTreeMap;

use serde::Serialize;

use crate::card::ability::{take_static_condition, Amount, Condition, Defined};
use crate::card::keyword::Keyword;
use crate::card::script::Params;
use crate::card::filter::valid::ValidExpr;
use crate::card::{CardType, Unsupported};
use crate::mana::Color;

/// 持续效果改的东西，按层分（613.1）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum Mod {
    /// 第 2 层：静态能力的操控者得到控制权
    GainControl,
    /// 第 2 层：君主得到控制权（没有君主时不起作用）
    GainControlMonarch,
    /// 被逼战（不是特征值，跟控制权一起在 objfx::fx 里看）
    Goad,
    /// 第 4 层
    AddType(CardType),
    AddSubtype(String),
    RemoveCreatureTypes,
    /// 第 5 层
    SetColor(Vec<Color>),
    /// 变成静态能力来源选定的颜色
    SetChosenColor,
    /// 变成它当指挥官时开局前选的颜色（克拉拉「不可思议女孩」、无面者、七彩吹笛人）；不是指挥官就不改
    SetCommanderColor,
    /// 第 6 层
    AddKeyword(Keyword),
    RemoveKeyword(Keyword),
    RemoveAllAbilities,
    /// 获得起动式／法术力／触发式／静态异能
    Grant(Box<crate::card::activated::Granted>),
    /// 第 7b 层
    SetPower(Amount),
    SetToughness(Amount),
    /// 第 7c 层
    AddPower(Amount),
    AddToughness(Amount),
    /// 长尾的改动（去掉类别、设定生物类别、加颜色、不能有某关键字……，见 card/effects/misc.rs）
    Tail(Box<crate::card::effects::misc::TailMod>),
    /// 这一块的长尾改动（改名、去掉神器类别……，见 card/statics/restrictions.rs）
    Stx(Box<crate::card::statics::restrictions::StxMod>),
    /// 效果参数这一块的改动（加超类别、改名……，见 card/effects/params.rs）
    Fxp(Box<crate::card::effects::params::FxpMod>),
}

impl Mod {
    pub fn layer(&self) -> Layer {
        match self {
            Mod::AddType(_) | Mod::AddSubtype(_) | Mod::RemoveCreatureTypes => Layer::Type,
            Mod::SetColor(_) | Mod::SetChosenColor | Mod::SetCommanderColor => Layer::Color,
            Mod::GainControl | Mod::GainControlMonarch | Mod::Goad => Layer::Control,
            Mod::AddKeyword(_) | Mod::RemoveKeyword(_) | Mod::RemoveAllAbilities | Mod::Grant(_) => Layer::Ability,
            Mod::SetPower(_) | Mod::SetToughness(_) => Layer::SetPt,
            Mod::AddPower(_) | Mod::AddToughness(_) => Layer::ModifyPt,
            Mod::Tail(t) => t.layer(),
            Mod::Stx(m) => m.layer(),
            Mod::Fxp(f) => f.layer(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub enum Layer {
    /// 第 1、2 层不在 ALL 里：refresh 之前由 objfx::fx 先套好
    Copy,
    Control,
    /// 第 3 层（文字改变）也不在 ALL 里：refresh 之前由 effects::flow3_text 改写定义
    Text,
    Type,
    Color,
    Ability,
    /// 7a：特征定义能力
    Cda,
    SetPt,
    ModifyPt,
}

impl Layer {
    pub const ALL: [Layer; 6] = [Layer::Type, Layer::Color, Layer::Ability, Layer::Cda, Layer::SetPt, Layer::ModifyPt];
}

/// 受影响的对象：点名的（被结附的、被装备的、自己）且符合筛选，或全场符合筛选的。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Affected {
    pub defined: Option<Defined>,
    pub valid: Option<ValidExpr>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum StaticDef {
    Continuous { affected: Affected, mods: Vec<Mod>, cda: bool },
    CantAttack { valid: ValidExpr },
    CantBlock { valid: ValidExpr },
    /// 不能被（某些生物）阻挡
    CantBlockBy { attacker: Option<ValidExpr>, blocker: Option<ValidExpr> },
    /// 费用改变（601.2f、602.2b），全部写法都落成这一种（card/cost/change.rs），规则层在 crate::casting::cost_change
    CostChange(Box<crate::card::cost::change::CostMod>),
    /// `spell`：另对这次施放的要求（「若它指定由你操控的永久物为目标」「若 X 为 3 或更少」）。
    CastWithFlash { valid: ValidExpr, spell: Option<ValidExpr>, caster: Option<ValidExpr> },
    CantBeCast { valid: ValidExpr, caster: Option<ValidExpr> },
    MustAttack { valid: ValidExpr },
    /// 「你可以改为付……来施放这个咒语」（118.9）：从哪个区施放、付什么
    /// `any_zone`：写的是 `EffectZone$ All`（Snuff Out、Flare of Denial），别的效果许可从别的区施放时也能这样付（601.2b）
    AlternativeCost { cost: crate::card::Cost, zone: crate::state::Zone, mana_from: Option<ValidExpr>, any_zone: bool },
    /// 「施放时你可以另付……」（可选附加费用）
    OptionalCost { cost: crate::card::Cost },
    /// 起动式异能不能起动；`mana`：连法术力异能也不行
    CantBeActivated { valid: ValidExpr, activator: Option<ValidExpr>, mana: bool, kind: Option<crate::card::statics::restrictions::ActKind> },
    /// 可以从别的区使用这些牌（`MayPlay$ True`）；`free`：不付法术力费用；`extra`：另要付的费用
    MayPlay { valid: ValidExpr, zones: Vec<crate::state::Zone>, free: bool, extra: Option<crate::card::Cost>, ext: Box<crate::card::statics::restrictions::MayPlayExt> },
    /// 有守军也能攻击
    CanAttackDefender { valid: ValidExpr },
    /// 除非防御牌手操控（`negate`：不操控）符合 `cond` 的永久物，否则不能攻击
    CantAttackUnless { valid: ValidExpr, cond: ValidExpr, negate: bool },
    /// 除非防御牌手处于某种状况（中毒、是君主、坟场够多、比你少生物……），否则不能攻击
    CantAttackUnlessDefender { valid: ValidExpr, test: DefenderTest },
    /// 阻挡它的生物数目要在 min..=max 之间
    MinMaxBlocker { valid: ValidExpr, min: Option<u32>, max: Option<u32> },
    CantGainLife { player: ValidExpr },
    /// 以防御力而非力量分配战斗伤害
    CombatDamageToughness { valid: ValidExpr },
    /// 「你将强化某鹏洛客时，可以改为在你操控的一个该类别鹏洛客上放等量忠诚指示物」（Remnants of Beleren）
    EmpowerInstead { subtype: String },
    /// 力量是负数时，照正数分配战斗伤害
    CombatDamageNegatePower { valid: ValidExpr },
    /// 不能成为（某些来源的）咒语或异能的目标
    CantTarget { target: Option<ValidExpr>, source: Option<ValidExpr>, activator: Option<ValidExpr>, spell_only: bool, ability_only: bool },
    /// 「进场触发多触发一次」
    Panharmonicon { card: Option<ValidExpr>, cause: Option<ValidExpr>, origin: Option<Vec<crate::state::Zone>>, destination: Option<Vec<crate::state::Zone>>, zones: Option<Vec<crate::state::Zone>> },
    /// 长尾的静态能力（手牌上限、额外下地、看牌库顶……，见 card/effects/misc.rs）
    Tail(Box<crate::card::effects::misc::TailStatic>),
    /// 静态能力、费用改变这一块的长尾（见 card/statics/restrictions.rs）
    Stx(Box<crate::card::statics::restrictions::StxStatic>),
}

/// 一条静态能力：内容＋出现条件。`anywhere` 的在任何区都起作用（「这个咒语减费」）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct StaticAbility {
    pub def: StaticDef,
    pub condition: Option<Condition>,
    pub anywhere: bool,
}

fn parse_color_word(s: &str) -> Result<Option<Color>, Unsupported> {
    Ok(Some(match s.trim() {
        "White" | "white" => Color::W,
        "Blue" | "blue" => Color::U,
        "Black" | "black" => Color::B,
        "Red" | "red" => Color::R,
        "Green" | "green" => Color::G,
        "Colorless" | "colorless" => return Ok(None),
        other => return Err(Unsupported(format!("颜色 {other}"))),
    }))
}

impl StaticAbility {
    /// 一行可能是好几条（`Mode$ CantAttack,CantBlock`）。
    pub fn compile(line: &str, svars: &BTreeMap<String, String>) -> Result<Vec<StaticAbility>, Unsupported> {
        let mut p = Params::parse(line)?;
        // 起动式异能的闪现（card/statics/restrictions.rs）
        if let Some(s) = crate::card::statics::restrictions::compile_early(&mut p, svars)? {
            return Ok(s);
        }
        // 长尾写法的预处理（ValidSA 写成的咒语筛选……），见 card/statics/layer_mods.rs
        if crate::card::statics::layer_mods::prepare_static(&mut p)? {
            return Ok(vec![]);
        }
        if matches!(p.peek("Mode"), Some("AlternativeCost" | "OptionalCost")) {
            return compile_cost_static(p, svars).map(|s| vec![s]);
        }
        // 只写了 `MayPlayWithoutManaCost$ True` 的也是许可（Karlach「直到回合结束，你可以不付法术力施放那张牌」）
        if p.peek("MayPlay").is_none() && p.peek("MayPlayWithoutManaCost").is_some() && p.peek("Mode") == Some("Continuous") {
            p.map_insert("MayPlay", "True");
        }
        if p.peek("MayPlay").is_some() {
            return compile_may_play(p, svars);
        }
        // `Mode$ DrawFromBottom | ValidPlayer$ You`：就是给牌手「从牌库底抓牌」那个关键字的持续效果
        if p.peek("Mode") == Some("DrawFromBottom") {
            let who = p.take("ValidPlayer").unwrap_or_else(|| "Player".into());
            p.map_insert("Mode", "Continuous");
            p.map_insert("Affected", &who);
            p.map_insert("AddKeyword", "You draw cards from the bottom of your library instead of the top of your library.");
        }
        let modes = p.take("Mode").ok_or_else(|| Unsupported("静态能力缺 Mode".into()))?;
        // 看手牌、坟场里起作用的……（card/statics/restrictions.rs）
        if let Some(s) = crate::card::statics::restrictions::compile_zone(&mut p, svars, &modes)? {
            return Ok(s);
        }
        let anywhere = match p.take("EffectZone").as_deref() {
            None | Some("Battlefield") => false,
            // 战场以外的各区：只改自己的（下面 anywhere_ok 把关）
            Some("All") | Some("Graveyard,Hand,Library,Command,Stack") => true,
            Some(z) => return Err(Unsupported(format!("静态能力在 {z} 起作用"))),
        };
        // 作用于别的区的（看牌库顶……）
        if let Some(s) = crate::card::effects::misc::compile_zone_static(&mut p, svars, anywhere, &modes)? {
            return Ok(s);
        }
        match p.take("AffectedZone").as_deref() {
            None | Some("Battlefield") => {}
            Some(z) => return Err(Unsupported(format!("静态能力作用于 {z}"))),
        }
        let condition = take_static_condition(&mut p, svars)?;
        let valid = |p: &mut Params, key: &str| p.take(key).map(|v| ValidExpr::parse(&v)).transpose();
        let need = |v: Option<ValidExpr>, key: &str| v.ok_or_else(|| Unsupported(format!("静态能力缺 {key}")));
        let valid_p = |p: &mut Params, key: &str| p.take(key).map(|v| ValidExpr::parse(&v)).transpose();
        let mut out = Vec::new();
        let card_valid = valid(&mut p, "ValidCard")?;
        // 闪现只在某些步骤、某人的回合（CastWithFlash 的 Phases$、PlayerTurn$）
        let mut more_cond: Option<Condition> = None;
        // 「可以付……本回合不受这个效果影响」（card/statics/restrictions.rs）
        let mut ignore_grant = match p.take("IgnoreEffectCost") {
            Some(c) => {
                // 受影响的是部分牌手（「拥有永久物最多的牌手」）时只有他们能付
                let players = p.peek("Affected").filter(|a| a.starts_with("Player.")).map(ValidExpr::parse).transpose()?;
                Some(crate::card::statics::restrictions::ignore_effect_grant(&c, p.peek("AffectedDefined") == Some("Enchanted"), players)?)
            }
            None => None,
        };
        for mode in modes.split(',').map(str::trim) {
            let def = match mode {
                "Continuous" => {
                    let defined = match p.take("AffectedDefined").as_deref() {
                        None => None,
                        Some("Enchanted") => Some(Defined::Enchanted),
                        Some("Equipped") => Some(Defined::Equipped),
                        Some("Self") => Some(Defined::Itself),
                        // 「被它结附或装备的」：层系统里与被结附的同样取 attached_to
                        Some("AttachedBy Self") => Some(Defined::Enchanted),
                        // 效果对象的来源（「Havengul Lich 有那张牌的起动式异能」）
                        Some("EffectSource") => Some(Defined::Mem(crate::card::effects::flow::MemRef::EffectSource)),
                        Some(d) => return Err(Unsupported(format!("AffectedDefined {d}"))),
                    };
                    let cda = p.flag("CharacteristicDefining");
                    let mut affected = Affected { defined, valid: valid(&mut p, "Affected")? };
                    // 「为它从轮抓里移出的牌有飞行，它就有飞行」：每个关键字一条，条件是移出的牌带着它（crate::deck_notes）
                    if let Some(card) = p.take("FromDraftNotes") {
                        let kws = p.take("AddKeyword").unwrap_or_default();
                        p.finish("静态能力 Continuous")?;
                        for k in kws.split('&').map(str::trim).filter(|k| !k.is_empty()) {
                            let note = Condition::Fxp(crate::card::effects::params::FxpCond::DraftKeyword { card: card.trim().to_string(), keyword: k.to_string() });
                            let cond = Some(match condition.clone() {
                                Some(c0) => Condition::All(vec![c0, note]),
                                None => note,
                            });
                            out.push(StaticAbility { def: StaticDef::Continuous { affected: affected.clone(), mods: vec![Mod::AddKeyword(Keyword::parse(k)?)], cda }, condition: cond, anywhere });
                        }
                        return Ok(out);
                    }
                    // 只在某些步骤里（「在你的结束步骤里，……」）
                    if let Some(s) = p.take("Phases") {
                        more_cond = Some(Condition::Fxp(crate::card::effects::params::FxpCond::Steps(crate::card::activated::limits::parse_steps(&s)?)));
                    }
                    // 锁定文字不受改字效果影响：我们的改字效果不碰赋予的触发，照常
                    p.take("LockInText");
                    // `AddAbilities$` 是 `AddAbility$` 的笔误（Supper for Spiders）
                    if p.peek("AddAbility").is_none() {
                        if let Some(v) = p.take("AddAbilities") {
                            p.map_insert("AddAbility", &v);
                        }
                    }
                    if affected.defined.is_none() && affected.valid.is_none() {
                        if !cda {
                            return Err(Unsupported("持续效果没有作用对象".into()));
                        }
                        affected.defined = Some(Defined::Itself);
                    }
                    let mut mods = Vec::new();
                    mods.extend(crate::card::statics::layer_mods::take_shared_keywords(&mut p)?);
                    for (key, make) in [
                        ("AddPower", Mod::AddPower as fn(Amount) -> Mod),
                        ("AddToughness", Mod::AddToughness),
                        ("SetPower", Mod::SetPower),
                        ("SetToughness", Mod::SetToughness),
                    ] {
                        if let Some(v) = p.take(key) {
                            mods.push(make(Amount::parse(&v, svars)?));
                        }
                    }
                    // 共有关键字、按法术力值的保护（card/keyword/dynamic.rs）
                    if let Some(k) = crate::card::keyword::dynamic::take_static(&mut p)? {
                        mods.push(Mod::AddKeyword(k));
                    }
                    if let Some(list) = p.take("AddKeyword") {
                        for k in list.split('&') {
                            // 带触发的关键字（制造、挑衅、模块……）赋予成触发（card/cost/parts.rs）
                            mods.extend(crate::card::cost::parts::granted_keyword_mods(k.trim(), svars)?);
                        }
                    }
                    if let Some(list) = p.take("AddType") {
                        // 「Legendary,Soldier」「Food,Blood,Clue」：逗号也是分隔
                        for t in list.split(&['&', ','][..]).map(str::trim) {
                            // 来源选的类别（ChooseType 记下的第一个／第二个）
                            if let Some(i) = match t {
                                "ChosenType" => Some(0),
                                "ChosenType2" => Some(1),
                                _ => None,
                            } {
                                mods.push(Mod::Tail(Box::new(crate::card::effects::misc::TailMod::AddChosenType(i))));
                                continue;
                            }
                            // 最后印记的那张生物牌的生物类别（Duplicant）
                            if t == "ImprintedCreatureType" {
                                mods.push(Mod::Tail(Box::new(crate::card::effects::misc::TailMod::AddImprintedCreatureTypes)));
                                continue;
                            }
                            // 「是所有非基本／基本地类别」：Tron 三件、门、洞穴……；平原到树林
                            if let Some(all) = crate::card::statics::layer_mods::all_land_types(t) {
                                mods.extend(all.iter().map(|s| Mod::AddSubtype((*s).to_string())));
                                continue;
                            }
                            let tl = crate::card::TypeLine::parse(t);
                            match (tl.types.as_slice(), tl.subtypes.as_slice()) {
                                ([ty], []) if tl.supertypes.is_empty() => mods.push(Mod::AddType(*ty)),
                                ([], [st]) if tl.supertypes.is_empty() => mods.push(Mod::AddSubtype(crate::card::statics::layer_mods::known_subtype(st)?)),
                                // 超类别（传奇、雪境、基本）
                                ([], []) if tl.supertypes.len() == 1 => mods.push(Mod::Fxp(Box::new(crate::card::effects::params::FxpMod::AddSupertype(tl.supertypes[0])))),
                                _ => return Err(Unsupported(format!("AddType {t}"))),
                            }
                        }
                    }
                    if let Some(list) = p.take("SetColor") {
                        match list.trim() {
                            "All" => mods.push(Mod::SetColor(Color::ALL.to_vec())),
                            // 特征定义的那种是「成为指挥官时开局前选色」（crate::seat::commander），不是进战场时选的
                            "ChosenColor" if cda => mods.push(Mod::SetCommanderColor),
                            "ChosenColor" => mods.push(Mod::SetChosenColor),
                            _ => {
                                let colors = list.split(&[',', '&'][..]).map(parse_color_word).collect::<Result<Vec<_>, _>>()?;
                                mods.push(Mod::SetColor(colors.into_iter().flatten().collect()));
                            }
                        }
                    }
                    // 「失去其他所有异能，并具有……」：同一个效果里先去掉、再给（Darksteel Mutation 给的不朽要留下）
                    if p.flag("RemoveAllAbilities") {
                        mods.insert(0, Mod::RemoveAllAbilities);
                    }
                    match p.take("GainControl").as_deref() {
                        None => {}
                        Some("You") => mods.push(Mod::GainControl),
                        Some("Player.isMonarch") => mods.push(Mod::GainControlMonarch),
                        Some(c) => return Err(Unsupported(format!("GainControl {c}"))),
                    }
                    if p.flag("Goad") {
                        mods.push(Mod::Goad);
                    }
                    // 获得异能（AddAbility／AddTrigger／AddStaticAbility）；AddSVar 单独出现时只是给 AI 的提示
                    mods.extend(crate::card::activated::take_granted(&mut p, svars)?.into_iter().map(|g| Mod::Grant(Box::new(g))));
                    if p.peek("AddAbility").is_none() && p.peek("AddTrigger").is_none() && p.peek("AddReplacementEffect").is_none() {
                        p.take("AddSVar");
                    }
                    // 「是所有生物类别」＝千变（card/statics/restrictions.rs）
                    if p.flag("AddAllCreatureTypes") {
                        mods.push(Mod::AddKeyword(Keyword::Changeling));
                    }
                    mods.extend(crate::card::statics::restrictions::take_mods(&mut p)?);
                    // 长尾的改动与牌手层面的持续效果
                    let (more, mut defs) = crate::card::effects::misc::take_continuous(&mut p, svars, &affected)?;
                    // 替别人宣告战斗、投票（card/statics/restrictions.rs）
                    defs.extend(crate::card::statics::restrictions::take_player_continuous(&mut p, &affected)?);
                    mods.extend(more);
                    // 同一个效果里先去掉类别再加（「它是一个宝物神器，不再是别的」）
                    crate::card::statics::restrictions::removals_first(&mut mods);
                    let mut defs = defs.into_iter();
                    // 只用来挂「可以付费不受影响」的持续效果（Lost in Thought）：就是那条特殊动作
                    if mods.is_empty() && defs.len() == 0 && ignore_grant.is_some() {
                        let g = ignore_grant.take().expect("刚判过");
                        out.push(g);
                        continue;
                    }
                    // 只有说明文字、没有改动：规则上什么也不改（Forge 也是照读不误、什么都不做）。
                    // 给牌手的「你酷了 20%」这种徽章靠效果对象本身被数；DIY 作者常拿它写提示文字（「结附于生物」）。
                    // 别的参数都认得才走到这里：不认得的参数照样在收尾时判不支持
                    let badge = mods.is_empty() && defs.len() == 0 && p.peek("Description").is_some();
                    let def = if mods.is_empty() && !badge {
                        defs.next().ok_or_else(|| Unsupported("持续效果没有认识的改动".into()))?
                    } else {
                        StaticDef::Continuous { affected, mods, cda }
                    };
                    out.extend(defs.map(|d| StaticAbility { def: d, condition: condition.clone(), anywhere }));
                    def
                }
                "CantAttack" if p.peek("DefenderNotNearestToYouInChosenDirection").is_none() => match p.take("UnlessDefender") {
                    None => StaticDef::CantAttack { valid: need(card_valid.clone(), "ValidCard")? },
                    Some(u) => {
                        // `controlsIsland`、`!controlsLand.untapped`：防御牌手操控（不操控）这类永久物
                        let (negate, rest) = match u.strip_prefix('!') {
                            Some(r) => (true, r),
                            None => (false, u.as_str()),
                        };
                        if let Some(test) = DefenderTest::parse(rest) {
                            if negate {
                                return Err(Unsupported(format!("UnlessDefender {u}")));
                            }
                            StaticDef::CantAttackUnlessDefender { valid: need(card_valid.clone(), "ValidCard")?, test }
                        } else {
                        let cond = rest.strip_prefix("controls").ok_or_else(|| Unsupported(format!("UnlessDefender {u}")))?;
                        StaticDef::CantAttackUnless { valid: need(card_valid.clone(), "ValidCard")?, cond: ValidExpr::parse(cond)?, negate }
                        }
                    }
                },
                "CantBlock" => StaticDef::CantBlock { valid: need(card_valid.clone(), "ValidCard")? },
                "CantBlockBy" if p.peek("ValidDefender").is_none() && p.peek("ValidAttackerRelative").is_none() && p.peek("ValidBlockerRelative").is_none() => StaticDef::CantBlockBy { attacker: valid(&mut p, "ValidAttacker")?, blocker: valid(&mut p, "ValidBlocker")? },
                // 加减有色、另加费用、每回合第一个……的长尾，见 card/cost/change.rs
                "ReduceCost" | "RaiseCost" if crate::card::cost::change::compile(&mut p.clone(), svars, mode, card_valid.clone())?.is_some() => {
                    let m = crate::card::cost::change::compile(&mut p, svars, mode, card_valid.clone())?.expect("刚判过");
                    StaticDef::CostChange(Box::new(m))
                }
                "ReduceCost" | "RaiseCost" => {
                    // 咒语的，或起动式异能的
                    let ability = crate::card::cost::change::take_ability_way(&mut p)?;
                    let amount = Amount::parse(&p.take("Amount").ok_or_else(|| Unsupported("费用改变的数量".into()))?, svars)?;
                    // 「以……为目标的咒语」的加减费（ValidTarget）
                    let target = valid(&mut p, "ValidTarget")?;
                    let card = match (card_valid.clone(), &target) {
                        (Some(v), _) => v,
                        // 没写 ValidCard 就是所有咒语
                        (None, _) => ValidExpr::parse("Card")?,
                    };
                    let mut m = crate::card::cost::change::CostMod::generic(mode == "RaiseCost", card, amount);
                    m.activator = valid(&mut p, "Activator")?;
                    // 「没有以你的生物为目标就多付」
                    m.target_unless = m.target.is_none() && target.is_some() && p.flag("UnlessValidTarget");
                    m.target = target;
                    if let Some((way, min_mana)) = ability {
                        m.spell = None;
                        m.ability = Some(way);
                        m.min_mana = min_mana;
                    }
                    StaticDef::CostChange(Box::new(m))
                }
                "CastWithFlash" => {
                    let mut conds = Vec::new();
                    if let Some(s) = p.take("Phases") {
                        conds.push(Condition::Fxp(crate::card::effects::params::FxpCond::Steps(crate::card::activated::limits::parse_steps(&s)?)));
                    }
                    match p.take("PlayerTurn").as_deref() {
                        None => {}
                        Some("Opponent") => conds.push(Condition::NotYourTurn),
                        Some("True" | "You") => conds.push(Condition::YourTurn),
                        Some(x) => return Err(Unsupported(format!("CastWithFlash 的 PlayerTurn {x}"))),
                    }
                    if !conds.is_empty() {
                        more_cond = Some(if conds.len() == 1 { conds.remove(0) } else { Condition::All(conds) });
                    }
                    // `ValidSA$ Spell.Hero`：咒语的筛选就是牌的筛选（起动式异能的另算）
                    let sa = match p.peek("ValidSA") {
                        Some(v) if v == "Spell" || v.starts_with("Spell.") => p.take("ValidSA").map(|v| ValidExpr::parse(&v)).transpose()?,
                        _ => None,
                    };
                    let (valid, spell) = match (card_valid.clone(), sa) {
                        (Some(v), sa) => (v, sa),
                        (None, Some(v)) => (v, None),
                        (None, None) => (need(None, "ValidCard")?, None),
                    };
                    StaticDef::CastWithFlash { valid, spell, caster: valid_p(&mut p, "Caster")? }
                }
                "CantBeCast" if p.peek("Phases").is_none() && p.peek("Origin").is_none() && p.peek("OnlySorcerySpeed").is_none() && p.peek("cmcGT").is_none() => StaticDef::CantBeCast { valid: card_valid.clone().map_or_else(|| ValidExpr::parse("Card"), Ok)?, caster: valid(&mut p, "Caster")? },
                "CantBeActivated" if p.peek("Phases").is_none() => {
                    let (mana, kind) = crate::card::statics::restrictions::cant_activate_kind(p.take("ValidSA").as_deref())?;
                    // 没写 ValidCard：所有牌（「循环异能不能起动」连手牌里的也管）
                    let valid_card = match card_valid.clone() {
                        Some(v) => v,
                        None if kind.is_some() || p.peek("Activator").is_some() => ValidExpr::parse("Card")?,
                        None => need(None, "ValidCard")?,
                    };
                    StaticDef::CantBeActivated { valid: valid_card, activator: valid(&mut p, "Activator")?, mana, kind }
                }
                "CanAttackDefender" if p.peek("ValidAttacked").is_none() => StaticDef::CanAttackDefender { valid: need(card_valid.clone(), "ValidCard")? },
                "MinMaxBlocker" => {
                    // `Min$ All`：防御牌手的生物全都要来阻挡它（记成 u32::MAX，按人数现算）
                    let num = |p: &mut Params, k: &str| -> Result<Option<u32>, Unsupported> { p.take(k).map(|v| if v == "All" && k == "Min" { Ok(u32::MAX) } else { v.parse().map_err(|_| Unsupported(format!("{k} {v}"))) }).transpose() };
                    StaticDef::MinMaxBlocker { valid: need(card_valid.clone(), "ValidCard")?, min: num(&mut p, "Min")?, max: num(&mut p, "Max")? }
                }
                // 没写 ValidPlayer 就是所有牌手
                "CantGainLife" => StaticDef::CantGainLife { player: valid(&mut p, "ValidPlayer")?.map_or_else(|| ValidExpr::parse("Player"), Ok)? },
                "CombatDamageToughness" => StaticDef::CombatDamageToughness { valid: need(card_valid.clone(), "ValidCard")? },
                "EmpowerInstead" => StaticDef::EmpowerInstead { subtype: p.take("Type").ok_or_else(|| Unsupported("EmpowerInstead 缺 Type".into()))? },
                "CombatDamageNegatePower" => StaticDef::CombatDamageNegatePower { valid: need(card_valid.clone(), "ValidCard")? },
                "CantTarget" if p.peek("SourceCanOnlyTarget").is_none() => {
                    let (spell_only, ability_only) = match p.take("ValidSA").as_deref() {
                        None | Some("Spell,Activated") | Some("SpellAbility") => (false, false),
                        Some("Spell") => (true, false),
                        Some("Activated,Triggered") => (false, true),
                        Some(x) => return Err(Unsupported(format!("CantTarget 的 ValidSA {x}"))),
                    };
                    StaticDef::CantTarget { target: valid(&mut p, "ValidTarget")?, source: valid(&mut p, "ValidSource")?, activator: valid(&mut p, "Activator")?, spell_only, ability_only }
                }
                "Panharmonicon" if matches!(p.peek("ValidMode"), Some("ChangesZone,ChangesZoneAll") | Some("ChangesZone")) => {
                    match p.take("ValidMode").as_deref() {
                        Some("ChangesZone,ChangesZoneAll") | Some("ChangesZone") => {}
                        m => return Err(Unsupported(format!("Panharmonicon 的 ValidMode {m:?}"))),
                    }
                    StaticDef::Panharmonicon {
                        card: card_valid.clone(),
                        cause: valid(&mut p, "ValidCause")?,
                        origin: crate::card::ability::parse_zones_opt(p.take("Origin"))?,
                        destination: crate::card::ability::parse_zones_opt(p.take("Destination"))?,
                        // 触发来源所在的区（默认战场）
                        zones: crate::card::ability::parse_zones_opt(p.take("ValidZone"))?,
                    }
                }
                "MustAttack" if p.peek("MustAttack").is_none() && p.peek("ValidPlayer").is_none() => StaticDef::MustAttack { valid: need(valid(&mut p, "ValidCreature")?, "ValidCreature")? },
                // 长尾的模式（必须阻挡、如同没被阻挡、传奇规则……），见 card/statics/restrictions.rs
                other => match crate::card::statics::restrictions::compile_mode(other, &mut p, svars, card_valid.clone())? {
                    Some(d) => d,
                    None => return Err(Unsupported(format!("静态能力 {other}"))),
                },
            };
            let self_only = match &def {
                StaticDef::CostChange(m) => m.valid.is_self_only(),
                StaticDef::CastWithFlash { valid, .. } => valid.is_self_only(),
                _ => false,
            };
            // 永久物给别的咒语减费却写了 EffectZone All（Battlefield Thaumaturge）：静态能力只在战场起作用（113.6）
            let anywhere = anywhere && !(matches!(def, StaticDef::CostChange(_)) && !self_only && !crate::card::statics::restrictions::anywhere_ok(&def));
            if anywhere && !self_only && !crate::card::statics::restrictions::anywhere_ok(&def) {
                return Err(Unsupported("静态能力在 All 起作用".into()));
            }
            let condition = match (condition.clone(), more_cond.take()) {
                (Some(a), Some(b)) => Some(Condition::All(vec![a, b])),
                (a, b) => a.or(b),
            };
            out.push(StaticAbility { def, condition, anywhere });
        }
        p.finish(&format!("静态能力 {modes}"))?;
        out.extend(ignore_grant);
        Ok(out)
    }
}

/// 这个咒语自己的替代费用、可选费用：在任何区都算数（施放前就要知道）。
fn compile_cost_static(mut p: Params, svars: &BTreeMap<String, String>) -> Result<StaticAbility, Unsupported> {
    let mode = p.take("Mode").unwrap_or_default();
    let valid_sa = p.take("ValidSA");
    let valid_card = p.take("ValidCard");
    let self_spell = match (valid_sa.as_deref(), valid_card.as_deref()) {
        (Some("Spell.Self"), None) => true,
        (Some("Spell"), Some("Card.Self")) => true,
        _ => false,
    };
    if !self_spell {
        // 「施放某类咒语时你可以另付……，付了就少付」：落成可选的费用改变（card/cost/change.rs）
        if mode == "OptionalCost" {
            let mut q = p.clone();
            if let Some(vs) = &valid_sa {
                q.map_insert("ValidSA", vs);
            }
            if let Some(vc) = &valid_card {
                q.map_insert("ValidCard", vc);
            }
            if let Some(m) = crate::card::cost::change::optional_other(&mut q)? {
                let condition = crate::card::keyword::additions::take_trigger_condition(&mut q, svars)?;
                q.take("EffectZone");
                q.finish(&format!("静态能力 {mode}"))?;
                return Ok(StaticAbility { def: StaticDef::CostChange(Box::new(m)), condition, anywhere: false });
            }
        }
        // 「你可以改为付……来施放咒语」：别的咒语的替代费用走许可施放的费用办法（card/statics/restrictions.rs）
        if let Some(s) = crate::card::statics::restrictions::other_spell_alt_cost(&mode, valid_sa.as_deref(), valid_card.as_deref(), &mut p, svars)? {
            return Ok(s);
        }
        // 「你可以改付……来起动发掘」：发掘起动时另列一种付法（keywords/abilities.rs）
        if mode == "AlternativeCost" && valid_sa.as_deref() == Some("Activated.Unearth") && valid_card.is_none() {
            match p.take("ValidPlayer").as_deref() {
                None | Some("You") => {}
                Some(v) => return Err(Unsupported(format!("{mode} 的 ValidPlayer {v}"))),
            }
            // 写的是坟场里的牌受影响；能力本身由来源（战场上的它）给
            p.take("AffectedZone");
            p.take("EffectZone");
            let cost = crate::card::Cost::parse(&p.take("Cost").ok_or_else(|| Unsupported(format!("{mode} 缺 Cost")))?)?;
            let condition = crate::card::keyword::additions::take_trigger_condition(&mut p, svars)?;
            p.finish(&format!("静态能力 {mode}"))?;
            return Ok(StaticAbility { def: StaticDef::Stx(Box::new(crate::card::statics::restrictions::StxStatic::FreeUnearth { cost })), condition, anywhere: false });
        }
        return Err(Unsupported(format!("{mode} 不是这个咒语自己的")));
    }
    match p.take("ValidPlayer").as_deref() {
        None | Some("You") => {}
        Some(v) => return Err(Unsupported(format!("{mode} 的 ValidPlayer {v}"))),
    }
    let any_zone = p.peek("EffectZone") == Some("All");
    let zone = match p.take("EffectZone").as_deref() {
        None | Some("All") => crate::state::Zone::Hand,
        Some("Graveyard") => crate::state::Zone::Graveyard,
        Some(z) => return Err(Unsupported(format!("{mode} 在 {z}"))),
    };
    let mut cost = crate::card::Cost::parse(&p.take("Cost").ok_or_else(|| Unsupported(format!("{mode} 缺 Cost")))?)?;
    if cost.mana.x > 0 || cost.tap || cost.untap {
        return Err(Unsupported(format!("{mode} 的费用")));
    }
    // 这样施放也要宣告 X（费用里挑的牌按 X 筛）：X 至少 0 的记号让施放时问 X
    match p.take("Announce").as_deref() {
        None => {}
        Some("X") => cost.parts.push(crate::card::CostPart::MinX(0)),
        Some(a) => return Err(Unsupported(format!("{mode} 的 Announce {a}"))),
    }
    let condition = crate::card::keyword::additions::take_trigger_condition(&mut p, svars)?;
    let def = if mode == "AlternativeCost" {
        // 「这样施放只能用宝物产的法术力」
        let mana_from = p.take("ManaRestriction").map(|v| ValidExpr::parse(&v)).transpose()?;
        StaticDef::AlternativeCost { cost, zone, mana_from, any_zone }
    } else {
        if zone != crate::state::Zone::Hand {
            return Err(Unsupported("可选费用的区域".into()));
        }
        StaticDef::OptionalCost { cost }
    };
    p.finish(&format!("静态能力 {mode}"))?;
    Ok(StaticAbility { def, condition, anywhere: true })
}

/// 只给费用办法的许可（`MayPlayDontGrantZonePermissions`，「你施放的咒语可以改付……」）：施放者本来就限定是你，
/// `Affected$` 里的 `YouCtrl` 只会把你被允许施放的别人的牌（对手的牌在放逐区仍归对手操控）错排除，按牌面「你施放的」去掉。
fn drop_you_ctrl(affected: &str) -> String {
    affected
        .split(',')
        .map(|alt| {
            let alt = alt.trim();
            let Some((base, props)) = alt.split_once('.') else { return alt.to_string() };
            let props: Vec<&str> = props.split('+').filter(|t| *t != "YouCtrl").collect();
            if props.is_empty() {
                base.to_string()
            } else {
                format!("{base}.{}", props.join("+"))
            }
        })
        .collect::<Vec<_>>()
        .join(",")
}

/// 「你可以从某个区使用……」（`Mode$ Continuous | MayPlay$ True`）。
fn compile_may_play(mut p: Params, svars: &BTreeMap<String, String>) -> Result<Vec<StaticAbility>, Unsupported> {
    p.take("Mode");
    p.take("MayPlay");
    // 与 AffectedZone$ 重复写的 ActivationZone$（A-Demilich）
    if p.peek("ActivationZone").is_some() && p.peek("ActivationZone") == p.peek("AffectedZone") {
        p.take("ActivationZone");
    }
    // 「这样施放的咒语有不屈」：那些牌在所在区（施放前就在算费用）另得关键字
    let mut extra = Vec::new();
    if let Some(k) = p.take("AddKeyword") {
        let zones = p.peek("AffectedZone").unwrap_or("").split(',').map(str::trim).filter(|z| *z != "Stack").collect::<Vec<_>>().join(",");
        let affected = p.peek("Affected").ok_or_else(|| Unsupported("MayPlay 缺 Affected".into()))?.to_string();
        extra = StaticAbility::compile(&format!("Mode$ Continuous | Affected$ {affected} | AddKeyword$ {k} | AffectedZone$ {zones}"), svars)?;
    }
    // 次数、谁可以用、替代费用、闪现、任意类型法术力……见 card/statics/restrictions.rs
    let ext = crate::card::statics::restrictions::take_may_play_ext(&mut p, svars)?;
    let cda = p.flag("CharacteristicDefining");
    let (valid, own) = match p.take("Affected") {
        Some(v) if ext.no_zone && ext.who == crate::card::statics::restrictions::PermitWho::Controller => (ValidExpr::parse(&drop_you_ctrl(&v))?, false),
        Some(v) => (ValidExpr::parse(&v)?, false),
        // 「你可以不付法术力费用施放这张牌」（特征定义写法，没有 Affected）
        None if cda => (ValidExpr::parse("Card.Self")?, true),
        None => return Err(Unsupported("MayPlay 缺 Affected".into())),
    };
    let zones = crate::card::statics::restrictions::may_play_zones(p.take("AffectedZone"), ext.no_zone || own)?;
    // 自己的「可以从坟场／放逐区施放」在那个区起作用
    let anywhere = own
        || match p.take("EffectZone").as_deref() {
            None | Some("Battlefield") => false,
            Some(z) if z.split(',').all(|z| matches!(z.trim(), "Graveyard" | "Exile" | "All" | "Hand")) => true,
            Some(z) => return Err(Unsupported(format!("MayPlay 在 {z} 起作用"))),
        };
    let free = p.flag("MayPlayWithoutManaCost");
    let extra_cost = p.take("RaiseCost").map(|c| crate::card::Cost::parse(&c)).transpose()?;
    // 看得见：引擎里放逐区、坟场本来就公开；牌库里的（「展示着牌库顶进行对局，你可以施放牌库顶的……」）
    // 另拆一条「可以检视」：和单写 MayLookAt 的那些走同一处（Game::may_look_at_top → 知识模型、视图）
    // 放逐区里面朝下的不公开：「面朝下放逐，你可以检视并使用它」的检视也要留着。原来只在牌库那一路留，
    // 放逐区的直接丢了：亲手翻牌的人靠「看过」记着所以看得到，没翻牌却得了使用许可的人只看到牌背
    // （瓦肯心灵融合：对手放逐你牌库顶的牌，能用却看不到是什么，11-10 玩家报告）
    let mut look_exiled = None;
    let look = match p.take("MayLookAt") {
        Some(v) if zones.contains(&crate::state::Zone::Library) => {
            let viewers = ValidExpr::parse(&v)?;
            if !viewers.is_players_only() {
                return Err(Unsupported("MayLookAt 的牌手".into()));
            }
            Some(viewers)
        }
        Some(v) if zones.contains(&crate::state::Zone::Exile) => {
            look_exiled = ValidExpr::parse(&v).ok().filter(|viewers| viewers.is_players_only());
            None
        }
        _ => None,
    };
    let condition = crate::card::keyword::additions::take_trigger_condition(&mut p, svars)?;
    p.finish("静态能力 MayPlay")?;
    let mut out = vec![StaticAbility { def: StaticDef::MayPlay { valid: valid.clone(), zones, free, extra: extra_cost, ext: Box::new(ext) }, condition: condition.clone(), anywhere }];
    if let Some(viewers) = look {
        out.push(StaticAbility { def: StaticDef::Tail(Box::new(layer_mods::TailStatic::LookAt { cards: valid, viewers })), condition, anywhere });
    } else if let Some(viewers) = look_exiled {
        out.push(StaticAbility {
            def: StaticDef::Stx(Box::new(crate::card::statics::restrictions::StxStatic::LookAt { zone: crate::state::Zone::Exile, cards: valid, viewers })),
            condition,
            anywhere,
        });
    }
    out.extend(extra);
    Ok(out)
}

/// 「除非防御牌手……否则不能攻击」里对防御牌手的判断（`UnlessDefender$`，不是「操控某类永久物」的那些）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum DefenderTest {
    /// 中毒（有毒性指示物）
    Poisoned,
    /// 是君主
    Monarch,
    /// 坟场里至少 n 张牌
    GraveyardAtLeast(u32),
    /// 他操控的这类永久物比你少（`true`＝生物，`false`＝地）
    FewerThanYou(bool),
}

impl DefenderTest {
    fn parse(s: &str) -> Option<DefenderTest> {
        Some(match s {
            "IsPoisoned" => DefenderTest::Poisoned,
            "isMonarch" => DefenderTest::Monarch,
            "hasFewerCreaturesInPlayThanYou" => DefenderTest::FewerThanYou(true),
            "hasFewerLandsInPlayThanYou" => DefenderTest::FewerThanYou(false),
            _ => DefenderTest::GraveyardAtLeast(s.strip_prefix("HasCardsInGraveyard_Card_GE")?.parse().ok()?),
        })
    }
}
