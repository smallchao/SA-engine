//! 已有效果的扩展写法：分配伤害、「这回合死了改放逐」、放指示物的各种写法（多种、支援、强化、适应、
//! 蜕变成巨）、看顶挑牌的放回位置与面朝下放逐、衍生物的攻防／归属／结附／进攻／回合结束处理、
//! 变身的获得异能与去类别、亮出手牌你来挑的弃牌。执行在 crate::effects::extra。

use std::collections::BTreeMap;

use serde::Serialize;

use crate::card::ability::{parse_defined, Ability, Amount, Defined, TargetSlot, Who};
use crate::card::activated::Granted;
use crate::card::script::Params;
use crate::card::statics::Mod;
use crate::card::effects::misc::{tail, EntryOpts, TailEffect};
use crate::card::filter::valid::ValidExpr;
use crate::card::{CounterKind, Keyword, Unsupported};
use crate::state::Zone;

fn bad(s: impl Into<String>) -> Unsupported {
    Unsupported(s.into())
}

/// 伤害的扩展写法。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DamageSpec {
    pub amount: Amount,
    pub to: Who,
    pub source: Option<Defined>,
    /// 施放时宣告的分配改在结算时问（Allocate；已知简化，见报告）
    pub divided: bool,
    /// 「这回合如果它将死去，改为放逐」：点名的对象（None＝这次受到伤害的），再按筛选过滤
    pub exile_if_dies: Option<(Option<Who>, Option<ValidExpr>)>,
    /// 「平分，向下取整」（DivideEvenly$ RoundedDown）
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub evenly: bool,
    /// 「死了改放逐」只在这咒语被增幅时才有（ReplaceDyingCondition$ Kicked）
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub exile_if_kicked: bool,
    /// 不取目标，结算时从这些生物、牌手里选一个（`random`：随机选）；这时 `to` 不用
    #[serde(skip_serializing_if = "Option::is_none")]
    pub choose: Option<Box<DamageChoose>>,
    /// 结算时由这位牌手分配、可以分给其中任意几个（DividerOnResolution$，每个可以是 0）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub divider: Option<Who>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DamageChoose {
    pub cards: Option<ValidExpr>,
    pub players: Option<ValidExpr>,
    pub random: bool,
}

/// 放指示物的方式。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum CounterHow {
    /// 普通：放在作用对象上
    Plain,
    /// 增援 n（701.39）：你操控的防御力最小的生物之一
    Bolster,
    /// 适应 n（701.46）：没有 +1/+1 指示物才放
    Adapt,
    /// 蜕变成巨 n（701.37）：还没蜕变过才放，放完成为巨化
    Monstrosity,
    /// 结算时从符合的里选一个放（不取目标）；第二项：可以不选（`ChoiceOptional$`）
    Choose(ValidExpr, bool),
    /// 分配指示物的附加项（见 [`DividedMore`]）
    Divided(Box<DividedMore>),
    /// 依次从每一组符合的里各选一个放（「每种颜色各选一条那种颜色的龙」）
    ChooseEach(Vec<ValidExpr>),
    /// 这个对象身上每种指示物各放同样多个，或每种各放 n 个（EachFromSource$、CounterNum$）
    CopyFrom(Who, Option<Amount>),
    /// 这些关键字里，有哪个被 `from` 的牌共有，就放一个那种关键字指示物（`SharedKeywords$`）
    SharedKeywords(Box<SharedKw>),
    /// 选一个符合 `from` 的永久物、再选它身上的一种指示物，放一个那种的：放在 who 上（`PutOnDefined$`），
    /// 或放在「除了选的那个之外」每个符合 `each_other` 的上（`PutOnEachOther$`）；`only_new`：已经有那种的不放
    ExistingKind { from: ValidExpr, each_other: Option<ValidExpr>, only_new: bool },
    /// 照触发它的那一批放：每种放同样多个，或每种各放 n 个（`TriggeredCounterMap$`、`CounterMapValues$`）
    TriggeredMap(Option<Amount>),
    /// 放好 kinds 之后，再从这几种里选（见 [`PickKind`]）
    PickKind(Box<PickKind>),
    /// `among` 这些永久物上每有一种指示物，就放一个那种的：`onto` 有值＝每种都从这些里选一个放，
    /// 否则放在 who 上；`alt`＝每种也可以改放这一种（`EachType_`、`AltChoiceForEach$`）
    EachKindAmong { among: ValidExpr, onto: Option<ValidExpr>, alt: Option<CounterKind> },
    /// 随机分配：每一个指示物各随机放在作用对象之一上（`DividedRandomly$`）
    DividedRandomly,
}

/// 分配指示物的附加项。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DividedMore {
    /// 分至多这么多（`DividedUpTo$`）：先选分几个
    pub up_to: bool,
    /// 放上的每一个指示物，都在下一个这个时点移去一个（`RemovePhase$`）：登记的延迟触发
    pub remove_at: Option<Box<crate::card::trigger::TriggerDef>>,
}

/// 从几种指示物里选着放：一共选 `count` 次、每次放一个。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PickKind {
    pub options: Vec<CounterKind>,
    pub count: Amount,
    /// 选的几种互不相同（`ChooseDifferent$`），一次问完；否则逐次问、可以重复（`SplitAmount$`）
    pub different: bool,
    /// 每个对象各选各的（`CounterTypePerDefined$`）
    pub per_object: bool,
    /// 随机选（`RandomType$`）
    pub random: bool,
    /// 只从它身上还没有的种类里选（`UniqueType$`）
    pub unique: bool,
    /// 选中的那种放几个（「放那么多个 +1/+1 或充电指示物」）
    pub each: Amount,
    /// 放在结算时从这些里选的一个永久物上（`Choices$`），不放在作用对象上
    pub onto: Option<ValidExpr>,
}

impl PickKind {
    fn one(options: Vec<CounterKind>) -> Box<PickKind> {
        Box::new(PickKind { options, count: Amount::Fixed(1), different: true, per_object: false, random: false, unique: false, each: Amount::Fixed(1), onto: None })
    }
}

/// 「弃掉的牌里有飞行，就放一个飞行指示物；先攻也一样……」
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SharedKw {
    pub keywords: Vec<String>,
    /// 看哪些牌：点名的，或这些区里符合条件的
    pub from: Result<Who, (Vec<Zone>, ValidExpr)>,
    /// 每种都从这些里选一个放（没有就放在 who 上）
    pub onto: Option<ValidExpr>,
    pub amount: Amount,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CounterSpec {
    pub who: Who,
    pub kinds: Vec<(CounterKind, Amount)>,
    pub divided: bool,
    pub how: CounterHow,
}

/// 看顶挑牌的扩展写法。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DigSpec {
    pub who: Who,
    pub dig: Amount,
    /// None＝全部
    pub change: Option<Amount>,
    pub valid: Option<ValidExpr>,
    pub to: Zone,
    pub rest_to: Zone,
    /// 挑中的进牌库时放顶（false 放底）
    pub to_top: bool,
    /// 剩下的回牌库时放顶（false 放底）
    pub rest_top: bool,
    /// 可以少挑
    pub optional: bool,
    pub rest_random: bool,
    /// 谁来挑（`Choser$`）
    pub chooser: Option<Who>,
    /// 随机挑
    pub random: bool,
    pub opts: EntryOpts,
    /// 看的是牌库底（FromBottom$）
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub from_bottom: bool,
    /// 剩下的「可以」放去第二个地方，不放就留在原处（DestZone2Optional$）
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub rest_optional: bool,
    /// 挑中的牌亮给所有人（有 ChangeValid 且没写 NoReveal$：「你可以展示一张……放进手牌」）
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub reveal_chosen: bool,
    /// 看的牌亮给所有人（Reveal$）
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub reveal: bool,
    /// 看牌的是这位牌手（ForceReveal$，默认挑牌的人）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub looker: Option<Who>,
    /// 面朝下放逐的由这位牌手放逐、他能看（DefinedExiler$）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exiler: Option<Who>,
    /// 烙印看过的这些牌（ImprintRevealed$）
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub imprint_looked: bool,
    /// 挑出来的这组牌之间的要求（与搜寻同一套）
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub rules: Vec<crate::card::effects::misc::PickRule>,
    /// 每种双色组合各挑一张正好是那两色的（ForEachColorPair$）
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub color_pairs: bool,
}

/// 回合结束时对衍生物（或别的）做的事。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum EotAction {
    Exile,
    Sacrifice,
    Destroy,
    ReturnToHand,
    /// 洗进拥有者的牌库（`AtEOT$ Library`）
    ShuffleIntoLibrary,
}

impl EotAction {
    pub fn parse(s: &str) -> Result<EotAction, Unsupported> {
        Ok(match s.trim() {
            "Exile" => EotAction::Exile,
            "Sacrifice" => EotAction::Sacrifice,
            "Destroy" => EotAction::Destroy,
            "Hand" => EotAction::ReturnToHand,
            "Library" => EotAction::ShuffleIntoLibrary,
            o => return Err(bad(format!("AtEOT {o}"))),
        })
    }
}

/// 衍生物进场时在攻击谁。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum AttackAs {
    /// 由操控者选：取来源正在攻击的那位，否则第一位对手（已知简化）
    Auto,
    Defined(Who),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct TokenSpec {
    pub script: String,
    /// 一次产生几种：其余的衍生物脚本（各产生同样数量）
    pub extra: Vec<String>,
    pub amount: Amount,
    pub owner: Who,
    pub tapped: bool,
    pub power: Option<Amount>,
    pub toughness: Option<Amount>,
    pub attacking: Option<AttackAs>,
    pub attach_to: Option<Who>,
    /// 直到回合结束获得的关键字
    pub pump_keywords: Vec<Keyword>,
    /// 衍生物的颜色、类别取来源选过的，带上付费放逐的牌的触发、记住那些牌
    pub more: Option<Box<TokenMore>>,
}

/// 衍生物的附加项。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct TokenMore {
    /// 颜色是来源选过的颜色（`TokenColors$ ChosenColor`）
    pub chosen_colors: bool,
    /// 类别是来源选过的生物类别，名字也是它（`TokenTypes$ ChosenType`）
    pub chosen_type: bool,
    /// 衍生物记住付费时放逐的牌（`TokenRemembered$ ExiledCards`）
    pub remember_paid_exiled: bool,
    /// 衍生物带有付费时放逐的牌的全部触发式异能（`AddTriggersFrom$ ExiledCards`）
    pub triggers_from_paid_exiled: bool,
}

/// 变身（Animate／AnimateAll）的完整写法。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct AnimateSpec {
    pub who: Option<Who>,
    pub all: Option<ValidExpr>,
    pub power: Option<Amount>,
    pub toughness: Option<Amount>,
    /// 算好数值之外的改动（去类别、加类别、关键字、颜色、获得异能……），去的在前
    pub mods: Vec<Mod>,
    pub duration: crate::card::duration::Duration,
    /// 少见的附加项
    pub more: Option<Box<AnimateMore>>,
}

/// 变身的少见附加项。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct AnimateMore {
    /// 来源失去起动这个效果的那条异能（`RemoveThisAbility$`）
    pub lose_this: bool,
    /// 「你可以支付……来结束此效果」（`RevertCost$`，触手虫）：作为来源的一条起动式异能给它
    pub revert: Option<crate::card::Cost>,
    /// 获得的替代效果（`Replacements$`）：落成一个记着作用对象的效果对象，由作用对象的操控者操控，作用对象离场就结束
    pub replacements: Option<Box<crate::card::effects::flow::EffectSpec>>,
    /// 获得的起动式异能只有这个效果的操控者能起动（`TransferActivator$`，Martyrdom）
    pub transfer_activator: bool,
    /// 只改这位（这些）牌手拥有的牌（AnimateAll 改别的区时写的 `Defined$`，Teferi's Contingency「它的操控者的……」）
    pub owner: Option<Who>,
    /// 获得的异能里又给出它自己（「它永久获得这个异能」，Sibsig's Artisan）：编译时会无穷展开，
    /// 先记原文，结算到这里再编这一层（里面那层又记成原文，赋予一次展开一层）
    pub lazy: Vec<LazyGrant>,
}

/// 结算时才编译的获得异能（见 [`AnimateMore::lazy`]）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct LazyGrant {
    /// 触发式异能（否则是起动式）
    pub trigger: bool,
    pub body: String,
    pub svars: BTreeMap<String, String>,
}


/// 增益（Pump）带特殊持续时间的写法。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PumpSpec {
    pub who: Who,
    pub power: Amount,
    pub toughness: Amount,
    pub keywords: Vec<Keyword>,
    pub duration: crate::card::duration::Duration,
}


/// `K:ETBReplacement:Other:SVar名:Mandatory|Optional:起作用的区:进场的牌`，进场时附带执行那条异能。
/// 起作用的区为空时是这张牌自己进场（按筛选，如「被增幅的」）。
pub fn etb_other(rest: &str, svars: &BTreeMap<String, String>) -> Result<crate::card::ReplacementDef, Unsupported> {
    let f: Vec<&str> = rest.split(':').collect();
    let name = f[0].trim();
    let optional = match f.get(1).map(|s| s.trim()) {
        None | Some("Mandatory") | Some("") => false,
        Some("Optional") => true,
        Some(o) => return Err(bad(format!("进场替代的附加项 {o}"))),
    };
    let zone = f.get(2).map(|s| s.trim()).unwrap_or("");
    let valid = f.get(3).map(|s| s.trim()).filter(|s| !s.is_empty());
    if f.len() > 4 {
        return Err(bad("进场替代的附加项"));
    }
    let body = svars.get(name).ok_or_else(|| bad(format!("找不到 {name}")))?;
    let mut ab = crate::card::ability::compile(body, svars)?;
    if ab.modes.is_some() || !ab.slots.is_empty() {
        return Err(bad("进场替代里要取目标"));
    }
    if optional {
        match ab.nodes.first_mut() {
            Some(n) => n.optional = true,
            None => return Err(bad("进场替代没有效果")),
        }
    }
    let valid = match valid {
        Some(v) => ValidExpr::parse(v)?,
        None => ValidExpr::self_only(),
    };
    let zones = match zone {
        "" => vec![Zone::Stack, Zone::Hand, Zone::Graveyard, Zone::Exile, Zone::Library, Zone::Battlefield],
        "Battlefield" => vec![Zone::Battlefield],
        "Graveyard" => vec![Zone::Graveyard],
        z => return Err(bad(format!("进场替代在 {z} 起作用"))),
    };
    Ok(crate::card::ReplacementDef {
        event: crate::card::ReplEvent::Moved { origin: None, destination: Some(vec![Zone::Battlefield]), valid: Some(valid) },
        action: crate::card::ReplAction::Updated(ab),
        zones,
        condition: None,
        prevention: false,
    })
}

/// 永久物卡面上的 `SP$ PermanentCreature | Cost$ …`：法术力就是法术力费用，其余是附加费用（601.2b）。是这种写法返回 true。
pub fn permanent_spell_cost(p: &mut Params, mana_cost: &crate::mana::ManaCost, types: &crate::card::TypeLine, card_ext: &mut crate::card::keyword::additions::CardExt) -> Result<bool, Unsupported> {
    if !matches!(p.peek("SP"), Some("PermanentCreature" | "PermanentNoncreature")) || !types.is_permanent() {
        return Ok(false);
    }
    let c = p.take("Cost").ok_or_else(|| bad("永久物咒语缺 Cost"))?;
    let cost = crate::card::Cost::parse(&c)?;
    if cost.tap || cost.untap || cost.mana != *mana_cost {
        return Err(bad(format!("咒语费用 {c}")));
    }
    if !card_ext.additional.is_empty() {
        return Err(bad("附加费用写了两处"));
    }
    if !cost.parts.is_empty() {
        card_ext.additional.push(crate::card::Cost { parts: cost.parts, ..crate::card::Cost::default() });
    }
    p.take("SP");
    // 只是说明文字与 AI 提示
    for k in ["AdditionalDesc", "PrecostDesc", "AILogic"] {
        p.take(k);
    }
    let rest = std::mem::replace(p, Params::parse("")?);
    rest.finish("永久物咒语")?;
    Ok(true)
}

/// 转移伤害：`ReplaceEffect | VarName$ Affected | VarValue$ 新的受影响者 | VarType$ …`，之后接的子异能照做。
pub fn redirect_action(p: &mut Params, svars: &BTreeMap<String, String>) -> Result<crate::card::ReplAction, Unsupported> {
    let to = defined_at(&p.take("VarValue").ok_or_else(|| bad("ReplaceEffect 缺 VarValue"))?, None, None)?;
    p.take("VarType");
    p.take("DB");
    let then = match p.take("SubAbility") {
        Some(sub) => crate::card::ability::compile(svars.get(&sub).ok_or_else(|| bad(format!("找不到子异能 {sub}")))?, svars)?,
        None => Ability::default(),
    };
    if then.needs_decisions() || then.modes.is_some() {
        return Err(bad("替代效果里要做选择"));
    }
    let rest = std::mem::replace(p, Params::parse("")?);
    rest.finish("替代 ReplaceEffect")?;
    Ok(crate::card::ReplAction::Redirect { to, then })
}

/// 反射法术力：这些永久物能产的那几种（`Produce`，按颜色或按种类），或它们的颜色（`Is`）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Reflect {
    pub valid: ValidExpr,
    /// true：它们是什么颜色；false：它们能产什么
    pub colors_of: bool,
    /// 按种类（含无色）而不是只按颜色
    pub by_type: bool,
    /// 看哪个区的牌；空＝战场上的永久物
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub zones: Vec<crate::state::Zone>,
    /// 看的是付这条异能的费用时挑的那张（牺牲的、重置的；`Defined.Sacrificed`、`Defined.Untapped`）
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub paid: bool,
}

/// `AB$ ManaReflected | Cost$ T | Valid$ Land.YouCtrl | ColorOrType$ Type | ReflectProperty$ Produce` 这类法术力异能。
pub fn reflected_mana(p: &mut Params, cost: crate::card::Cost, svars: &BTreeMap<String, String>) -> Result<crate::card::ManaAbility, Unsupported> {
    p.take("AB");
    let valid = p.take("Valid").ok_or_else(|| bad("ManaReflected 缺 Valid"))?;
    // 「它自己的颜色」：筛选就是它自己；烙印的、它放逐的牌在放逐区，「你坟场里的」在坟场
    use crate::state::Zone;
    let paid = matches!(valid.as_str(), "Defined.Sacrificed" | "Defined.Untapped");
    let (valid, zones) = match valid.as_str() {
        "Defined.Self" => ("Card.Self".to_string(), vec![]),
        // 付费挑的那张：候选就是费用里能挑的那些（crate::effects::extra）
        "Defined.Sacrificed" | "Defined.Untapped" => ("Card".to_string(), vec![]),
        "Defined.Imprinted" => ("Card.IsImprinted".to_string(), vec![Zone::Exile]),
        "Defined.ExiledWith" => ("Card.ExiledWithSource".to_string(), vec![Zone::Exile]),
        v => match v.strip_prefix("Defined.ValidGraveyard ") {
            Some(g) => (g.to_string(), vec![Zone::Graveyard]),
            None if v.starts_with("Defined.") => return Err(bad(format!("ManaReflected 的 Valid {valid}"))),
            None => (valid.clone(), vec![]),
        },
    };
    let by_type = match p.take("ColorOrType").as_deref() {
        Some("Type") => true,
        Some("Color") => false,
        c => return Err(bad(format!("ColorOrType {c:?}"))),
    };
    let colors_of = match p.take("ReflectProperty").as_deref() {
        Some("Produce") => false,
        Some("Is") => true,
        r => return Err(bad(format!("ReflectProperty {r:?}"))),
    };
    let mut ext = crate::card::activated::ManaExt::default();
    if let Some(v) = p.take("RestrictValid") {
        ext.restrict = Some(crate::card::filter::players_defined::parse_restrict(&v)?);
    }
    ext.condition = crate::card::keyword::additions::take_trigger_condition(p, svars)?;
    // 产几点是变量（起动时取值，见 Game::finalize_mana）
    if let Some(a) = p.take("Amount") {
        ext.amount = Some(crate::card::ability::Amount::parse(&a, svars)?);
    }
    let rest = std::mem::replace(p, Params::parse("")?);
    rest.finish("法术力异能 ManaReflected")?;
    let produce = crate::card::ManaProduce::Reflected(Box::new(Reflect { valid: ValidExpr::parse(&valid)?, colors_of, by_type, zones, paid }));
    Ok(crate::card::ManaAbility { cost, produce, amount: 1, ext })
}

/// 亮出手牌、由你挑着弃（Mode$ RevealYouChoose），或按筛选弃。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DiscardSpec {
    pub who: Who,
    pub amount: Amount,
    pub valid: Option<ValidExpr>,
    /// 你来挑（否则弃牌的人自己挑）
    pub you_choose: bool,
    /// 先由他亮出这么多张，你再从里面挑
    pub reveal: Option<Amount>,
    /// 弃任意张
    pub any_number: bool,
    /// 至多弃这么多张（可以少弃）
    pub up_to: bool,
    /// 随机弃（从符合的里）
    pub random: bool,
    /// 由这位牌手来挑（`RevealTgtChoose`：目标对手）；None 看 `you_choose`
    pub chooser: Option<Who>,
}

// ---------------- 是否转到这里 ----------------

fn keys(p: &Params) -> Vec<String> {
    p.to_line().split(" | ").filter_map(|kv| kv.split_once('$').map(|(k, _)| k.trim().to_string())).collect()
}

fn cosmetic(k: &str) -> bool {
    k.starts_with("AI")
        || matches!(
            k,
            "SpellDescription" | "StackDescription" | "TgtPrompt" | "TriggerDescription" | "Description" | "PrecostDesc" | "CostDesc" | "ValidTgtsDesc" | "ValidDescription" | "ChangeTypeDesc" | "Secondary" | "IsCurse"
                | "PlayerTurnDesc" | "TypeDescription" | "SpellDescriptionSuffix" | "Hidden" | "ReplacementDescription" | "Reveal" | "NonBasicSpell" | "SubAbility"
        )
}

fn beyond(p: &Params, old: &[&str]) -> bool {
    keys(p).iter().any(|k| !old.contains(&k.as_str()) && !cosmetic(k))
}

/// 这条效果的写法老路编不了、要由这里编译。
pub fn fx_wants(api: &str, p: &Params, has_slot: bool) -> bool {
    match api {
        "Counter" => p.peek("Destination").is_some_and(|d| d != "Graveyard"),
        "Sacrifice" => p.peek("SacEachValid").is_some(),
        "Untap" => p.peek("UntapUpTo").is_some(),
        "Mana" => p.peek("Defined").is_some_and(|d| d != "You"),
        "Draw" => has_slot && p.peek("Defined").is_some(),
        "PumpAll" => !matches!(p.peek("Duration"), None | Some("Permanent")),
        "DealDamage" => p.peek("DividedAsYouChoose").is_some() || p.peek("DividerOnResolution").is_some() || p.peek("ReplaceDyingDefined").is_some() || p.peek("DivideEvenly").is_some() || p.peek("CardChoices").is_some() || p.peek("PlayerChoices").is_some(),
        "PutCounter" => p.peek("DividedRandomly").is_some() || p.peek("CounterType").is_none() || p.peek("CounterType").is_some_and(|k| k.contains(',')) || p.peek("DividedAsYouChoose").is_some() || p.peek("CounterTypes").is_some() || p.peek("Choices").is_some() || p.peek("EachFromSource").is_some(),
        "Dig" => {
            beyond(p, &["DigNum", "ChangeNum", "ChangeValid", "DestinationZone", "DestinationZone2", "LibraryPosition", "LibraryPosition2", "ForceRevealToController", "RestRandomOrder", "Defined"])
                || !matches!((p.peek("LibraryPosition2"), p.peek("LibraryPosition")), (None | Some("-1"), None))
                || p.peek("ChangeNum") == Some("Any")
        }
        "Token" => beyond(p, &["TokenOwner", "TokenScript", "TokenAmount", "TokenTapped"]) || !matches!(p.peek("TokenOwner"), None | Some("You")) || p.peek("TokenScript").is_some_and(|s| s.contains(',')),
        "Animate" => beyond(p, &["Duration", "Power", "Toughness", "Types", "Keywords", "RemoveCreatureTypes", "Colors", "OverwriteColors", "Defined"]) || !matches!(p.peek("Duration"), None | Some("Permanent")) || (p.peek("Colors").is_some() && p.peek("OverwriteColors").is_none()),
        "AnimateAll" => {
            beyond(p, &["ValidCards", "Zone", "Duration", "Power", "Toughness", "Types", "Keywords", "RemoveCreatureTypes", "Colors", "OverwriteColors"])
                || (p.peek("Colors").is_some() && p.peek("OverwriteColors").is_none())
                // 永久改动作用于别的区里的牌（「你手上的永久物牌永久成为神器」）：老路只认战场
                || (p.peek("Duration") == Some("Perpetual") && !matches!(p.peek("Zone"), None | Some("Battlefield")))
        }
        "Discard" => matches!(p.peek("Mode"), Some("RevealYouChoose" | "RevealTgtChoose")) || p.peek("DiscardValid").is_some() || p.peek("AnyNumber").is_some() || p.peek("UpTo").is_some(),
        "Pump" => !matches!(p.peek("Duration"), None | Some("Permanent")) || p.peek("staticAbilities").is_some() || p.peek("NoteNumber").is_some(),
        "Attach" => p.peek("Object").is_some(),
        _ => false,
    }
}

// ---------------- 编译 ----------------

fn amount_at(p: &mut Params, key: &str, default: i32, svars: &BTreeMap<String, String>, own: Option<usize>, last: Option<usize>) -> Result<Amount, Unsupported> {
    match p.take(key) {
        Some(v) => Amount::parse_at(&v, svars, own, last),
        None => Ok(Amount::Fixed(default)),
    }
}

/// 点名：记忆引用、目标写法，或普通点名（`TargetedController` 这类指最近的目标位）。
pub fn defined_at(d: &str, own: Option<usize>, last: Option<usize>) -> Result<Who, Unsupported> {
    if crate::card::effects::flow::parse_mem_defined(d).is_some() || matches!(d.trim(), "Targeted" | "TargetedCard" | "ThisTargetedCard" | "TargetedPlayer" | "ThisTargetedPlayer" | "TargetedLKICopy" | "TargetedObjects" | "ParentTarget" | "ParentTargeted") {
        return crate::card::effects::flow::parse_any_defined(d, own, last);
    }
    parse_defined(d, own.or(last))
}

fn who_of(p: &mut Params, own: Option<usize>, last: Option<usize>, default: Option<Defined>, api: &str) -> Result<Who, Unsupported> {
    if let Some(i) = own {
        if matches!(p.peek("Defined"), Some("Targeted" | "TargetedCard")) {
            p.take("Defined");
        }
        return Ok(Who::Slot(i));
    }
    match p.take("Defined") {
        Some(d) => defined_at(&d, None, last),
        None => default.map(Who::Defined).ok_or_else(|| bad(format!("{api} 没有作用对象"))),
    }
}

/// 编译转到这里的扩展写法。`ab` 是正在编的异能（支援要加目标位）；`dig_optional` 是 Dig 的「可以少挑」。
#[allow(clippy::too_many_arguments)]
pub fn compile_fx(api: &str, p: &mut Params, svars: &BTreeMap<String, String>, ab: &mut Ability, own: Option<usize>, last: Option<usize>, dig_optional: bool) -> Result<crate::card::Effect, Unsupported> {
    let e = match api {
        "DealDamage" => {
            let divider = p.take("DividerOnResolution").map(|d| crate::card::ability::parse_defined(&d, last)).transpose()?;
            let divided = p.take("DividedAsYouChoose").is_some() || divider.is_some();
            let evenly = match p.take("DivideEvenly").as_deref() {
                None => false,
                Some("RoundedDown") => true,
                Some(o) => return Err(bad(format!("DivideEvenly {o}"))),
            };
            let exile_if_kicked = match p.take("ReplaceDyingCondition").as_deref() {
                None => false,
                Some("Kicked") if p.peek("ReplaceDyingDefined").is_some() => true,
                Some(o) => return Err(bad(format!("ReplaceDyingCondition {o}"))),
            };
            let source = p.take("DamageSource").map(|d| crate::card::effects::flow::parse_source(&d, own, last)).transpose()?;
            let amount = amount_at(p, "NumDmg", 0, svars, own, last)?;
            // 「对一个生物或牌手造成伤害」（不取目标，结算时选或随机选）
            let choose = match (p.take("CardChoices"), p.take("PlayerChoices")) {
                (None, None) => None,
                (c, pl) if own.is_none() && p.peek("Defined").is_none() => Some(Box::new(DamageChoose {
                    cards: c.map(|v| ValidExpr::parse(&v)).transpose()?,
                    players: pl.map(|v| ValidExpr::parse(&v)).transpose()?,
                    random: p.flag("Random"),
                })),
                _ => return Err(bad("DealDamage 既取目标又从候选里选")),
            };
            if choose.is_some() {
                return Ok(tail(TailEffect::Damage(Box::new(DamageSpec { amount, to: Who::Defined(Defined::You), source, divided, exile_if_dies: None, evenly, exile_if_kicked, choose, divider }))));
            }
            let exile_if_dies = match p.take("ReplaceDyingDefined") {
                None => None,
                Some(d) => {
                    // `Targeted`、`Remembered.Creature`：点名，再按点后面的筛选
                    let (head, filter) = match d.split_once('.') {
                        Some((h, f)) => (h.to_string(), Some(ValidExpr::parse(&format!("Card.{f}"))?)),
                        None => (d.clone(), None),
                    };
                    // 「记住受到伤害的」要等这个节点之后才记，直接取这次受伤的
                    let who = if head == "Remembered" { None } else { Some(crate::card::effects::flow::parse_any_defined(&head, own, last)?) };
                    Some((who, filter))
                }
            };
            TailEffect::Damage(Box::new(DamageSpec { amount, to: who_of(p, own, last, None, api)?, source, divided, exile_if_dies, evenly, exile_if_kicked, choose: None, divider }))
        }
        "PutCounter" => compile_counter(p, svars, ab, own, last)?,
        "Dig" => compile_dig(p, svars, own, last, dig_optional)?,
        "Token" => compile_token(p, svars, own, last)?,
        "Animate" | "AnimateAll" => compile_animate(api, p, svars, own, last)?,
        "Sacrifice" => {
            p.take("SacEachValid");
            p.take("Mandatory");
            let valids = p.take("SacValid").ok_or_else(|| bad("Sacrifice 缺 SacValid"))?.split('&').map(|v| ValidExpr::parse(v.trim())).collect::<Result<Vec<_>, _>>()?;
            if p.take("Amount").is_some_and(|a| a != "1") {
                return Err(bad("逐类牺牲的数量"));
            }
            TailEffect::SacEach { valids, who: who_of(p, own, last, Some(Defined::You), api)? }
        }
        "Counter" => {
            // 放进牌库默认就是放顶
            let (to, bottom) = match p.take("Destination").unwrap_or_default().as_str() {
                "TopOfLibrary" => (Zone::Library, false),
                "BottomOfLibrary" => (Zone::Library, true),
                d => (crate::card::effects::misc::parse_zone(d)?, false),
            };
            TailEffect::CounterTo { who: who_of(p, own, last, None, api)?, to, bottom }
        }
        "Untap" => {
            p.take("UntapUpTo");
            let valid = ValidExpr::parse(&p.take("UntapType").ok_or_else(|| bad("Untap 缺 UntapType"))?)?;
            TailEffect::UntapUpTo { valid, amount: amount_at(p, "Amount", 1, svars, own, last)? }
        }
        "Mana" => {
            // 到回合结束前不消失、有用途限制的法术力（card/cost/parts.rs）
            let more = crate::card::cost::parts::take_mana_more(p)?;
            let produce = crate::card::ManaProduce::parse(&p.take("Produced").ok_or_else(|| bad("Mana 缺 Produced"))?)?;
            if matches!(produce, crate::card::ManaProduce::Special(_) | crate::card::ManaProduce::AnyDifferent(_)) {
                return Err(bad("点名牌手加的这种法术力"));
            }
            let amount = amount_at(p, "Amount", 1, svars, own, last)?;
            let who = defined_at(&p.take("Defined").unwrap_or_default(), own, last)?;
            return Ok(crate::card::cost::parts::wrap_mana(tail(TailEffect::ManaTo { produce, amount, who }), &more));
        }
        "Draw" => {
            // 目标只用来算数，抓牌的是点名的牌手
            let who = defined_at(&p.take("Defined").unwrap_or_default(), None, last)?;
            return Ok(crate::card::Effect::Draw { amount: amount_at(p, "NumCards", 1, svars, own, last)?, who });
        }
        "PumpAll" => {
            let duration = crate::card::duration::Duration::parse_or(p.take("Duration").as_deref(), crate::card::duration::Duration::EndOfTurn)?;
            let valid = ValidExpr::parse(&p.take("ValidCards").ok_or_else(|| bad("PumpAll 缺 ValidCards"))?)?;
            let keywords = match p.take("KW") {
                None => vec![],
                Some(list) => list.split('&').map(|k| Keyword::parse_granted(k.trim())).collect::<Result<Vec<_>, _>>()?,
            };
            TailEffect::PumpAll { valid, power: amount_at(p, "NumAtt", 0, svars, own, last)?, toughness: amount_at(p, "NumDef", 0, svars, own, last)?, keywords, duration }
        }
        // 「它获得『……』直到回合结束」的静态能力：就是只给异能的变身
        "Pump" if p.peek("staticAbilities").is_some() => {
            if ["NumAtt", "NumDef", "KW"].iter().any(|k| p.peek(k).is_some()) {
                return Err(bad("增益同时给静态能力与攻防／关键字"));
            }
            compile_animate("Animate", p, svars, own, last)?
        }
        // 给来源记下一个数（预示时的回合数）
        "Pump" if p.peek("NoteNumber").is_some() => {
            let n = p.take("NoteNumber").unwrap_or_default();
            TailEffect::NoteNumber(Amount::parse_at(&n, svars, own, last)?)
        }
        "Pump" => {
            let duration = crate::card::duration::Duration::parse_or(p.take("Duration").as_deref(), crate::card::duration::Duration::EndOfTurn)?;
            let power = amount_at(p, "NumAtt", 0, svars, own, last)?;
            let toughness = amount_at(p, "NumDef", 0, svars, own, last)?;
            let keywords = match p.take("KW") {
                None => vec![],
                Some(list) => list.split('&').map(|k| Keyword::parse_granted(k.trim())).collect::<Result<Vec<_>, _>>()?,
            };
            TailEffect::Pump(Box::new(PumpSpec { who: who_of(p, own, last, Some(Defined::Itself), api)?, power, toughness, keywords, duration }))
        }
        "Attach" => {
            let object = defined_at(&p.take("Object").unwrap_or_default(), own, last)?;
            let to = who_of(p, own, last, None, api)?;
            TailEffect::AttachObject { object, to }
        }
        "Discard" => {
            // (亮出手牌由别人挑, 随机, 由目标牌手挑)
            // 「你从先前亮出的牌里挑」（Mind Spike）：前一步已按同一筛选亮过，这里不再亮整手，只换成由你挑
            let you_pick = p.peek("Mode") == Some("YouChoose") && p.peek("DiscardValid").is_some();
            if you_pick {
                p.take("Mode");
            }
            let (you_choose, random, target_chooses) = match p.take("Mode").as_deref() {
                Some("RevealYouChoose") => (true, false, false),
                Some("TgtChoose") | None => (false, false, false),
                Some("Random") => (false, true, false),
                // 「亮出你的手牌，弃一张由目标对手选的」：弃牌的是点名的（你），挑的是目标
                Some("RevealTgtChoose") => (true, false, true),
                Some(m) => return Err(bad(format!("弃牌方式 {m}"))),
            };
            p.take("DiscardValidDesc");
            let valid = p.take("DiscardValid").map(|v| ValidExpr::parse(&v)).transpose()?;
            let reveal = p.take("RevealNumber").map(|v| Amount::parse_at(&v, svars, own, last)).transpose()?;
            let amount = amount_at(p, "NumCards", 1, svars, own, last)?;
            let any_number = p.flag("AnyNumber");
            let up_to = p.flag("UpTo");
            let (who, chooser) = if target_chooses {
                let i = own.ok_or_else(|| bad("RevealTgtChoose 没有目标"))?;
                (defined_at(&p.take("Defined").unwrap_or_else(|| "You".into()), None, last)?, Some(Who::Slot(i)))
            } else {
                (who_of(p, own, last, Some(Defined::You), api)?, you_pick.then_some(Who::Defined(Defined::You)))
            };
            TailEffect::Discard(Box::new(DiscardSpec { who, amount, valid, you_choose, reveal, any_number, up_to, random, chooser }))
        }
        other => return Err(bad(format!("效果 {other}"))),
    };
    Ok(tail(e))
}

fn compile_counter(p: &mut Params, svars: &BTreeMap<String, String>, ab: &mut Ability, own: Option<usize>, last: Option<usize>) -> Result<TailEffect, Unsupported> {
    p.take("ETB");
    let divided_total = p.take("DividedAsYouChoose");
    let divided = divided_total.is_some();
    // 分配的总数写在 DividedAsYouChoose$ 里、没写 CounterNum$ 的（「分配至多 X 个」）
    if let (Some(t), None) = (&divided_total, p.peek("CounterNum")) {
        p.map_insert("CounterNum", t);
    }
    let special = [("Bolster", CounterHow::Bolster), ("Adapt", CounterHow::Adapt), ("Monstrosity", CounterHow::Monstrosity)];
    for (key, how) in special {
        if let Some(n) = p.take(key) {
            let n = Amount::parse_at(&n, svars, own, last)?;
            let who = match how {
                CounterHow::Bolster => Who::Defined(Defined::You),
                _ => who_of(p, own, last, Some(Defined::Itself), "PutCounter")?,
            };
            return Ok(TailEffect::Counters(Box::new(CounterSpec { who, kinds: vec![(CounterKind::P1P1, n)], divided, how })));
        }
    }
    // 支援 n（701.34）：至多 n 个别的目标生物各一个 +1/+1 指示物
    if let Some(n) = p.take("Support") {
        if own.is_some() {
            return Err(bad("支援又带目标"));
        }
        // 支援 X：目标个数上限按 X 算（crate::filter::targets::slot_bounds）
        let (max, count) = match n.parse::<u32>() {
            Ok(n) => (n, None),
            Err(_) => (0, Some(Box::new(crate::card::slot::SlotCount { max: Some(Amount::parse(&n, svars)?), ..Default::default() }))),
        };
        ab.slots.push(TargetSlot { valid: ValidExpr::parse("Creature.Other")?, zone: Zone::Battlefield, min: 0, max, count });
        let slot = ab.slots.len() - 1;
        return Ok(TailEffect::Counters(Box::new(CounterSpec { who: Who::Slot(slot), kinds: vec![(CounterKind::P1P1, Amount::Fixed(1))], divided: false, how: CounterHow::Plain })));
    }
    if let Some(from) = p.take("EachFromSource") {
        if p.take("CounterType").as_deref() != Some("EachFromSource") {
            return Err(bad("EachFromSource 的写法"));
        }
        let from = defined_at(&from, own, last)?;
        let each = p.take("CounterNum").map(|v| Amount::parse_at(&v, svars, own, last)).transpose()?;
        return Ok(TailEffect::Counters(Box::new(CounterSpec { who: who_of(p, own, last, Some(Defined::Itself), "PutCounter")?, kinds: vec![], divided: false, how: CounterHow::CopyFrom(from, each) })));
    }
    // 「你操控的永久物上每有一种指示物，就放一个那种的（或改放 +1/+1）」
    if let Some(among) = p.peek("CounterTypes").and_then(|t| t.strip_prefix("EachType_")).map(str::to_string) {
        p.take("CounterTypes");
        let among = ValidExpr::parse(&among)?;
        let onto = p.take("Choices").map(|v| ValidExpr::parse(&v)).transpose()?;
        p.take("SpecifyCounter");
        let alt = p.take("AltChoiceForEach").map(|k| CounterKind::parse(&k));
        let who = match onto {
            Some(_) => Who::Defined(Defined::You),
            None => who_of(p, own, last, Some(Defined::Itself), "PutCounter")?,
        };
        return Ok(TailEffect::Counters(Box::new(CounterSpec { who, kinds: vec![], divided: false, how: CounterHow::EachKindAmong { among, onto, alt } })));
    }
    if let Some(list) = p.take("SharedKeywords") {
        let keywords: Vec<String> = list.split('&').map(|k| k.trim().to_string()).filter(|k| !k.is_empty()).collect();
        if keywords.iter().any(|k| Keyword::parse_simple(k).is_none()) {
            return Err(bad(format!("SharedKeywords {list}")));
        }
        let from = match p.take("SharedKeywordsDefined") {
            Some(d) => Ok(defined_at(&d, own, last)?),
            None => {
                let zones = crate::card::ability::parse_zones_opt(p.take("SharedKeywordsZone"))?.ok_or_else(|| bad("SharedKeywords 缺来源"))?;
                Err((zones, ValidExpr::parse(&p.take("SharedRestrictions").unwrap_or_else(|| "Card".into()))?))
            }
        };
        let onto = p.take("Choices").map(|v| ValidExpr::parse(&v)).transpose()?;
        p.take("ChoiceTitle");
        let amount = amount_at(p, "CounterNum", 1, svars, own, last)?;
        let who = match onto {
            Some(_) => Who::Defined(Defined::You),
            None => who_of(p, own, last, Some(Defined::Itself), "PutCounter")?,
        };
        return Ok(TailEffect::Counters(Box::new(CounterSpec { who, kinds: vec![], divided: false, how: CounterHow::SharedKeywords(Box::new(SharedKw { keywords, from, onto, amount })) })));
    }
    if p.flag("TriggeredCounterMap") {
        // 放指示物的人（Placer$）在 card/effects/params.rs 的 prepare 里已经取走、包成 FxpEffect::Placer
        let each = p.take("CounterMapValues").map(|v| Amount::parse_at(&v, svars, own, last)).transpose()?;
        return Ok(TailEffect::Counters(Box::new(CounterSpec { who: who_of(p, own, last, Some(Defined::Itself), "PutCounter")?, kinds: vec![], divided: false, how: CounterHow::TriggeredMap(each) })));
    }
    // 「从这几种里选一种（两种不同的、随机一种……）放上」（`CounterType$ First Strike,Vigilance,……`）
    // 「每一个指示物各选一种」（`CounterTypes$ P2P0,P1P1,P0P2 | SplitAmount$`）
    let split = p.peek("CounterTypes").is_some() && p.peek("SplitAmount").is_some();
    if p.peek("CounterType").is_some_and(|k| k.contains(',')) || split {
        let list = if split { p.take("CounterTypes") } else { p.take("CounterType") };
        let options: Vec<CounterKind> = list.unwrap_or_default().split(',').map(CounterKind::parse).collect();
        let mut s = PickKind::one(options);
        if split {
            p.take("SplitAmount");
            s.count = amount_at(p, "CounterNum", 1, svars, own, last)?;
            s.different = false;
        } else {
            s.each = amount_at(p, "CounterNum", 1, svars, own, last)?;
            if let Some(n) = p.take("ChooseDifferent") {
                s.count = Amount::Fixed(n.trim().parse().map_err(|_| bad(format!("ChooseDifferent {n}")))?);
            }
        }
        s.per_object = p.flag("CounterTypePerDefined");
        s.random = p.flag("RandomType");
        s.unique = p.flag("UniqueType");
        if let Some(v) = p.take("Choices") {
            s.onto = Some(ValidExpr::parse(&v)?);
            p.take("ChoiceTitle");
            return Ok(TailEffect::Counters(Box::new(CounterSpec { who: Who::Defined(Defined::You), kinds: vec![], divided: false, how: CounterHow::PickKind(s) })));
        }
        return Ok(TailEffect::Counters(Box::new(CounterSpec { who: who_of(p, own, last, Some(Defined::Itself), "PutCounter")?, kinds: vec![], divided: false, how: CounterHow::PickKind(s) })));
    }
    // 「一个 +1/+1 指示物，外加从这几种里选一种」
    if p.peek("CounterTypes").is_some_and(|t| t.split(',').any(|k| k.trim() == "ChosenFromList")) {
        let list = p.take("CounterTypes").unwrap_or_default();
        let fixed: Vec<(CounterKind, Amount)> = list.split(',').map(str::trim).filter(|k| *k != "ChosenFromList" && !k.is_empty()).map(|k| (CounterKind::parse(k), Amount::Fixed(1))).collect();
        let options: Vec<CounterKind> = p.take("TypeList").ok_or_else(|| bad("ChosenFromList 缺 TypeList"))?.split(',').map(CounterKind::parse).collect();
        return Ok(TailEffect::Counters(Box::new(CounterSpec { who: who_of(p, own, last, Some(Defined::Itself), "PutCounter")?, kinds: fixed, divided: false, how: CounterHow::PickKind(PickKind::one(options)) })));
    }
    // 「选一种你永久物上已有的指示物，放一个那种的」
    if p.peek("CounterType") == Some("ExistingCounter") && p.peek("Choices").is_some() {
        p.take("CounterType");
        let from = ValidExpr::parse(&p.take("Choices").unwrap_or_default())?;
        p.take("ChoicesDesc");
        p.take("ChoiceTitle");
        let only_new = p.flag("OnlyNewKind");
        let each_other = p.take("PutOnEachOther").map(|v| ValidExpr::parse(&v)).transpose()?;
        let who = match (p.take("PutOnDefined"), &each_other) {
            (Some(d), None) => defined_at(&d, own, last)?,
            (None, Some(_)) => Who::Defined(Defined::You),
            _ => return Err(bad("ExistingCounter 放在哪")),
        };
        return Ok(TailEffect::Counters(Box::new(CounterSpec { who, kinds: vec![], divided: false, how: CounterHow::ExistingKind { from, each_other, only_new } })));
    }
    if p.flag("DividedRandomly") {
        let kind = CounterKind::parse(&p.take("CounterType").ok_or_else(|| bad("PutCounter 缺 CounterType"))?);
        let n = amount_at(p, "CounterNum", 1, svars, own, last)?;
        return Ok(TailEffect::Counters(Box::new(CounterSpec { who: who_of(p, own, last, Some(Defined::Itself), "PutCounter")?, kinds: vec![(kind, n)], divided: false, how: CounterHow::DividedRandomly })));
    }
    // 分配的附加项：分至多这么多、下一个清除／结束步骤移去放上的
    let up_to = divided && p.flag("DividedUpTo");
    let remove_at = match p.take("RemovePhase") {
        None => None,
        Some(_) if !divided => return Err(bad("RemovePhase 不是分配")),
        Some(phase) => {
            let kind = p.peek("CounterType").ok_or_else(|| bad("PutCounter 缺 CounterType"))?.to_string();
            let mut sv = svars.clone();
            sv.insert("\u{1}RemovePhase".into(), format!("DB$ RemoveCounter | Defined$ DelayTriggerRemembered | CounterNum$ 1 | CounterType$ {kind}"));
            let mut t = crate::card::trigger::TriggerDef::compile(&format!("Mode$ Phase | Phase$ {phase} | Execute$ \u{1}RemovePhase"), &sv)?;
            t.zones = vec![Zone::Command];
            Some(Box::new(t))
        }
    };
    let choose = p.take("Choices").map(|v| ValidExpr::parse(&v)).transpose()?;
    p.take("ChoiceTitle");
    let may = choose.is_some() && p.flag("ChoiceOptional");
    // 从符合的里选：点名的牌手就是选的人（Chooser$ 另写时由 card/effects/params.rs 的 wrap 覆盖）；放的人见 FxpEffect::Placer
    let chooser = match choose.is_some().then(|| p.take("Defined")).flatten() {
        Some(d) => defined_at(&d, own, last)?,
        None => Who::Defined(Defined::You),
    };
    if choose.is_some() {
        p.take("Placer");
    }
    let num = amount_at(p, "CounterNum", 1, svars, own, last)?;
    let kinds: Vec<(CounterKind, Amount)> = match (p.take("CounterType"), p.take("CounterTypes")) {
        (Some(k), None) => vec![(CounterKind::parse(&k), num)],
        (None, Some(list)) => {
            let mut out = Vec::new();
            for k in list.split(',') {
                let k = k.trim();
                if k.starts_with("EachType") || k == "ChosenFromList" || k.is_empty() {
                    return Err(bad(format!("CounterTypes {k}")));
                }
                out.push((CounterKind::parse(k), num.clone()));
            }
            out
        }
        _ => return Err(bad("PutCounter 缺 CounterType")),
    };
    if let Some(v) = choose {
        return Ok(TailEffect::Counters(Box::new(CounterSpec { who: chooser, kinds, divided: false, how: CounterHow::Choose(v, may) })));
    }
    let how = if up_to || remove_at.is_some() { CounterHow::Divided(Box::new(DividedMore { up_to, remove_at })) } else { CounterHow::Plain };
    Ok(TailEffect::Counters(Box::new(CounterSpec { who: who_of(p, own, last, Some(Defined::Itself), "PutCounter")?, kinds, divided, how })))
}

fn zone_of(p: &mut Params, key: &str, default: Zone) -> Result<Zone, Unsupported> {
    p.take(key).map(|z| crate::card::effects::misc::parse_zone(&z)).transpose().map(|z| z.unwrap_or(default))
}

fn compile_dig(p: &mut Params, svars: &BTreeMap<String, String>, own: Option<usize>, last: Option<usize>, optional: bool) -> Result<TailEffect, Unsupported> {
    for k in ["ForceRevealToController", "SkipReorder", "NoLooking", "PromptToSkipOptionalAbility", "OptionalAbilityPrompt", "PrimaryPrompt", "AdditionalDesc", "Mandatory"] {
        p.take(k);
    }
    let from_bottom = p.flag("FromBottom");
    let rest_optional = p.flag("DestZone2Optional");
    let reveal = p.flag("Reveal");
    let reveal_chosen = p.flag("RevealChosen");
    let looker = p.take("ForceReveal").map(|d| defined_at(&d, own, last)).transpose()?;
    let exiler = p.take("DefinedExiler").map(|d| defined_at(&d, own, last)).transpose()?;
    let imprint_looked = p.flag("ImprintRevealed");
    let color_pairs = p.flag("ForEachColorPair");
    let mut rules = Vec::new();
    if let Some(v) = p.take("WithTotalCMC") {
        rules.push(crate::card::effects::misc::PickRule::TotalCmcAtMost(Amount::parse_at(&v, svars, own, last)?));
    }
    if p.flag("WithDifferentPowers") {
        rules.push(crate::card::effects::misc::PickRule::DifferentPower);
    }
    let mut optional = optional;
    let change = match p.take("ChangeNum").as_deref() {
        // 每种双色组合各一张：至多十张
        None if color_pairs => Some(Amount::Fixed(10)),
        None => Some(Amount::Fixed(1)),
        Some("All") => None,
        // 「任意张」：可以一张都不挑
        Some("Any") => {
            optional = true;
            None
        }
        Some(v) => Some(Amount::parse_at(v, svars, own, last)?),
    };
    let to = zone_of(p, "DestinationZone", Zone::Hand)?;
    let rest_to = zone_of(p, "DestinationZone2", Zone::Library)?;
    let pos = |v: Option<String>, default_top: bool| -> Result<bool, Unsupported> {
        match v.as_deref() {
            None => Ok(default_top),
            Some("0") => Ok(true),
            Some("-1") => Ok(false),
            Some(x) => Err(bad(format!("Dig 的牌库位置 {x}"))),
        }
    };
    // 挑中的牌进牌库：不写位置就是放到底（Forge DigEffect 的默认 -1；心灵雕塑师杰斯 +2「可以放到底」）
    let to_top = pos(p.take("LibraryPosition"), false)?;
    let rest_top = pos(p.take("LibraryPosition2"), false)?;
    let chooser = p.take("Choser").or_else(|| p.take("Chooser")).map(|d| parse_defined(&d, last)).transpose()?;
    let random = p.flag("RandomChange");
    let valid = p.take("ChangeValid").map(|v| ValidExpr::parse(&v)).transpose()?;
    let dig = amount_at(p, "DigNum", 1, svars, own, last)?;
    let rest_random = p.flag("RestRandomOrder");
    let mut opts = EntryOpts { tapped: p.flag("Tapped"), ..EntryOpts::default() };
    if p.flag("ExileFaceDown") {
        opts.face_down = true;
        opts.may_look = p.flag("WithMayLook");
    }
    crate::card::effects::misc::take_face_down(p, to, &mut opts)?;
    // 在你的操控下进战场
    match p.take("GainControl").as_deref() {
        None => {}
        Some("True") | Some("true") if to == Zone::Battlefield => opts.controller = Some(Who::Defined(Defined::You)),
        Some(g) => return Err(bad(format!("Dig 的 GainControl {g}"))),
    }
    if rest_optional && (change.is_some() || random) {
        return Err(bad("DestZone2Optional 配挑牌"));
    }
    if let Some(k) = p.take("WithCounters").or_else(|| p.take("ExileWithCounters")) {
        opts.counters.push((CounterKind::parse(&k), amount_at(p, "WithCountersAmount", 1, svars, own, last)?));
    }
    if let Some(name) = p.take("StaticEffect") {
        let line = svars.get(&name).ok_or_else(|| bad(format!("找不到 {name}")))?;
        let mut st = crate::card::StaticAbility::compile(line, svars)?;
        if st.len() != 1 {
            return Err(bad("StaticEffect 的写法"));
        }
        opts.static_effect = Some(Box::new(st.remove(0)));
    }
    if let Some(a) = p.take("Attacking") {
        opts.attacking = Some(attack_as(&a, last)?);
    }
    let who = who_of(p, own, last, Some(Defined::You), "Dig")?;
    Ok(TailEffect::Dig(Box::new(DigSpec { who, dig, change, valid, to, rest_to, to_top, rest_top, optional, rest_random, chooser, random, opts, from_bottom, rest_optional, reveal, reveal_chosen, looker, exiler, imprint_looked, rules, color_pairs })))
}

pub fn attack_as(v: &str, last: Option<usize>) -> Result<AttackAs, Unsupported> {
    Ok(match v.trim() {
        "True" | "true" => AttackAs::Auto,
        d => {
            // `RememberedPlayer & Valid Planeswalker.ControlledBy Remembered`：取前一段的牌手（已知简化：不给攻击鹏洛客的选项）
            let first = d.split('&').next().unwrap_or("").trim();
            AttackAs::Defined(parse_defined(first, last)?)
        }
    })
}

fn compile_token(p: &mut Params, svars: &BTreeMap<String, String>, own: Option<usize>, last: Option<usize>) -> Result<TailEffect, Unsupported> {
    p.take("LockTokenScript");
    let owner = match p.take("TokenOwner") {
        None => Who::Defined(Defined::You),
        Some(o) => match (o.as_str(), own) {
            ("Targeted" | "TargetedPlayer", Some(i)) => Who::Slot(i),
            _ => defined_at(&o, own, last)?,
        },
    };
    let script = p.take("TokenScript").ok_or_else(|| bad("Token 缺 TokenScript"))?;
    let extra: Vec<String> = script.split(',').skip(1).map(|s| s.trim().to_string()).collect();
    let script = script.split(',').next().unwrap_or("").trim().to_string();
    let amount = amount_at(p, "TokenAmount", 1, svars, own, last)?;
    let power = p.take("TokenPower").map(|v| Amount::parse_at(&v, svars, own, last)).transpose()?;
    let toughness = p.take("TokenToughness").map(|v| Amount::parse_at(&v, svars, own, last)).transpose()?;
    let attacking = p.take("TokenAttacking").map(|v| attack_as(&v, last)).transpose()?;
    let attach_to = match p.take("AttachedTo") {
        None => None,
        Some(a) => Some(match (a.as_str(), own) {
            ("Targeted" | "ThisTargetedCard", Some(i)) => Who::Slot(i),
            _ => defined_at(&a, own, last)?,
        }),
    };
    let pump_keywords = match p.take("PumpKeywords") {
        None => vec![],
        Some(list) => {
            match p.take("PumpDuration").as_deref() {
                None | Some("EOT" | "EndOfTurn" | "UntilEndOfTurn") => {}
                Some(d) => return Err(bad(format!("衍生物关键字持续 {d}"))),
            }
            list.split('&').map(|k| Keyword::parse_granted(k.trim())).collect::<Result<Vec<_>, _>>()?
        }
    };
    let mut more = TokenMore::default();
    for (key, want, flag) in [("TokenColors", "ChosenColor", 0), ("TokenTypes", "ChosenType", 1), ("TokenRemembered", "ExiledCards", 2), ("AddTriggersFrom", "ExiledCards", 3)] {
        match p.take(key) {
            None => {}
            Some(v) if v.trim() == want => match flag {
                0 => more.chosen_colors = true,
                1 => more.chosen_type = true,
                2 => more.remember_paid_exiled = true,
                _ => more.triggers_from_paid_exiled = true,
            },
            Some(v) => return Err(bad(format!("{key} {v}"))),
        }
    }
    let more = (more != TokenMore::default()).then(|| Box::new(more));
    Ok(TailEffect::Token(Box::new(TokenSpec { script, extra, amount, owner, tapped: p.flag("TokenTapped"), power, toughness, attacking, attach_to, pump_keywords, more })))
}

fn compile_animate(api: &str, p: &mut Params, svars: &BTreeMap<String, String>, own: Option<usize>, last: Option<usize>) -> Result<TailEffect, Unsupported> {
    if p.peek("LockInText").is_some() {
        return Err(bad(format!("{api} 的参数 LockInText")));
    }
    let mut more = AnimateMore { lose_this: p.flag("RemoveThisAbility"), revert: p.take("RevertCost").map(|c| crate::card::Cost::parse(&c)).transpose()?, replacements: None, transfer_activator: p.flag("TransferActivator"), owner: None, lazy: vec![] };
    if more.revert.is_some() && !more.lose_this {
        return Err(bad("RevertCost 不带 RemoveThisAbility"));
    }
    // 单个的 Animate 写 `ValidCards$ Self`（Gigantoplasm 给复制品的异能）：就是它自己，与缺省相同
    if api == "Animate" && p.peek("ValidCards") == Some("Self") && p.peek("Defined").is_none() {
        p.take("ValidCards");
    }
    // 永久改动（perpetually）作用于别的区里的牌（「你手上的生物牌永久获得……」）：点名那些区里符合的牌
    let mut zoned_all: Option<Who> = None;
    let all = if api == "AnimateAll" {
        let mut zones: Option<Vec<Zone>> = None;
        match p.take("Zone").as_deref() {
            None | Some("Battlefield") => {}
            Some(z) if p.peek("Duration") == Some("Perpetual") => {
                zones = Some(crate::card::ability::parse_zones_opt(Some(z.to_string()))?.unwrap_or_default().into_iter().filter(|z| *z != Zone::Gone).collect());
            }
            Some(z) => return Err(bad(format!("AnimateAll 在 {z}"))),
        }
        let valid = ValidExpr::parse(&p.take("ValidCards").ok_or_else(|| bad("AnimateAll 缺 ValidCards"))?)?;
        match zones {
            Some(zones) => {
                zoned_all = Some(Who::Defined(Defined::ValidIn { zones, valid }));
                if let Some(d) = p.take("Defined") {
                    more.owner = Some(defined_at(&d, own, last)?);
                }
                None
            }
            None => Some(valid),
        }
    } else {
        None
    };
    let duration = crate::card::duration::Duration::parse_or(p.take("Duration").as_deref(), crate::card::duration::Duration::EndOfTurn)?;
    let power = p.take("Power").map(|v| Amount::parse_at(&v, svars, own, last)).transpose()?;
    let toughness = p.take("Toughness").map(|v| Amount::parse_at(&v, svars, own, last)).transpose()?;
    // 先去后加
    let mut mods = crate::card::statics::layer_mods::take_type_removals(p)?;
    if p.flag("RemoveAllAbilities") {
        mods.push(Mod::RemoveAllAbilities);
    }
    // 「失去法术力异能以外的所有异能」（同一效果里后面获得的触发照样有，613.7 同一效果按书写顺序）
    if p.flag("RemoveNonManaAbilities") {
        mods.push(Mod::Stx(Box::new(crate::card::statics::restrictions::StxMod::RemoveNonManaAbilities)));
    }
    if let Some(list) = p.take("Types") {
        for t in list.split(',').map(str::trim) {
            // 来源选的类别：结算时按来源记下的换成真类别（effects/extra/variants.rs）
            if let Some(i) = crate::card::statics::layer_mods::chosen_type_index(t) {
                mods.push(Mod::Tail(Box::new(crate::card::effects::misc::TailMod::AddChosenType(i))));
                continue;
            }
            let tl = crate::card::TypeLine::parse(t);
            match (tl.supertypes.as_slice(), tl.types.as_slice(), tl.subtypes.as_slice()) {
                ([], [ty], []) => mods.push(Mod::AddType(*ty)),
                ([], [], [st]) => mods.push(Mod::AddSubtype(crate::card::statics::layer_mods::known_subtype(st)?)),
                _ => return Err(bad(format!("{api} 类别 {t}"))),
            }
        }
    }
    // 「是所有生物类别」按千变算（已知简化：千变是关键字，失去所有异能时会跟着没）
    if p.flag("AddAllCreatureTypes") {
        mods.push(Mod::AddKeyword(Keyword::Changeling));
    }
    if let Some(list) = p.take("Keywords") {
        for k in list.split('&') {
            mods.push(Mod::AddKeyword(Keyword::parse(k.trim())?));
        }
    }
    mods.extend(crate::card::statics::layer_mods::take_keyword_mods(p)?);
    if let Some(c) = p.take("Colors") {
        let cols = crate::card::statics::layer_mods::color_list(&c.replace("Colorless", ""))?;
        if p.flag("OverwriteColors") {
            mods.push(Mod::SetColor(cols));
        } else {
            mods.push(Mod::Tail(Box::new(crate::card::effects::misc::TailMod::AddColors(cols))));
        }
    }
    // 获得的异能：触发、起动、静态（持续效果类的不收）
    // 获得的异能里又给出它自己（「它永久获得这个异能」，Sibsig's Artisan）：编译会无穷展开，判不支持
    let (_guard, recursive) = GrantGuard::enter(p.peek("Triggers").into_iter().chain(p.peek("Abilities")).chain(p.peek("staticAbilities")));
    let names = |list: &str| -> Vec<String> { list.split(&[',', '&'][..]).map(str::trim).filter(|s| !s.is_empty()).map(String::from).collect() };
    let body_of = |n: &str| -> Result<String, Unsupported> { svars.get(n).cloned().ok_or_else(|| bad(format!("找不到 {n}"))) };
    let named = |list: &str| -> Result<Vec<String>, Unsupported> { names(list).iter().map(|n| body_of(n)).collect() };
    if let Some(list) = p.take("Triggers") {
        for n in names(&list) {
            let body = body_of(&n)?;
            if recursive.contains(&n) {
                more.lazy.push(LazyGrant { trigger: true, body, svars: svars.clone() });
                continue;
            }
            mods.push(Mod::Grant(Box::new(Granted::Trigger(crate::card::TriggerDef::compile(&body, svars)?))));
        }
    }
    if let Some(list) = p.take("Abilities") {
        for n in names(&list) {
            let body = body_of(&n)?;
            if recursive.contains(&n) {
                more.lazy.push(LazyGrant { trigger: false, body, svars: svars.clone() });
                continue;
            }
            mods.push(Mod::Grant(Box::new(match crate::card::activated::compile_ability_line(&body, svars)? {
                crate::card::activated::AbilityLine::Activated(a) => Granted::Activated(a),
                crate::card::activated::AbilityLine::Mana(m) => Granted::Mana(m),
            })));
        }
    }
    if let Some(list) = p.take("staticAbilities") {
        if let Some(n) = names(&list).iter().find(|n| recursive.contains(n)) {
            return Err(bad(format!("获得的静态能力又给出它自己 {n}")));
        }
        for body in named(&list)? {
            // 获得的费用改变和牌上自带的走同一条读法（Prophet of the Planeswalker：忠诚异能多付 [+1]）
            let compiled = match crate::card::cost::parts::cost_statics(&body, svars)? {
                Some(st) => st,
                None => crate::card::StaticAbility::compile(&body, svars)?,
            };
            for s in compiled {
                crate::card::statics::restrictions::check_granted_continuous(&s)?;
                mods.push(Mod::Grant(Box::new(Granted::Static(s))));
            }
        }
    }
    // 被赋予的异能引用的 SVar 就在这张牌里，编译时已经读过；只给 AI 看的 SVar（`MustBeBlocked` 之类）也写在这里
    p.take("sVars");
    // 给获得的异能带上它要用的 SVar（Sibsig's Artisan）：那些 SVar 就在这张牌里，编译时已经读过
    p.take("AddSVar");
    let repl_names = p.take("Replacements");
    let who = match zoned_all {
        Some(w) => Some(w),
        None if all.is_some() => None,
        None => Some(who_of(p, own, last, Some(Defined::Itself), api)?),
    };
    // 战场上符合的永久物获得替代效果（Brittle Blast「对手的生物与鹏洛客永久获得『将死去时改为放逐』」）：
    // 结算时符合的那些就是作用对象
    let (who, all) = match (who, all) {
        (None, Some(v)) if repl_names.is_some() => (Some(Who::Defined(Defined::ValidIn { zones: vec![Zone::Battlefield], valid: v })), None),
        x => x,
    };
    if let Some(list) = repl_names {
        let w = who.clone().ok_or_else(|| bad("AnimateAll 获得替代效果"))?;
        more.replacements = Some(Box::new(granted_replacements(&list, svars, &w, duration)?));
    }
    // 什么也不改的（只改给 AI 看的 SVar）：规则上什么也不做；别的参数没认领的由 finish 报
    let more = (more != AnimateMore::default()).then(|| Box::new(more));
    Ok(TailEffect::Animate(Box::new(AnimateSpec { who, all, power, toughness, mods, duration, more })))
}

thread_local! {
    /// 正在编译的获得异能（SVar 名），查自己给自己的递归
    static GRANTING: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// 编译获得的异能期间登记它们的名字；同名的又要编一遍就是递归授予。
struct GrantGuard(usize);

impl GrantGuard {
    /// 返回守卫与「又给出它自己」的那些名字（不再登记、由调用方记成结算时才编的原文）。
    fn enter<'a>(lists: impl Iterator<Item = &'a str>) -> (GrantGuard, Vec<String>) {
        let names: Vec<String> = lists.flat_map(|l| l.split(&[',', '&'][..])).map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
        GRANTING.with(|g| {
            let mut g = g.borrow_mut();
            let (again, fresh): (Vec<String>, Vec<String>) = names.into_iter().partition(|n| g.contains(n));
            g.extend(fresh.iter().cloned());
            (GrantGuard(fresh.len()), again)
        })
    }
}

impl Drop for GrantGuard {
    fn drop(&mut self) {
        GRANTING.with(|g| {
            let mut g = g.borrow_mut();
            let keep = g.len().saturating_sub(self.0);
            g.truncate(keep);
        });
    }
}

/// 「它获得『如果这个生物将……，改为……』」：替代效果里的「这个」改成「记着的那个」，放进效果对象。
/// 已知简化：替代里的「你」按作用对象此刻的操控者算，之后控制权改变不跟着变。
fn granted_replacements(list: &str, svars: &BTreeMap<String, String>, who: &Who, duration: crate::card::duration::Duration) -> Result<crate::card::effects::flow::EffectSpec, Unsupported> {
    // 效果对象由作用对象的操控者操控：「这张牌的操控者」就是「你」
    let svars: BTreeMap<String, String> = svars.iter().map(|(k, v)| (k.clone(), v.replace("Defined$ CardController", "Defined$ You"))).collect();
    let mut replacements = Vec::new();
    for n in list.split(&[',', '&'][..]).map(str::trim).filter(|s| !s.is_empty()) {
        let body = svars.get(n).ok_or_else(|| bad(format!("找不到 {n}")))?;
        let body = body
            .replace("Card.Self", "Card.IsRemembered")
            .replace("| ActiveZones$ Battlefield", "")
            // 「离场时改为放逐（本来就去放逐区的不算）」
            .replace("ExcludeDestination$ Exile", "Destination$ Graveyard,Hand,Library,Command");
        let mut r = crate::card::ReplacementDef::compile(&body, &svars)?;
        r.zones = vec![Zone::Command];
        replacements.push(r);
    }
    let owner = match who {
        Who::Slot(i) => Who::Defined(Defined::TargetedController(*i)),
        Who::Defined(Defined::Itself) => Who::Defined(Defined::You),
        Who::Defined(d) => Who::Defined(Defined::CtrlOf(Box::new(d.clone()))),
    };
    Ok(crate::card::effects::flow::EffectSpec {
        name: None,
        statics: vec![],
        triggers: vec![],
        replacements,
        duration,
        remember: vec![who.clone()],
        imprint: None,
        exile_on_moved: Some(vec![Zone::Battlefield]),
        forget_on_moved: None,
        owner: Some(owner),
        chosen_number: None,
        unique: false,
        more: Default::default(),
    })
}
