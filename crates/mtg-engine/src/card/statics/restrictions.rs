//! 静态能力、持续效果、费用改变这一块的编译补充（运行时在 crate::statics）。

use std::collections::BTreeMap;

use serde::Serialize;

use crate::card::script::Params;
use crate::card::statics::{Mod, StaticAbility, StaticDef};
use crate::card::filter::valid::ValidExpr;
use crate::card::{Cost, Unsupported};
use crate::state::Zone;

fn bad(s: impl Into<String>) -> Unsupported {
    Unsupported(s.into())
}

/// 持续效果里老写法没有的改动（挂在 `Mod::Stx` 下）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum StxMod {
    /// 名字变成（「它是一张名叫……的牌」）
    SetName(String),
    /// 去掉神器类别（205.3g）
    RemoveArtifactTypes,
    /// 失去法术力异能以外的所有异能（Blood Sun）
    RemoveNonManaAbilities,
    /// 另有所有非传奇生物牌的名字（`AddNames$ AllNonLegendaryCreatureNames`）
    AllNonLegendaryCreatureNames,
}

impl StxMod {
    pub fn layer(&self) -> crate::card::statics::Layer {
        match self {
            StxMod::RemoveNonManaAbilities => crate::card::statics::Layer::Ability,
            _ => crate::card::statics::Layer::Type,
        }
    }
}

/// 神器类别（205.3g）。
pub fn is_artifact_type(s: &str) -> bool {
    matches!(s, "Attraction" | "Blood" | "Bobblehead" | "Clue" | "Contraption" | "Equipment" | "Food" | "Fortification" | "Gold" | "Incubator" | "Infinity" | "Junk" | "Lander" | "Map" | "Mutagen" | "Powerstone" | "Spacecraft" | "Stone" | "Terminus" | "Treasure" | "Vehicle")
}

/// `Continuous` 里这一块认的改动：`SetName$`（不含「选定的名字」）、`RemoveArtifactTypes$`。
pub fn take_mods(p: &mut Params) -> Result<Vec<Mod>, Unsupported> {
    let mut out = Vec::new();
    if p.flag("RemoveArtifactTypes") {
        out.push(Mod::Stx(Box::new(StxMod::RemoveArtifactTypes)));
    }
    if p.flag("RemoveNonManaAbilities") {
        out.push(Mod::Stx(Box::new(StxMod::RemoveNonManaAbilities)));
    }
    if let Some(n) = p.take("AddNames") {
        if n != "AllNonLegendaryCreatureNames" {
            return Err(bad(format!("AddNames {n}")));
        }
        out.push(Mod::Stx(Box::new(StxMod::AllNonLegendaryCreatureNames)));
    }
    if let Some(n) = p.take("SetName") {
        if n == "ChosenName" {
            out.push(Mod::Tail(Box::new(crate::card::effects::misc::TailMod::SetChosenName)));
            return Ok(out);
        }
        if n.starts_with("Chosen") {
            return Err(bad(format!("SetName {n}")));
        }
        out.push(Mod::Stx(Box::new(StxMod::SetName(n))));
    }
    Ok(out)
}

/// 同一个效果里类别的「去掉」排在「加上」前面（稳定排序；别的层各自套，不受影响）。
pub fn removals_first(mods: &mut [Mod]) {
    use crate::card::effects::misc::TailMod as T;
    let is_removal = |m: &Mod| match m {
        Mod::RemoveCreatureTypes => true,
        Mod::Stx(m) => !matches!(**m, StxMod::RemoveNonManaAbilities),
        Mod::Tail(t) => matches!(**t, T::RemoveCardTypes | T::RemoveTypes(_) | T::RemoveSupertypes(_) | T::RemoveSubtypes | T::RemoveNamedSubtypes(_) | T::RemoveEnchantmentTypes | T::RemoveLandTypes),
        _ => false,
    };
    mods.sort_by_key(|m| !is_removal(m));
}

/// `TapPowerValue` 的 `Value$ X`：再加两倍力量（Sulu, Heroic Helmsman 的「力量视为三倍」）。
pub const TAP_POWER_TWICE: i32 = i32::MIN;

/// 这一块的长尾静态能力（挂在 `StaticDef::Stx` 下）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum StxStatic {
    /// 「你可以改付 `cost` 来起动发掘异能」（Highway Reaver 极速：每回合第一个发掘付 {0}，次数由条件管）
    FreeUnearth { cost: crate::card::Cost },
    /// 能阻挡就必须阻挡（509.1c）
    MustBlock { valid: ValidExpr },
    /// 牌库里的这些牌有谋划，谋划费用＝它的法术力费用
    LibraryPlot { valid: ValidExpr },
    /// 可以从牌库谋划这些牌（谋划本来只在手里起动，702.170a）
    PlotFromLibrary { valid: ValidExpr },
    /// 这些牌手的回合里各阶段倒着进行（结束、战斗后主、战斗、战斗前主、开始）
    PhaseReversed { player: ValidExpr },
    /// 回合顺序倒过来（Topsy Turvy：多于两位牌手时）
    TurnReversed,
    /// 这些永久物、咒语作为伤害来源时是无色的（Ghostly Flame）
    ColorlessDamageSource { valid: ValidExpr },
    /// 可以如同没被阻挡一般分配战斗伤害
    DamageAsUnblocked { valid: ValidExpr },
    /// 能攻击就必须攻击，而且要攻击这些牌手（508.1d）
    MustAttackDefender { valid: ValidExpr, defender: ValidExpr },
    /// 有这种地行的生物可以如同没有地行一般被阻挡；`land` 为空＝所有地行
    IgnoreLandwalk { land: Option<String>, blocker: Option<ValidExpr> },
    /// 不受传奇规则约束
    IgnoreLegendRule { valid: Option<ValidExpr> },
    /// 每次战斗最多几个生物能攻击（`defender`：攻击这些对象的）
    MaxAttackers { max: u32, defender: Option<ValidExpr> },
    /// 每次战斗最多几个生物能阻挡（`defender`：这些牌手阻挡时）
    MaxBlockers { max: u32, defender: Option<ValidExpr> },
    /// 符合的永久物的触发式异能多触发一次（Panharmonicon 的一般形式）
    TriggerTwice { card: ValidExpr, kind: TrigKind, cause: Option<ValidExpr>, player: Option<ValidExpr>, target: Option<ValidExpr>, combat: Option<bool>, zones: Option<Vec<Zone>> },
    /// 不能放上（这种）指示物：永久物（`card`）或牌手（`player`）
    CantPutCounter { card: Option<ValidExpr>, player: Option<ValidExpr>, kind: Option<crate::card::CounterKind> },
    /// 不能被牺牲
    CantSacrifice { valid: ValidExpr },
    /// 你有进攻生物时，符合的生物改为横置且进攻地进场（Kira Nerys, Firebrand）
    EntersAttacking { valid: ValidExpr },
    /// 不能抓牌；`limit`：每回合最多抓几张
    CantDraw { player: ValidExpr, limit: Option<u32> },
    /// 符合的永久物进场（或离场）不会让异能触发（Torpor Orb）
    DisableTriggers { cause: ValidExpr, origin: Option<Vec<Zone>>, destination: Option<Vec<Zone>>, source: Option<ValidExpr> },
    /// 这些永久物的结界守护不触发
    WardDisabled { source: Option<ValidExpr> },
    /// 清除步骤不移除伤害
    NoCleanupDamage { valid: ValidExpr },
    /// 步骤、阶段结束时不失去没用掉的法术力；`color` 为空是全部
    UnspentMana { player: ValidExpr, color: Option<crate::mana::Color> },
    /// 生命总数不能改变（`loss_only`：只是不能失去生命）
    LifeLocked { player: ValidExpr, loss_only: bool },
    /// 不能支付生命（作费用）
    CantPayLife { player: ValidExpr },
    /// 这些牌可以给 `viewers` 看：手牌（整手公开）、放逐区与战场上面朝下的牌
    LookAt { zone: Zone, cards: ValidExpr, viewers: ValidExpr },
    /// 在坟场里起作用的持续效果（「只要这张牌在你坟场里……」）
    FromGraveyard(Box<StaticAbility>),
    /// 除非其操控者付费，否则不能阻挡（只收法术力，`x` 是费用里 X 的值）
    /// 阻挡的附加费用；法术力以外的（付生命、横置……）在 `parts`，由 crate::casting::combat_costs 付
    BlockTax { valid: Option<ValidExpr>, attacker: Option<ValidExpr>, cost: crate::mana::ManaCost, x: Option<crate::card::Amount>, parts: Vec<crate::card::CostPart> },
    /// 在这些步骤里起动式异能不能起动（`mana`：连法术力异能也不行）
    CantActivateDuring { valid: ValidExpr, steps: Vec<crate::state::Step>, mana: bool },
    /// 不能作为施放咒语、起动异能的费用被牺牲
    CantSacrificeForCost { valid: ValidExpr },
    CantTransform { valid: ValidExpr },
    CantCrew { valid: ValidExpr },
    /// 这些灵气、装备不能结附／装备在这些对象上
    CantAttach { valid: ValidExpr, target: ValidExpr },
    /// 致命伤害按力量而非防御力判定
    LethalByPower { valid: ValidExpr },
    /// 「如果 `trigger` 进攻，`required` 也要进攻（若能）」（Viashino Bey、Ekundu Cyclops）
    AttackRequirement { trigger: ValidExpr, required: ValidExpr },
    /// 这些牌手每次战斗要用至少一个生物进攻（`defender`：进攻这些对象）
    PlayerMustAttack { player: ValidExpr, defender: Option<ValidExpr> },
    /// 横置的生物也能阻挡
    BlockTapped { valid: ValidExpr },
    /// 可以如同没有守军一般进攻这些牌手
    DefenderVs { valid: ValidExpr, attacked: ValidExpr },
    /// 不能阻挡相对它而言符合 `attacker` 的进攻生物（「力量不小于它防御力的」，筛选以阻挡者为参照）
    CantBlockRelative { blocker: ValidExpr, attacker: ValidExpr },
    /// 符合 `attacker` 的进攻生物不能被相对它而言符合 `blocker` 的生物阻挡（`ValidBlockerRelative`，筛选以进攻生物为参照）
    CantBeBlockedRelative { attacker: ValidExpr, blocker: ValidExpr },
    /// 不能成为只能以这类永久物为目标的咒语、异能的目标（Wall of Shadows）
    CantTargetOnlyBy { valid: ValidExpr, subtype: String },
    /// 进攻不会让它横置
    AttackVigilance { valid: ValidExpr },
    /// 可以如同有敏捷一般进攻这些对象（Frenzied Saddlebrute）
    AttackAsIfHasteVs { target: ValidExpr },
    /// 防御牌手符合 `defender` 时不能被阻挡
    UnblockableVs { attacker: ValidExpr, defender: ValidExpr },
    /// 只能进攻上次选定方向上最近的对手（及其鹏洛客）
    AttackNearestInDirection,
    /// 由别人宣告进攻／阻挡：`players` 的进攻（阻挡）由 `attack`（`block`）指的牌手来宣告
    Declares { players: ValidExpr, attack: Option<Decider>, block: Option<Decider> },
    /// 投票时多投几票（`optional`：可以不投的），`control`：由这位牌手替所有人投
    VoteMod { player: ValidExpr, extra: u32, optional: u32, control: bool },
    /// 这些牌手面对反派抉择时多面对几次
    VillainousExtra { player: ValidExpr, extra: u32 },
    /// 这些牌手搜寻自己牌库时由这条能力的操控者替他们选（Opposition Agent）
    ControlSearch { players: ValidExpr },
    /// 第 3 层：战场上与堆叠上这些对象文字里的颜色词都换成来源选定的颜色（Swirl the Mists）
    ColorWordsToChosen { affected: ValidExpr },
    /// 不在战场上时它自己的特征（「只要 Grist 不在战场上，它就是 1/1 昆虫生物」）
    OffBattlefieldSelf { mods: Vec<Mod> },
    /// 第 3 层：只要你坟场顶的牌符合 `valid`，它有那张牌的全部文字，另有这些异能（Volrath's Shapeshifter）
    GainTextOfTop { valid: ValidExpr, extra: Vec<crate::card::Activated> },
    /// 这些咒语不能被复制
    CantBeCopied { valid: ValidExpr },
    /// 某类咒语、异能不能让这些永久物被牺牲／放逐、不能让这些牌手弃牌（不管作为费用的）
    CantByCause { what: ByCause, card: Option<ValidExpr>, player: Option<ValidExpr>, cause: CauseKind },
    CantBeSuspected { valid: ValidExpr },
    /// 本回合不能成为君主
    CantBecomeMonarch { player: ValidExpr },
    /// 不能进入地城（`once`：本回合已经进过一次的才不能）
    CantVenture { player: ValidExpr, once: bool },
    /// 不能变成夜晚（`night` 为假：不能变成白昼）
    CantBecomeTime { night: bool },
    /// 别的牌手不能得到这些永久物的控制权
    CantGainControl { valid: ValidExpr },
    /// 法术力值大于 `cap` 的这些咒语不能施放（施放者操控的某类永久物数、他开始过的回合数）
    CantCastAbove { valid: ValidExpr, caster: Option<ValidExpr>, cap: MvCap },
    /// 所有伤害都如同来源有凋零一般造成
    WitherDamage,
    /// 对这些牌手造成的伤害如同来源有侵染一般造成
    InfectDamage { player: ValidExpr },
    /// 这种指示物最多放几个
    MaxCounter { valid: ValidExpr, kind: crate::card::CounterKind, max: i32 },
    /// 这些牌手对每种颜色（及颜色组合）的献身多 1
    DevotionBonus { player: ValidExpr },
    /// 掷硬币时改为掷两枚、忽略一枚
    FlipCoinTwice { player: ValidExpr },
    /// 掷硬币必定是正面、猜中（出现条件另看）
    FlipCoinWin { player: ValidExpr },
    /// 辐射改为得到生命
    GainLifeRadiation { player: ValidExpr },
    /// 忠诚为 0 也不进坟场
    IgnoreZeroLoyalty { valid: ValidExpr },
    /// 这些对象的帷幕对这些牌手不算数
    IgnoreShroud { entity: ValidExpr, activator: Option<ValidExpr> },
    /// 失去没用掉的法术力时失去那么多生命
    ManaBurn,
    /// 这些咒语的法术力费用少于 n 就按 n 付
    SetCostMin { valid: ValidExpr, min: u32 },
    /// 刺探时多看几张
    SurveilExtra { player: ValidExpr, extra: u32 },
    /// 它换区时指示物留着（去手牌、牌库除外）
    CountersRemain { valid: ValidExpr },
    /// 施放这个咒语只能用这些来源产的法术力（None＝一点法术力也不能用）；池里来历不明的法术力不算
    SpendOnlyFrom { sources: Option<ValidExpr> },
    /// 适应时如同它没有 +1/+1 指示物
    CanAdapt { valid: ValidExpr },
    /// 不能被传送（Beam me up 这一费用返回不了它：费用里的筛选 `beamable` 读它）
    CantBeBeamedUp { valid: ValidExpr },
    /// 某类起动式异能能多起动几次：`limit` 为 None＝不限（夸耀每回合、竭力与强化每盘）
    Activations { valid: Option<ValidExpr>, way: ActWay, player: Option<ValidExpr>, your_turn: bool, limit: Option<u32> },
    /// 这些牌手施放咒语、起动异能选目标时，能选就至少要选一个符合的
    MustTarget { player: ValidExpr, spells: bool, abilities: bool, target: ValidExpr },
    /// 可以如同有延势一般阻挡
    BlockAsIfReach { attacker: Option<ValidExpr>, blocker: Option<ValidExpr> },
    CantPhaseOut { valid: ValidExpr },
    /// 符合的（相位离开的）永久物不能相位回来
    CantPhaseIn { valid: ValidExpr },
    /// 每回合可以多起动几次忠诚异能
    ExtraLoyaltyActs { valid: ValidExpr, extra: u32 },
    /// 这张牌作为咒语在堆叠上时起作用的静态能力
    OnStack(Box<StaticAbility>),
    /// 这张牌在命令区里时也起作用的静态能力（威权）
    FromCommand(Box<StaticAbility>),
    /// 持续效果作用于战场以外这些区里的牌（「你拥有的生物牌有闪现」「所有牌都是无色」）
    InZones { zones: Vec<Zone>, inner: Box<StaticAbility> },
    /// 不能施放：只在这些步骤（`steps`）、从这些区（`origin`）、或只能在法术时机施放（`sorcery_only`）
    CantCast { valid: ValidExpr, caster: Option<ValidExpr>, steps: Vec<crate::state::Step>, origin: Option<Vec<Zone>>, sorcery_only: bool },
    /// 可以在任何能施放瞬间的时机起动忠诚异能（`equip`：装备异能）
    AbilityFlash { valid: Option<ValidExpr>, equip: bool, caster: Option<ValidExpr> },
    /// 这些对象的辟邪对你不算数
    IgnoreHexproof { entity: ValidExpr, activator: Option<ValidExpr> },
    /// 可以如同有敏捷一般起动 {T} 异能
    AbilitiesAsIfHaste { valid: ValidExpr },
    /// 可以如同有敏捷一般攻击
    AttackAsIfHaste { valid: ValidExpr },
    /// 可以阻挡有暗影的生物
    BlockShadow { attacker: Option<ValidExpr>, blocker: Option<ValidExpr> },
    /// 可以如同任意颜色（`any_type`：任意类型）的法术力一般使用法术力：施放咒语（`spells`）、起动异能（`abilities`）
    /// `color`：只有某一色当别的颜色用（见 [`ColorConvert`]），这时 `any_type` 不看
    /// `gained_only`：只管它获得的异能（「获得……的异能，起动它们时……」）
    /// `gained_only`：只管这个来源给的异能；`via_permit`：只管靠这个来源给的许可施放的咒语（`Spell.MayPlaySource`）
    ManaConvert { player: Option<ValidExpr>, card: Option<ValidExpr>, spells: bool, abilities: bool, any_type: bool, color: Option<ColorConvert>, gained_only: bool, via_permit: bool },
    /// 搭乘、驭乘时这个生物的力量按别的算（`value`：如同力量大 n；为空＝按防御力）
    /// `station`：驻站时也这样算
    TapPowerValue { valid: ValidExpr, crew: bool, saddle: bool, value: Option<i32>, station: bool },
}

/// 「不能起动」只管哪一类起动式异能（`ValidSA$ Activated.Loyalty` 之类）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum ActKind {
    /// 忠诚异能
    Loyalty,
    /// 忠诚异能以外的（法术力异能另由 `mana` 管）
    NotLoyalty,
    /// 费用里有 {T} 的（连法术力异能）
    TapCost,
    Cycling,
    /// 强化异能
    PowerUp,
    /// 非地来源的（地的法术力异能照常）
    NonLand,
}

/// `CantBeActivated` 的 ValidSA：(是否连法术力异能也管, 只管哪一类)。
pub fn cant_activate_kind(sa: Option<&str>) -> Result<(bool, Option<ActKind>), Unsupported> {
    Ok(match sa {
        None | Some("Activated") => (true, None),
        Some("Activated.!ManaAbility") => (false, None),
        Some("Activated.Loyalty") => (false, Some(ActKind::Loyalty)),
        Some("Activated.!ManaAbility+!Loyalty") => (false, Some(ActKind::NotLoyalty)),
        Some("Activated.hasTapCost") => (true, Some(ActKind::TapCost)),
        Some("Activated.Cycling") => (false, Some(ActKind::Cycling)),
        Some("Activated.PowerUp") => (false, Some(ActKind::PowerUp)),
        // 「只能起动地的法术力异能」：产的法术力只在这段时间能用（crate::casting::mana_produce 记在池里）
        Some("Activated.nonLand,Activated.ManaAbilityCantPaidFor") => (true, Some(ActKind::NonLand)),
        Some(x) => return Err(bad(format!("CantBeActivated 的 ValidSA {x}"))),
    })
}

/// 最先看的几种写法（早于 tailstatic 的预处理）：起动式异能的闪现。
pub fn compile_early(p: &mut Params, svars: &BTreeMap<String, String>) -> Result<Option<Vec<StaticAbility>>, Unsupported> {
    // 给自己的、又写明在哪个区受影响（「你可以从你的坟场施放此牌」）：异能就在那个区起作用（113.6b）
    if p.peek("Mode") == Some("Continuous") && p.peek("EffectZone").is_none() && p.peek("Affected") == Some("Card.Self") && matches!(p.peek("AffectedZone"), Some("Graveyard" | "Exile")) {
        let z = p.peek("AffectedZone").unwrap_or_default().to_string();
        p.map_insert("EffectZone", &z);
    }
    // 「付 {0} 而不付每回合第一次装备／循环／充能的费用」：脚本数的是「之前起动过几次」（`LT1`、`EQ0`＝这是第一次）；
    // 我们算起动费用时把正在起动的这一次也数进去（crate::count::history 的 Cnt::Activated），第一次时是 1，改成 `LE1`
    if p.peek("Mode") == Some("AlternativeCost")
        && p.peek("ValidSA").is_some_and(|v| v.starts_with("Activated"))
        && p.peek("CheckSVar").is_some_and(|v| svars.get(v).is_some_and(|s| s.starts_with("Count$ThisTurnActivated_")))
        && matches!(p.peek("SVarCompare"), Some("LT1" | "EQ0"))
    {
        p.take("SVarCompare");
        p.map_insert("SVarCompare", "LE1");
    }
    // 好几个出现条件（「只要轮到你而且你操控军队」）：先全取走并起来，再编剩下的
    let conds = ["Condition", "IsPresent", "IsPresent2", "CheckSVar", "CheckSecondSVar"].iter().filter(|k| p.peek(k).is_some()).count();
    if conds >= 2 && p.peek("MayPlay").is_none() {
        let cond = crate::card::keyword::additions::take_trigger_condition(p, svars)?;
        let line = p.to_line();
        *p = Params::parse("")?;
        let mut out = StaticAbility::compile(&line, svars)?;
        for s in &mut out {
            // 包在别的区起作用的外壳里的，条件跟着里面那条走
            let target = match &mut s.def {
                StaticDef::Stx(b) => match &mut **b {
                    StxStatic::FromGraveyard(i) | StxStatic::OnStack(i) | StxStatic::FromCommand(i) | StxStatic::InZones { inner: i, .. } => &mut i.condition,
                    _ => &mut s.condition,
                },
                _ => &mut s.condition,
            };
            *target = match (cond.clone(), target.take()) {
                (Some(a), Some(b)) => Some(crate::card::ability::Condition::All(vec![a, b])),
                (a, b) => a.or(b),
            };
        }
        return Ok(Some(out));
    }
    if p.peek("Mode") != Some("CastWithFlash") || !p.peek("ValidSA").is_some_and(|v| v.starts_with("Activated")) {
        return Ok(None);
    }
    p.take("Mode");
    let equip = match p.take("ValidSA").as_deref() {
        Some("Activated.Loyalty") => false,
        Some("Activated.Equip") => true,
        x => return Err(bad(format!("静态能力 CastWithFlash 的参数 ValidSA {x:?}"))),
    };
    let anywhere = match p.take("EffectZone").as_deref() {
        None | Some("Battlefield") => false,
        Some(z) => return Err(bad(format!("静态能力在 {z} 起作用"))),
    };
    let condition = crate::card::keyword::additions::take_trigger_condition(p, svars)?;
    let valid = p.take("ValidCard").map(|v| ValidExpr::parse(&v)).transpose()?;
    let caster = p.take("Caster").map(|v| ValidExpr::parse(&v)).transpose()?;
    let rest = std::mem::replace(p, Params::parse("")?);
    rest.finish("静态能力 CastWithFlash")?;
    Ok(Some(vec![StaticAbility { def: StaticDef::Stx(Box::new(StxStatic::AbilityFlash { valid, equip, caster })), condition, anywhere }]))
}

/// 作用于别的区、在别的区起作用的几种写法。`modes` 已取走；不是这些返回 None。
pub fn compile_zone(p: &mut Params, svars: &BTreeMap<String, String>, modes: &str) -> Result<Option<Vec<StaticAbility>>, Unsupported> {
    // 「只要你牌库顶的牌是……」：改写成出现条件
    if p.peek("TopCardOfLibraryIs").is_some() && p.peek("IsPresent").is_none() && p.peek("CheckSVar").is_none() && p.peek("Condition").is_none() {
        let v = p.take("TopCardOfLibraryIs").unwrap_or_default();
        let alts: Vec<String> = v.split(',').map(|a| if a.contains('.') { format!("{}+TopLibrary+YouCtrl", a.trim()) } else { format!("{}.TopLibrary+YouCtrl", a.trim()) }).collect();
        *p = Params::parse(&format!("{} | IsPresent$ {} | PresentZone$ Library", p.to_line(), alts.join(",")))?;
    }
    // 「只要它不在战场上，它是……」：特征定义，战场以外的各区都算（牌一进这些区就定下）
    if modes == "Continuous" && p.peek("ExcludeZone") == Some("Battlefield") && p.peek("Affected") == Some("Card.Self") && p.peek("CharacteristicDefining") == Some("True") {
        p.take("ExcludeZone");
        let line = format!("Mode$ Continuous | {}", p.to_line());
        *p = Params::parse("")?;
        let inner = StaticAbility::compile(&line, svars)?;
        let mut out = Vec::new();
        for s in inner {
            let StaticDef::Continuous { mods, cda: true, .. } = s.def else { return Err(bad("ExcludeZone 不是特征定义")) };
            if s.condition.is_some() {
                return Err(bad("ExcludeZone 带条件"));
            }
            out.push(StaticAbility { def: StaticDef::Stx(Box::new(StxStatic::OffBattlefieldSelf { mods })), condition: None, anywhere: true });
        }
        return Ok(Some(out));
    }
    // 「它有你坟场顶那张生物牌的全部文字」
    if modes == "Continuous" && p.peek("GainTextOf").is_some() {
        let v = p.take("GainTextOf").unwrap_or_default();
        let valid = match v.strip_prefix("TopOfGraveyard.") {
            Some(t) => ValidExpr::parse(t)?,
            None => return Err(bad(format!("GainTextOf {v}"))),
        };
        if p.take("AffectedDefined").as_deref() != Some("Self") {
            return Err(bad("GainTextOf 不是给自己的"));
        }
        match p.take("EffectZone").as_deref() {
            None | Some("Battlefield") => {}
            Some(z) => return Err(bad(format!("GainTextOf 在 {z} 起作用"))),
        }
        let mut extra = Vec::new();
        for n in p.take("GainTextAbilities").unwrap_or_default().split('&').map(str::trim).filter(|n| !n.is_empty()) {
            let body = svars.get(n).ok_or_else(|| bad(format!("找不到 {n}")))?;
            match crate::card::activated::compile_ability_line(body, svars)? {
                crate::card::activated::AbilityLine::Activated(a) => extra.push(a),
                crate::card::activated::AbilityLine::Mana(_) => return Err(bad("GainTextAbilities 是法术力异能")),
            }
        }
        let condition = crate::card::keyword::additions::take_trigger_condition(p, svars)?;
        let rest = std::mem::replace(p, Params::parse("")?);
        rest.finish("静态能力 GainTextOf")?;
        return Ok(Some(vec![StaticAbility { def: StaticDef::Stx(Box::new(StxStatic::GainTextOfTop { valid, extra })), condition, anywhere: false }]));
    }
    // 「咒语与永久物文字里的颜色词都换成选定的颜色」：第 3 层的文字改变（crate::effects::text_change）
    if modes == "Continuous" && p.peek("ChangeColorWordsTo").is_some() {
        if p.take("ChangeColorWordsTo").as_deref() != Some("ChosenColor") {
            return Err(bad("ChangeColorWordsTo 只认 ChosenColor"));
        }
        match p.take("AffectedZone").as_deref() {
            None | Some("Stack,Battlefield") | Some("Battlefield,Stack") => {}
            Some(z) => return Err(bad(format!("ChangeColorWordsTo 作用于 {z}"))),
        }
        let affected = ValidExpr::parse(&p.take("Affected").ok_or_else(|| bad("ChangeColorWordsTo 缺 Affected"))?)?;
        let condition = crate::card::keyword::additions::take_trigger_condition(p, svars)?;
        let rest = std::mem::replace(p, Params::parse("")?);
        rest.finish("静态能力 ChangeColorWordsTo")?;
        return Ok(Some(vec![StaticAbility { def: StaticDef::Stx(Box::new(StxStatic::ColorWordsToChosen { affected })), condition, anywhere: false }]));
    }
    // 「从你手上谋划牌少付 {2}」：谋划的牌在手上
    if matches!(modes, "ReduceCost" | "RaiseCost") && p.peek("ValidSpell") == Some("Static.Plotting") && p.peek("AffectedZone") == Some("Hand") {
        p.take("AffectedZone");
        let v = p.take("ValidCard").unwrap_or_else(|| "Card".into());
        let alts: Vec<String> = v.split(',').map(|a| if a.contains('.') { format!("{}+inZoneHand", a.trim()) } else { format!("{}.inZoneHand", a.trim()) }).collect();
        *p = Params::parse(&format!("{} | ValidCard$ {}", p.to_line(), alts.join(",")))?;
        return Ok(None);
    }
    // 当任意颜色用法术力：作用于放逐区里的那张牌，就是施放它时（牌的筛选已经写明）
    if modes == "ManaConvert" && p.peek("AffectedZone") == Some("Exile") {
        p.take("AffectedZone");
        return Ok(None);
    }
    // 「战场上的地与坟场里的地牌不能成为目标」：区并进目标筛选
    if modes == "CantTarget" && p.peek("AffectedZone") == Some("Battlefield,Graveyard") && p.peek("ValidTarget").is_some() {
        p.take("AffectedZone");
        let v = p.take("ValidTarget").unwrap_or_default();
        let mut alts = Vec::new();
        for a in v.split(',').map(str::trim) {
            for z in ["Battlefield", "Graveyard"] {
                alts.push(if a.contains('.') { format!("{a}+inZone{z}") } else { format!("{a}.inZone{z}") });
            }
        }
        *p = Params::parse(&format!("{} | ValidTarget$ {}", p.to_line(), alts.join(",")))?;
        return Ok(None);
    }
    // 起动式异能不能起动、闪现：AffectedZone 是那些牌所在的区，并进牌的筛选（闪现本来就不看区）
    if modes == "CantBeActivated" && matches!(p.peek("AffectedZone"), Some("Graveyard" | "Hand" | "Exile")) {
        let z = p.take("AffectedZone").unwrap_or_default();
        let v = p.take("ValidCard").unwrap_or_else(|| "Card".into());
        let alts: Vec<String> = v.split(',').map(|a| if a.contains('.') { format!("{}+inZone{z}", a.trim()) } else { format!("{}.inZone{z}", a.trim()) }).collect();
        *p = Params::parse(&format!("{} | ValidCard$ {}", p.to_line(), alts.join(",")))?;
        return Ok(None);
    }
    if modes == "CastWithFlash" && p.peek("AffectedZone") == Some("Exile,Graveyard,Hand,Library,Command") {
        p.take("AffectedZone");
        return Ok(None);
    }
    // 「牌库顶的牌有谋划，费用＝它的法术力费用」「你可以谋划牌库顶的非地牌」（Fblthp）
    if (modes == "Continuous" && p.peek("AffectedZone") == Some("Library") && p.peek("AddKeyword") == Some("Plot:CardManaCost")) || modes == "PlotZone" {
        let def = if modes == "PlotZone" {
            StxStatic::PlotFromLibrary { valid: ValidExpr::parse(&p.take("ValidCard").ok_or_else(|| bad("PlotZone 缺 ValidCard"))?)? }
        } else {
            p.take("AffectedZone");
            p.take("AddKeyword");
            StxStatic::LibraryPlot { valid: ValidExpr::parse(&p.take("Affected").ok_or_else(|| bad("牌库里的谋划缺 Affected"))?)? }
        };
        let condition = crate::card::keyword::additions::take_trigger_condition(p, svars)?;
        let rest = std::mem::replace(p, Params::parse("")?);
        rest.finish(&format!("静态能力 {modes}"))?;
        return Ok(Some(vec![StaticAbility { def: StaticDef::Stx(Box::new(def)), condition, anywhere: false }]));
    }
    // 看牌库顶与战场上面朝下的牌（Lens of Clarity）：拆成两条
    if modes == "Continuous" && p.peek("MayLookAt").is_some() && p.peek("AffectedZone") == Some("Library,Battlefield") {
        p.take("AffectedZone");
        let line = p.to_line();
        *p = Params::parse("")?;
        let mut out = StaticAbility::compile(&format!("Mode$ Continuous | {line} | AffectedZone$ Library"), svars)?;
        out.extend(StaticAbility::compile(&format!("Mode$ Continuous | {line} | AffectedZone$ Battlefield"), svars)?);
        return Ok(Some(out));
    }
    // 「坟场里的牌不能成为目标」：改写成目标筛选
    if modes == "CantTarget" && p.peek("AffectedZone") == Some("Graveyard") && p.peek("ValidTarget").is_none() {
        p.take("AffectedZone");
        *p = Params::parse(&format!("{} | ValidTarget$ Card.inZoneGraveyard", p.to_line()))?;
        return Ok(None);
    }
    if modes == "Continuous" && p.peek("MayLookAt").is_some() && p.peek("MayPlay").is_none() && matches!(p.peek("AffectedZone"), None | Some("Battlefield" | "Hand" | "Exile")) {
        let zone = match p.take("AffectedZone").as_deref() {
            None | Some("Battlefield") => Zone::Battlefield,
            Some("Hand") => Zone::Hand,
            Some("Exile") => Zone::Exile,
            Some(z) => return Err(bad(format!("静态能力作用于 {z}"))),
        };
        // 手里的也可以只公开其中几张（「那张牌亮着留在手里」）：知识模型逐张查（crate::knowledge）
        let affected = p.take("Affected").unwrap_or_else(|| "Card".into());
        let cards = ValidExpr::parse(&affected)?;
        let viewers = ValidExpr::parse(&p.take("MayLookAt").unwrap_or_default())?;
        if !viewers.is_players_only() {
            return Err(bad("MayLookAt 的牌手"));
        }
        let anywhere = match p.take("EffectZone").as_deref() {
            None | Some("Battlefield") => false,
            Some(z) => return Err(bad(format!("静态能力在 {z} 起作用"))),
        };
        let condition = crate::card::keyword::additions::take_trigger_condition(p, svars)?;
        let rest = std::mem::replace(p, Params::parse("")?);
        rest.finish("静态能力 MayLookAt")?;
        return Ok(Some(vec![StaticAbility { def: StaticDef::Stx(Box::new(StxStatic::LookAt { zone, cards, viewers })), condition, anywhere }]));
    }
    // 作用于好几个区（或战场以外的区）的持续效果：战场上的照常进层系统，别的区的另算（crate::statics）
    let zone_word = p.peek("AffectedZone").unwrap_or("").to_string();
    let single_tail = matches!(zone_word.as_str(), "Graveyard" | "Hand" | "Exile") && p.peek("AddKeyword").is_some();
    if modes == "Continuous" && !zone_word.is_empty() && zone_word != "Battlefield" && zone_word != "Stack" && zone_word != "Library" && !single_tail && p.peek("MayPlay").is_none() && p.peek("MayLookAt").is_none() && p.peek("EffectZone").is_none() {
        p.take("AffectedZone");
        let zones: Vec<Zone> = if zone_word == "All" {
            vec![Zone::Battlefield, Zone::Hand, Zone::Graveyard, Zone::Library, Zone::Exile, Zone::Stack, Zone::Command]
        } else {
            crate::card::ability::parse_zones_opt(Some(zone_word.clone()))?.unwrap_or_default()
        };
        let line = format!("Mode$ Continuous | {}", p.to_line());
        *p = Params::parse("")?;
        let inner = StaticAbility::compile(&line, svars)?;
        let mut out = Vec::new();
        for s in inner {
            if !matches!(s.def, StaticDef::Continuous { cda: false, .. }) {
                return Err(bad(format!("静态能力作用于 {zone_word}")));
            }
            if zones.contains(&Zone::Battlefield) {
                out.push(s.clone());
            }
            let off: Vec<Zone> = zones.iter().copied().filter(|z| *z != Zone::Battlefield).collect();
            out.push(StaticAbility { def: StaticDef::Stx(Box::new(StxStatic::InZones { zones: off, inner: Box::new(s.clone()) })), condition: None, anywhere: false });
        }
        return Ok(Some(out));
    }
    if modes == "Continuous" && p.peek("LethalDamageByPower").is_some() {
        p.take("LethalDamageByPower");
        let valid = ValidExpr::parse(&p.take("Affected").ok_or_else(|| bad("LethalDamageByPower 缺 Affected"))?)?;
        let condition = crate::card::keyword::additions::take_trigger_condition(p, svars)?;
        let rest = std::mem::replace(p, Params::parse("")?);
        rest.finish("静态能力 LethalDamageByPower")?;
        return Ok(Some(vec![StaticAbility { def: StaticDef::Stx(Box::new(StxStatic::LethalByPower { valid })), condition, anywhere: false }]));
    }
    // 「不能从某区下地」：来源区并进牌的筛选
    if modes == "CantPlayLand" && p.peek("Origin").is_some() {
        let z = p.take("Origin").unwrap_or_default();
        if z.contains(',') {
            return Err(bad(format!("CantPlayLand 的 Origin {z}")));
        }
        let v = p.take("ValidCard").unwrap_or_else(|| "Card".into());
        let alts: Vec<String> = v.split(',').map(|a| if a.contains('.') { format!("{}+inZone{z}", a.trim()) } else { format!("{}.inZone{z}", a.trim()) }).collect();
        *p = Params::parse(&format!("{} | ValidCard$ {}", p.to_line(), alts.join(",")))?;
        return Ok(None);
    }
    // 加减费写成 Affected$ 的就是 ValidCard$
    if matches!(modes, "ReduceCost" | "RaiseCost") && p.peek("ValidCard").is_none() && p.peek("Affected").is_some() {
        let v = p.take("Affected").unwrap_or_default();
        *p = Params::parse(&format!("{} | ValidCard$ {v}", p.to_line()))?;
    }
    // 加减费的 AffectedZone 是从哪个区施放：并进咒语筛选
    if matches!(modes, "ReduceCost" | "RaiseCost") && matches!(p.peek("AffectedZone"), Some("Exile" | "Graveyard" | "Hand" | "Library")) && p.peek("ValidSpell").is_none() {
        let z = p.take("AffectedZone").unwrap_or_default();
        let v = p.take("ValidCard").unwrap_or_else(|| "Card".into());
        let alts: Vec<String> = v.split(',').map(|a| if a.contains('.') { format!("{}+inZone{z}", a.trim()) } else { format!("{}.inZone{z}", a.trim()) }).collect();
        *p = Params::parse(&format!("{} | ValidCard$ {}", p.to_line(), alts.join(",")))?;
        return Ok(None);
    }
    // 「只要这张牌在坟场里，它有……」：坟场里的牌给自己的
    if modes == "Continuous" && p.peek("EffectZone") == Some("Graveyard") && p.peek("AffectedZone") == Some("Graveyard") && p.peek("Affected") == Some("Card.Self") && p.peek("MayPlay").is_none() {
        p.take("EffectZone");
        p.take("AffectedZone");
        let line = format!("Mode$ Continuous | {}", p.to_line());
        *p = Params::parse("")?;
        let inner = StaticAbility::compile(&line, svars)?;
        if inner.iter().any(|s| !matches!(s.def, StaticDef::Continuous { cda: false, .. })) {
            return Err(bad("静态能力在 Graveyard 起作用"));
        }
        return Ok(Some(inner.into_iter().map(|s| StaticAbility { def: StaticDef::Stx(Box::new(StxStatic::FromGraveyard(Box::new(s)))), condition: None, anywhere: true }).collect()));
    }
    // 威权（Eminence）：在战场上或命令区里都起作用；只写 Command 的（DIY 指挥官「只要它在命令区」）只在命令区起作用。
    // 先锋化身、阴谋、时空这些整张牌待在命令区的，编译前已去掉 EffectZone$ Command（card/mod.rs），不走这里
    let command_zone = match p.peek("EffectZone") {
        Some("Battlefield,Command" | "Command,Battlefield") => Some(true),
        Some("Command") => Some(false),
        _ => None,
    };
    if let Some(also_battlefield) = command_zone {
        let word = p.take("EffectZone").unwrap_or_default();
        let line = format!("Mode$ {modes} | {}", p.to_line());
        *p = Params::parse("")?;
        let inner = StaticAbility::compile(&line, svars)?;
        // 命令区里的持续效果进层系统改牌（crate::statics::layers 读 stx_stack_statics）；给牌手的（手牌上限、牌手获得关键字）
        // 和「所结附的」不经过那里，判不支持，不带着不生效的异能上桌
        let reaches = |s: &StaticAbility| match &s.def {
            StaticDef::Continuous { affected, .. } => affected.defined.is_none() && affected.valid.as_ref().is_some_and(|v| !v.allows_players()),
            _ => true,
        };
        if !inner.iter().all(reaches) {
            return Err(bad(format!("给牌手的静态能力在 {word} 起作用")));
        }
        let mut out = if also_battlefield { inner.clone() } else { Vec::new() };
        out.extend(inner.into_iter().map(|s| StaticAbility { def: StaticDef::Stx(Box::new(StxStatic::FromCommand(Box::new(s)))), condition: None, anywhere: true }));
        return Ok(Some(out));
    }
    // 加减费写 EffectZone$ Stack：以它为目标的咒语（Kaervek's Torch）在它在堆叠上时算；改自己费用的就是在任何区
    if p.peek("EffectZone") == Some("Stack") && matches!(modes, "ReduceCost" | "RaiseCost") && p.peek("ValidTarget").is_none() {
        p.take("EffectZone");
        *p = Params::parse(&format!("{} | EffectZone$ All", p.to_line()))?;
        return Ok(None);
    }
    // 作为咒语在堆叠上时起作用的（「这个咒语造成的伤害不能被防止」）
    if p.peek("EffectZone") == Some("Stack") && (!matches!(modes, "CantTarget" | "ReduceCost" | "RaiseCost") || modes == "CantTarget" && p.peek("ValidSource") == Some("Spell.Self") || p.peek("ValidTarget") == Some("Spell.Self")) {
        p.take("EffectZone");
        let line = format!("Mode$ {modes} | {}", p.to_line());
        *p = Params::parse("")?;
        let inner = StaticAbility::compile(&line, svars)?;
        // 持续效果由层系统另收堆叠上的来源（statics/layers.rs）；特征定义不在这里
        if inner.iter().any(|s| matches!(s.def, StaticDef::Continuous { cda: true, .. })) {
            return Err(bad("静态能力在 Stack 起作用"));
        }
        return Ok(Some(inner.into_iter().map(|s| StaticAbility { def: StaticDef::Stx(Box::new(StxStatic::OnStack(Box::new(s)))), condition: None, anywhere: true }).collect()));
    }
    // 「只要这张牌在你的坟场里，你操控的生物有……」
    if modes == "Continuous" && p.peek("EffectZone") == Some("Graveyard") && p.peek("AffectedZone").is_none() && p.peek("MayPlay").is_none() {
        p.take("EffectZone");
        let line = format!("Mode$ Continuous | {}", p.to_line());
        *p = Params::parse("")?;
        let inner = StaticAbility::compile(&line, svars)?;
        if inner.iter().any(|s| !matches!(s.def, StaticDef::Continuous { .. })) {
            return Err(bad("静态能力在 Graveyard 起作用"));
        }
        return Ok(Some(inner.into_iter().map(|s| StaticAbility { def: StaticDef::Stx(Box::new(StxStatic::FromGraveyard(Box::new(s)))), condition: None, anywhere: true }).collect()));
    }
    Ok(None)
}

/// 「能多起动几次」管的是哪一类异能。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum ActWay {
    Boast,
    Exhaust,
    PowerUp,
}

/// 「法术力值大于……」的上限。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum MvCap {
    /// 施放者开始过的回合数
    Turns,
    /// 施放者操控的这类永久物数
    Count(ValidExpr),
}

/// `IgnoreEffectCost$`：「……的牌手可以付某费用，本回合不受这个效果影响」。做成来源自己身上的一条特殊动作（116.2c 一类），
/// 起动的牌手记进忽略名单（crate::statics）。`enchanted`：只有被结附生物的操控者能付；
/// `players`：只有受影响的那些牌手能付（`Affected$ Player.…`，「那位牌手可以……」）。
pub fn ignore_effect_grant(cost: &str, enchanted: bool, players: Option<ValidExpr>) -> Result<StaticAbility, Unsupported> {
    use crate::card::activated::limits::{ActRestrict, ActivatorRule};
    let rule = match (enchanted, players) {
        (true, _) => ActivatorRule::EnchantedController,
        (false, Some(v)) => ActivatorRule::Matching(v),
        (false, None) => ActivatorRule::AnyPlayer,
    };
    let ability = crate::card::ability::Ability {
        slots: vec![],
        nodes: vec![crate::card::ability::Node { effect: crate::card::Effect::Stx(Box::new(crate::card::effects::zone_grant::StxEffect::IgnoreStatic)), condition: None, optional: false }],
        modes: None,
    };
    let ability = crate::card::activated::limits::attach(ability, Some(ActRestrict { activator: Some(rule), ..ActRestrict::default() }));
    let act = crate::card::Activated { cost: Cost::parse(cost)?, ability, sorcery_speed: false, zone: Zone::Battlefield, once_per_turn: false };
    let affected = crate::card::statics::Affected { defined: Some(crate::card::Defined::Itself), valid: None };
    Ok(StaticAbility { def: StaticDef::Continuous { affected, mods: vec![Mod::Grant(Box::new(crate::card::activated::Granted::Activated(act)))], cda: false }, condition: None, anywhere: false })
}

/// 不能被某类原因做的事。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum ByCause {
    Sacrifice,
    Exile,
    Discard,
}

/// 原因：谁的什么咒语或异能。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum CauseKind {
    /// 对手操控的咒语或异能
    OppSpellAbility,
    /// 你操控的触发式异能
    YourTriggered,
}

fn cause_kind(p: &mut Params) -> Result<Option<CauseKind>, Unsupported> {
    let kind = match p.peek("ValidCause") {
        Some("SpellAbility.OppCtrl") => CauseKind::OppSpellAbility,
        Some("Triggered.YouCtrl") => CauseKind::YourTriggered,
        _ => return Ok(None),
    };
    if p.peek("ForCost") != Some("False") {
        return Ok(None);
    }
    p.take("ValidCause");
    p.take("ForCost");
    Ok(Some(kind))
}

/// 替别人宣告进攻、阻挡的是谁。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum Decider {
    /// 这条静态能力的操控者
    You,
    /// 进攻牌手
    AttackingPlayer,
}

/// 持续效果里牌手层面的这一块（替别人宣告战斗、投票）：另成一条静态能力。
pub fn take_player_continuous(p: &mut Params, affected: &crate::card::statics::Affected) -> Result<Vec<StaticDef>, Unsupported> {
    let mut out = Vec::new();
    let players = || affected.valid.clone().filter(|v| v.is_players_only() && affected.defined.is_none()).ok_or_else(|| bad("牌手层面的持续效果没有牌手"));
    let decider = |v: Option<String>| -> Result<Option<Decider>, Unsupported> {
        Ok(match v.as_deref() {
            None => None,
            Some("You") => Some(Decider::You),
            Some("AttackingPlayer") => Some(Decider::AttackingPlayer),
            Some(x) => return Err(bad(format!("宣告战斗的牌手 {x}"))),
        })
    };
    let attack = decider(p.take("DeclaresAttackers"))?;
    let block = decider(p.take("DeclaresBlockers"))?;
    if attack.is_some() || block.is_some() {
        out.push(StaticDef::Stx(Box::new(StxStatic::Declares { players: players()?, attack, block })));
    }
    let num = |p: &mut Params, k: &str| -> Result<u32, Unsupported> { p.take(k).map_or(Ok(0), |v| v.trim().parse().map_err(|_| bad(format!("{k} {v}")))) };
    let extra = num(p, "AdditionalVote")?;
    let optional = num(p, "AdditionalOptionalVote")?;
    let control = p.flag("ControlVote");
    if extra > 0 || optional > 0 || control {
        out.push(StaticDef::Stx(Box::new(StxStatic::VoteMod { player: players()?, extra, optional, control })));
    }
    match p.take("ControlOpponentsSearchingLibrary").as_deref() {
        None => {}
        Some("You") => out.push(StaticDef::Stx(Box::new(StxStatic::ControlSearch { players: players()? }))),
        Some(x) => return Err(bad(format!("ControlOpponentsSearchingLibrary {x}"))),
    }
    let villainous = num(p, "AdditionalVillainousChoice")?;
    if villainous > 0 {
        out.push(StaticDef::Stx(Box::new(StxStatic::VillainousExtra { player: players()?, extra: villainous })));
    }
    Ok(out)
}

/// 多触发一次的是哪类触发。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum TrigKind {
    Any,
    Attacks,
    LifeGained,
    Drawn,
    /// 造成伤害（`target`、`combat` 另看）
    Damage,
    /// 进入地城房间（房间异能）
    RoomEntered,
    /// 施放或复制咒语
    SpellCast,
    /// 永久物翻成正面
    TurnFaceUp,
    /// 成为咒语或异能的目标（`ValidTarget$` 筛成为目标的那个）
    BecomesTarget,
}

/// 这一块长尾的静态能力模式；不是这些返回 None。`card_valid` 是已经取走的 ValidCard$。
pub fn compile_mode(mode: &str, p: &mut Params, _svars: &BTreeMap<String, String>, card_valid: Option<ValidExpr>) -> Result<Option<StaticDef>, Unsupported> {
    let take_v = |p: &mut Params, k: &str| p.take(k).map(|v| ValidExpr::parse(&v)).transpose();
    let num = |p: &mut Params, k: &str| -> Result<u32, Unsupported> {
        let v = p.take(k).ok_or_else(|| bad(format!("静态能力 {mode} 缺 {k}")))?;
        v.trim().parse().map_err(|_| bad(format!("{k} {v}")))
    };
    let s = match mode {
        "MustBlock" => StxStatic::MustBlock { valid: take_v(p, "ValidCreature")?.or(card_valid).ok_or_else(|| bad("MustBlock 缺 ValidCreature"))? },
        "AssignCombatDamageAsUnblocked" => {
            // 「你可以」：已知简化，总是按没被阻挡分配
            p.take("Optional");
            StxStatic::DamageAsUnblocked { valid: card_valid.ok_or_else(|| bad("AssignCombatDamageAsUnblocked 缺 ValidCard"))? }
        }
        "MustAttack" if p.peek("ValidPlayer") == Some("Opponent.NotedDefender") => {
            // 「攻击你为 Cogwork Tracker 记下的牌手」：轮抓时记下的（crate::deck_notes），没记过就没有这样的牌手
            let defender = ValidExpr::parse(&p.take("ValidPlayer").unwrap_or_default())?;
            let valid = take_v(p, "ValidCreature")?.ok_or_else(|| bad("MustAttack 缺 ValidCreature"))?;
            StxStatic::MustAttackDefender { valid, defender }
        }
        "MustAttack" => {
            let valid = take_v(p, "ValidCreature")?.ok_or_else(|| bad("MustAttack 缺 ValidCreature"))?;
            let d = p.take("MustAttack").unwrap_or_default();
            let expr = match d.trim() {
                "ChosenPlayer" => "Player.Chosen".to_string(),
                "You" => "Player.You".to_string(),
                "Remembered" | "RememberedPlayer" | "Player.IsRemembered" => "Player.IsRemembered".to_string(),
                "EnchantedController" => "Player.EnchantedController".to_string(),
                "Player" | "Player.Other" => d.trim().to_string(),
                // 效果的来源（「进攻基德翁」）
                "EffectSource" => "Card.EffectSource".to_string(),
                "Remembered.NonActive" => "Player.IsRemembered+NonActive".to_string(),
                // 「攻击它的拥有者」（魔王的 My Crushing Masterstroke）
                "CardOwner" => "Player.CardOwner".to_string(),
                x if x.starts_with("Opponent.") || x.starts_with("Player.") => x.to_string(),
                x => return Err(bad(format!("静态能力 MustAttack 的参数 MustAttack {x}"))),
            };
            StxStatic::MustAttackDefender { valid, defender: ValidExpr::parse(&expr)? }
        }
        "IgnoreLandWalk" => {
            let land = match p.take("ValidKeyword") {
                None => None,
                Some(k) => Some(k.strip_prefix("Landwalk:").ok_or_else(|| bad(format!("IgnoreLandWalk {k}")))?.to_string()),
            };
            StxStatic::IgnoreLandwalk { land, blocker: take_v(p, "ValidBlocker")? }
        }
        "IgnoreLegendRule" => StxStatic::IgnoreLegendRule { valid: card_valid },
        "CantPlayLand" => return Ok(Some(StaticDef::Tail(Box::new(crate::card::effects::misc::TailStatic::CantPlayLand { player: take_v(p, "Player")?, card: card_valid })))),
        "CantBeCopied" => StxStatic::CantBeCopied { valid: card_valid.ok_or_else(|| bad("CantBeCopied 缺 ValidCard"))? },
        "CantSacrifice" | "CantExile" | "CantDiscard" if p.peek("ValidCause").is_some() && p.peek("ForCost") == Some("False") => {
            let what = match mode {
                "CantSacrifice" => ByCause::Sacrifice,
                "CantExile" => ByCause::Exile,
                _ => ByCause::Discard,
            };
            let Some(cause) = cause_kind(p)? else { return Err(bad(format!("{mode} 的 ValidCause {:?}", p.peek("ValidCause")))) };
            let player = take_v(p, "ValidPlayer")?;
            if card_valid.is_none() && player.is_none() {
                return Err(bad(format!("{mode} 缺对象")));
            }
            StxStatic::CantByCause { what, card: card_valid, player, cause }
        }
        "CantBeSuspected" => StxStatic::CantBeSuspected { valid: card_valid.ok_or_else(|| bad("CantBeSuspected 缺 ValidCard"))? },
        "CantBecomeMonarch" => StxStatic::CantBecomeMonarch { player: take_v(p, "ValidPlayer")?.ok_or_else(|| bad("CantBecomeMonarch 缺 ValidPlayer"))? },
        "CantVenture" => {
            // `Opponent.VenturedThisTurn`：本回合进过地城的才不能再进
            let v = p.take("ValidPlayer").ok_or_else(|| bad("CantVenture 缺 ValidPlayer"))?;
            let (base, once) = match v.strip_suffix(".VenturedThisTurn").or_else(|| v.strip_suffix("+VenturedThisTurn")) {
                Some(b) => (b.to_string(), true),
                None => (v.clone(), false),
            };
            StxStatic::CantVenture { player: ValidExpr::parse(&base)?, once }
        }
        "CantChangeDayTime" => match p.take("NewTime").as_deref() {
            Some("Night") => StxStatic::CantBecomeTime { night: true },
            Some("Day") => StxStatic::CantBecomeTime { night: false },
            x => return Err(bad(format!("CantChangeDayTime 的 NewTime {x:?}"))),
        },
        "CantGainControl" => StxStatic::CantGainControl { valid: card_valid.ok_or_else(|| bad("CantGainControl 缺 ValidCard"))? },
        "CantBeCast" if p.peek("cmcGT").is_some() => {
            let cap = match p.take("cmcGT").unwrap_or_default().trim() {
                "Turns" => MvCap::Turns,
                t => MvCap::Count(ValidExpr::parse(t)?),
            };
            StxStatic::CantCastAbove { valid: card_valid.map_or_else(|| ValidExpr::parse("Card"), Ok)?, caster: take_v(p, "Caster")?, cap }
        }
        "WitherDamage" => StxStatic::WitherDamage,
        "ManaRestriction" => {
            let v = p.take("ValidSource").ok_or_else(|| bad("ManaRestriction 缺 ValidSource"))?;
            if p.flag("InvertValidSource") {
                // 「不是牌也不是徽记产的」：没有这样的来源，就是一点也不能用
                if v.trim() != "Card,Emblem" {
                    return Err(bad(format!("ManaRestriction 反选 {v}")));
                }
                StxStatic::SpendOnlyFrom { sources: None }
            } else {
                // `Land.Basic+inZoneBattlefield`：产法术力的来源本来就在战场上
                let v = v.replace("+inZoneBattlefield", "");
                StxStatic::SpendOnlyFrom { sources: Some(ValidExpr::parse(&v)?) }
            }
        }
        "CountersRemain" => StxStatic::CountersRemain { valid: card_valid.ok_or_else(|| bad("CountersRemain 缺 ValidCard"))? },
        "CanAdapt" => StxStatic::CanAdapt { valid: card_valid.ok_or_else(|| bad("CanAdapt 缺 ValidCard"))? },
        "CantBeBeamedUp" => StxStatic::CantBeBeamedUp { valid: card_valid.ok_or_else(|| bad("CantBeBeamedUp 缺 ValidCard"))? },
        "Activations" => {
            let way = match p.take("ValidSA").as_deref() {
                Some("Activated.Boast") => ActWay::Boast,
                Some("Activated.Exhaust") => ActWay::Exhaust,
                Some("Activated.PowerUp") => ActWay::PowerUp,
                x => return Err(bad(format!("Activations 的 ValidSA {x:?}"))),
            };
            let your_turn = match p.take("PlayerTurn").as_deref() {
                None => false,
                Some("You" | "True") => true,
                Some(x) => return Err(bad(format!("Activations 的 PlayerTurn {x}"))),
            };
            let limit = match p.take("MinLimit").as_deref().map(str::trim) {
                Some("-1") => None,
                Some(n) => Some(n.parse().map_err(|_| bad(format!("MinLimit {n}")))?),
                None => return Err(bad("Activations 缺 MinLimit")),
            };
            StxStatic::Activations { valid: card_valid, way, player: take_v(p, "ValidPlayer")?, your_turn, limit }
        }
        "InfectDamage" => StxStatic::InfectDamage { player: take_v(p, "ValidTarget")?.ok_or_else(|| bad("InfectDamage 缺 ValidTarget"))? },
        "MaxCounter" => StxStatic::MaxCounter {
            valid: card_valid.ok_or_else(|| bad("MaxCounter 缺 ValidCard"))?,
            kind: crate::card::CounterKind::parse(&p.take("CounterType").ok_or_else(|| bad("MaxCounter 缺 CounterType"))?),
            max: num(p, "MaxNum")? as i32,
        },
        "Devotion" => StxStatic::DevotionBonus { player: take_v(p, "ValidPlayer")?.ok_or_else(|| bad("Devotion 缺 ValidPlayer"))? },
        "FlipCoinDoubler" => StxStatic::FlipCoinTwice { player: take_v(p, "ValidPlayer")?.ok_or_else(|| bad("FlipCoinDoubler 缺 ValidPlayer"))? },
        "FlipCoinMod" if p.peek("Result") == Some("True") => {
            p.take("Result");
            StxStatic::FlipCoinWin { player: take_v(p, "ValidPlayer")?.ok_or_else(|| bad("FlipCoinMod 缺 ValidPlayer"))? }
        }
        "GainLifeRadiation" => StxStatic::GainLifeRadiation { player: take_v(p, "ValidPlayer")?.ok_or_else(|| bad("GainLifeRadiation 缺 ValidPlayer"))? },
        "IgnorePlaneswalkerZeroLoyaltyRule" => StxStatic::IgnoreZeroLoyalty { valid: take_v(p, "Affected")?.or(card_valid).ok_or_else(|| bad("IgnorePlaneswalkerZeroLoyaltyRule 缺 Affected"))? },
        "IgnoreShroud" => StxStatic::IgnoreShroud { entity: take_v(p, "ValidEntity")?.ok_or_else(|| bad("IgnoreShroud 缺 ValidEntity"))?, activator: take_v(p, "Activator")? },
        "ManaBurn" => StxStatic::ManaBurn,
        "SetCost" if p.peek("RaiseTo") == Some("True") && p.peek("Type") == Some("Spell") => {
            p.take("RaiseTo");
            p.take("Type");
            StxStatic::SetCostMin { valid: card_valid.map_or_else(|| ValidExpr::parse("Card"), Ok)?, min: num(p, "Amount")? }
        }
        "SurveilNum" => {
            // 「你可以多看两张」：多看总没坏处，照看
            p.take("Optional");
            StxStatic::SurveilExtra { player: take_v(p, "ValidPlayer")?.ok_or_else(|| bad("SurveilNum 缺 ValidPlayer"))?, extra: num(p, "Num")? }
        }
        "MustTarget" => {
            // `Spell.OppCtrl,Activated.OppCtrl`：对手施放的咒语、起动的异能
            let sa = p.take("ValidSA").unwrap_or_default();
            let (mut spells, mut abilities, mut who) = (false, false, None::<String>);
            for a in sa.split(',').map(str::trim) {
                let (head, rest) = a.split_once('.').unwrap_or((a, ""));
                match head {
                    "Spell" => spells = true,
                    "Activated" => abilities = true,
                    _ => return Err(bad(format!("MustTarget 的 ValidSA {sa}"))),
                }
                let w = match rest {
                    "OppCtrl" => "Opponent",
                    "YouCtrl" => "You",
                    "" => "Player",
                    _ => return Err(bad(format!("MustTarget 的 ValidSA {sa}"))),
                };
                if who.as_deref().is_some_and(|x| x != w) {
                    return Err(bad(format!("MustTarget 的 ValidSA {sa}")));
                }
                who = Some(w.to_string());
            }
            match p.take("ValidZone").as_deref() {
                None | Some("Battlefield") => {}
                Some(z) => return Err(bad(format!("MustTarget 的 ValidZone {z}"))),
            }
            let target = take_v(p, "ValidTarget")?.ok_or_else(|| bad("MustTarget 缺 ValidTarget"))?;
            StxStatic::MustTarget { player: ValidExpr::parse(who.as_deref().unwrap_or("Player"))?, spells, abilities, target }
        }
        "AttackRequirement" => StxStatic::AttackRequirement {
            trigger: card_valid.ok_or_else(|| bad("AttackRequirement 缺 ValidCard"))?,
            required: take_v(p, "ValidAttacker")?.ok_or_else(|| bad("AttackRequirement 缺 ValidAttacker"))?,
        },
        "PlayerMustAttack" => StxStatic::PlayerMustAttack { player: take_v(p, "ValidPlayer")?.ok_or_else(|| bad("PlayerMustAttack 缺 ValidPlayer"))?, defender: take_v(p, "MustAttack")? },
        "CanAttackDefender" if p.peek("ValidAttacked").is_some() => StxStatic::DefenderVs {
            valid: card_valid.ok_or_else(|| bad("CanAttackDefender 缺 ValidCard"))?,
            attacked: take_v(p, "ValidAttacked")?.expect("刚判过"),
        },
        "CantBlockBy" if p.peek("ValidBlockerRelative").is_some() && p.peek("ValidAttackerRelative").is_none() && p.peek("ValidBlocker").is_none() && p.peek("ValidDefender").is_none() => {
            let blocker = ValidExpr::parse(&p.take("ValidBlockerRelative").unwrap_or_default())?;
            StxStatic::CantBeBlockedRelative { attacker: take_v(p, "ValidAttacker")?.ok_or_else(|| bad("CantBlockBy 缺 ValidAttacker"))?, blocker }
        }
        "CantBlockBy" if p.peek("ValidAttackerRelative").is_some() => {
            // 右边的变量换成它的计数写法，按阻挡者算（`powerGEIronclawX` → `powerGECount$CardToughness`）
            let mut v = p.take("ValidAttackerRelative").unwrap_or_default();
            for (k, body) in _svars {
                if body.starts_with("Count$") && v.contains(k.as_str()) {
                    v = v.replace(k.as_str(), body);
                }
            }
            StxStatic::CantBlockRelative { blocker: take_v(p, "ValidBlocker")?.ok_or_else(|| bad("CantBlockBy 缺 ValidBlocker"))?, attacker: ValidExpr::parse(&v)? }
        }
        "CantTarget" if p.peek("SourceCanOnlyTarget").is_some() => StxStatic::CantTargetOnlyBy {
            valid: take_v(p, "ValidTarget")?.ok_or_else(|| bad("CantTarget 缺 ValidTarget"))?,
            subtype: p.take("SourceCanOnlyTarget").unwrap_or_default().trim().to_string(),
        },
        "BlockTapped" => StxStatic::BlockTapped { valid: card_valid.ok_or_else(|| bad("BlockTapped 缺 ValidCard"))? },
        "AttackVigilance" => StxStatic::AttackVigilance { valid: card_valid.ok_or_else(|| bad("AttackVigilance 缺 ValidCard"))? },
        "CanAttackIfHaste" if card_valid.is_none() && p.peek("ValidTarget").is_some() => StxStatic::AttackAsIfHasteVs { target: take_v(p, "ValidTarget")?.expect("刚判过") },
        "CantBlockBy" if p.peek("ValidDefender").is_some() && p.peek("ValidBlocker").is_none() => {
            let d = p.take("ValidDefender").unwrap_or_default();
            // 「防御牌手有辐射指示物」
            let d = match d.trim() {
                "Player.Condition Counters.RAD" => "Player.counters_GE1_RAD".to_string(),
                x => x.to_string(),
            };
            StxStatic::UnblockableVs { attacker: take_v(p, "ValidAttacker")?.ok_or_else(|| bad("CantBlockBy 缺 ValidAttacker"))?, defender: ValidExpr::parse(&d)? }
        }
        "CantAttack" if card_valid.is_none() && p.peek("DefenderNotNearestToYouInChosenDirection").is_some() => {
            p.take("DefenderNotNearestToYouInChosenDirection");
            StxStatic::AttackNearestInDirection
        }
        "AttackRestrict" => StxStatic::MaxAttackers { max: num(p, "MaxAttackers")?, defender: take_v(p, "ValidDefender")? },
        "BlockRestrict" => StxStatic::MaxBlockers { max: num(p, "MaxBlockers")?, defender: take_v(p, "ValidDefender")? },
        "Panharmonicon" => {
            let kind = match p.take("ValidMode").as_deref() {
                None => TrigKind::Any,
                Some("Attacks,AttackersDeclared,AttackersDeclaredOneTarget") => TrigKind::Attacks,
                Some("LifeGained") => TrigKind::LifeGained,
                Some("Drawn") => TrigKind::Drawn,
                Some("DamageDone,DamageDoneOnce,DamageDealtOnce,DamageAll" | "DamageDoneOnce,DamageDone") => TrigKind::Damage,
                Some("RoomEntered") => TrigKind::RoomEntered,
                Some("SpellCast,SpellCopy,SpellCastOrCopy") => TrigKind::SpellCast,
                Some("TurnFaceUp") => TrigKind::TurnFaceUp,
                Some("BecomesTarget,BecomesTargetOnce" | "BecomesTarget") => TrigKind::BecomesTarget,
                Some(m) => return Err(bad(format!("Panharmonicon 的 ValidMode {m}"))),
            };
            let card = card_valid.ok_or_else(|| bad("Panharmonicon 缺 ValidCard"))?;
            // 伤害的来源、翻面的那个永久物都当作「起因」
            let cause = match (take_v(p, "ValidCause")?, take_v(p, "ValidSource")?, take_v(p, "ValidTurned")?) {
                (Some(v), None, None) | (None, Some(v), None) | (None, None, Some(v)) => Some(v),
                (None, None, None) => None,
                _ => return Err(bad("Panharmonicon 的起因写了好几种")),
            };
            let player = match (take_v(p, "ValidPlayer")?, take_v(p, "ValidActivator")?) {
                (Some(_), Some(_)) => return Err(bad("Panharmonicon 的牌手写了两种")),
                (a, b) => a.or(b),
            };
            let target = take_v(p, "ValidTarget")?;
            let combat = p.take("CombatDamage").map(|v| v.eq_ignore_ascii_case("true"));
            let zones = crate::card::ability::parse_zones_opt(p.take("ValidZone"))?;
            StxStatic::TriggerTwice { card, kind, cause, player, target, combat, zones }
        }
        "CantBeCast" => {
            let steps = match p.take("Phases") {
                Some(s) => crate::card::activated::limits::parse_steps(&s)?,
                None => vec![],
            };
            let origin = crate::card::ability::parse_zones_opt(p.take("Origin"))?;
            let sorcery_only = p.flag("OnlySorcerySpeed");
            let valid = card_valid.map_or_else(|| ValidExpr::parse("Card"), Ok)?;
            StxStatic::CantCast { valid, caster: take_v(p, "Caster")?, steps, origin, sorcery_only }
        }
        "IgnoreHexproof" => StxStatic::IgnoreHexproof { entity: take_v(p, "ValidEntity")?.ok_or_else(|| bad("IgnoreHexproof 缺 ValidEntity"))?, activator: take_v(p, "Activator")? },
        "ActivateAbilityAsIfHaste" => StxStatic::AbilitiesAsIfHaste { valid: card_valid.ok_or_else(|| bad("ActivateAbilityAsIfHaste 缺 ValidCard"))? },
        "CanAttackIfHaste" if card_valid.is_some() => StxStatic::AttackAsIfHaste { valid: card_valid.expect("刚判过") },
        "ManaConvert" => {
            let color_of = |w: &str| crate::card::effects::flow::parse_color_word(w).ok();
            let (any_type, color) = match p.take("ManaConversion").as_deref() {
                Some("AnyType->AnyColor") => (false, None),
                // 「无色法术力可以当任意颜色用」：有色要求都可以改用无色付
                Some("C->AnyColor") => (false, Some(ColorConvert { from: crate::mana::Color::W, to: None, only: false, colorless: true })),
                Some("AnyType->AnyType") => (true, None),
                // 「白色法术力可以当任意颜色用」「……当红色用」「其余的只能当无色用」
                Some(x) => {
                    let (rule, only) = match x.strip_suffix(" nonWhite<-C") {
                        Some(r) if r.starts_with("White->") => (r, true),
                        Some(_) => return Err(bad(format!("ManaConvert 的 ManaConversion {x}"))),
                        None => (x, false),
                    };
                    let (from, to) = rule.split_once("->").ok_or_else(|| bad(format!("ManaConvert 的 ManaConversion {x}")))?;
                    let from = color_of(from).ok_or_else(|| bad(format!("ManaConvert 的 ManaConversion {x}")))?;
                    let to = match to {
                        "AnyColor" => None,
                        c => Some(color_of(c).ok_or_else(|| bad(format!("ManaConvert 的 ManaConversion {x}")))?),
                    };
                    (false, Some(ColorConvert { from, to, only, colorless: false }))
                }
                None => return Err(bad("ManaConvert 缺 ManaConversion")),
            };
            let valid_sa = p.take("ValidSA");
            let via_permit = valid_sa.as_deref() == Some("Spell.MayPlaySource");
            let (spells, abilities) = match valid_sa.as_deref() {
                None => (true, true),
                Some("Spell") => (true, false),
                Some("Activated") => (false, true),
                Some("Spell,Activated") => (true, true),
                Some("Spell.MayPlaySource") => (true, false),
                Some(x) => return Err(bad(format!("ManaConvert 的 ValidSA {x}"))),
            };
            p.take("Optional");
            StxStatic::ManaConvert { player: take_v(p, "ValidPlayer")?, card: card_valid, spells, abilities, any_type, color, gained_only: false, via_permit }
        }
        "TapPowerValue" => {
            let sa = p.take("ValidSA").unwrap_or_default();
            let mut crew = false;
            let mut saddle = false;
            let mut station = false;
            for a in sa.split(',').map(str::trim) {
                match a {
                    x if x.contains("Crew") => crew = true,
                    x if x.contains("Saddle") => saddle = true,
                    x if x.contains("Station") => station = true,
                    x => return Err(bad(format!("TapPowerValue 的 ValidSA {x}"))),
                }
            }
            let value = match p.take("Value").as_deref() {
                Some("Toughness") => None,
                Some("X") => Some(TAP_POWER_TWICE),
                Some(v) => Some(v.trim().parse().map_err(|_| bad(format!("TapPowerValue 的 Value {v}")))?),
                None => return Err(bad("TapPowerValue 缺 Value")),
            };
            StxStatic::TapPowerValue { valid: card_valid.ok_or_else(|| bad("TapPowerValue 缺 ValidCard"))?, crew, saddle, value, station }
        }
        "CantBlockUnless" => {
            let (cost, x) = crate::card::keyword::additions::cost_with_x(&p.take("Cost").ok_or_else(|| bad("CantBlockUnless 缺 Cost"))?, _svars)?;
            if !crate::casting::combat_costs::parts_ok(&cost) {
                return Err(bad("阻挡费用不只是法术力"));
            }
            StxStatic::BlockTax { valid: card_valid, attacker: take_v(p, "Attacker")?, cost: cost.mana, x, parts: cost.parts }
        }
        "CanBlockIfShadow" => StxStatic::BlockShadow { attacker: take_v(p, "ValidAttacker")?, blocker: take_v(p, "ValidBlocker")? },
        "CantPutCounter" => {
            let player = take_v(p, "ValidPlayer")?;
            if card_valid.is_none() && player.is_none() {
                return Err(bad("CantPutCounter 缺对象"));
            }
            StxStatic::CantPutCounter { card: card_valid, player, kind: p.take("CounterType").map(|k| crate::card::CounterKind::parse(&k)) }
        }
        "CantSacrifice" if matches!(p.peek("ValidCause"), Some("Spell,Activated")) && p.peek("ForCost") == Some("True") => {
            p.take("ValidCause");
            p.take("ForCost");
            StxStatic::CantSacrificeForCost { valid: card_valid.ok_or_else(|| bad("CantSacrifice 缺 ValidCard"))? }
        }
        "EntersAttacking" => StxStatic::EntersAttacking { valid: card_valid.ok_or_else(|| bad("EntersAttacking 缺 ValidCard"))? },
        "CantBeActivated" => {
            let mana = match cant_activate_kind(p.take("ValidSA").as_deref())? {
                (m, None) => m,
                (_, Some(k)) => return Err(bad(format!("CantBeActivated 在某些步骤只管 {k:?}"))),
            };
            let steps = crate::card::activated::limits::parse_steps(&p.take("Phases").ok_or_else(|| bad("CantBeActivated 缺 Phases"))?)?;
            StxStatic::CantActivateDuring { valid: card_valid.ok_or_else(|| bad("CantBeActivated 缺 ValidCard"))?, steps, mana }
        }
        "CantAttach" => StxStatic::CantAttach {
            valid: match (card_valid, take_v(p, "ValidCardToTarget")?) {
                (Some(v), None) | (None, Some(v)) => v,
                _ => return Err(bad("CantAttach 缺 ValidCard")),
            },
            target: take_v(p, "Target")?.ok_or_else(|| bad("CantAttach 缺 Target"))?,
        },
        "CantCrew" => StxStatic::CantCrew { valid: card_valid.ok_or_else(|| bad("CantCrew 缺 ValidCard"))? },
        "CanBlockIfReach" => StxStatic::BlockAsIfReach { attacker: take_v(p, "ValidAttacker")?, blocker: take_v(p, "ValidBlocker")? },
        "CantTransform" => StxStatic::CantTransform { valid: card_valid.ok_or_else(|| bad("CantTransform 缺 ValidCard"))? },
        "CantPhaseOut" => StxStatic::CantPhaseOut { valid: card_valid.ok_or_else(|| bad("CantPhaseOut 缺 ValidCard"))? },
        "PhaseReversed" => StxStatic::PhaseReversed { player: take_v(p, "ValidPlayer")?.map_or_else(|| ValidExpr::parse("Player"), Ok)? },
        // 回合顺序对谁都一样，ValidPlayer 只是写法
        "TurnReversed" => {
            p.take("ValidPlayer");
            StxStatic::TurnReversed
        }
        "ColorlessDamageSource" => StxStatic::ColorlessDamageSource { valid: card_valid.ok_or_else(|| bad("ColorlessDamageSource 缺 ValidCard"))? },
        "CantPhaseIn" => StxStatic::CantPhaseIn { valid: card_valid.ok_or_else(|| bad("CantPhaseIn 缺 ValidCard"))? },
        "NumLoyaltyAct" => {
            let extra = if p.flag("Twice") { 1 } else { num(p, "Additional")? };
            // 「只多给产生这效果的那条异能」：用它的牌（Comet）只有这一条忠诚异能，与全部忠诚异能同义
            p.take("OnlySourceAbs");
            StxStatic::ExtraLoyaltyActs { valid: card_valid.ok_or_else(|| bad("NumLoyaltyAct 缺 ValidCard"))?, extra }
        }
        "CantSacrifice" if p.peek("ValidCause").is_none() => {
            p.take("ActiveZones");
            StxStatic::CantSacrifice { valid: card_valid.ok_or_else(|| bad("CantSacrifice 缺 ValidCard"))? }
        }
        "CantDraw" => {
            let player = take_v(p, "ValidPlayer")?.map_or_else(|| ValidExpr::parse("Player"), Ok)?;
            let limit = p.take("DrawLimit").map(|v| v.trim().parse().map_err(|_| bad(format!("DrawLimit {v}")))).transpose()?;
            StxStatic::CantDraw { player, limit }
        }
        // 「对手操控的生物的结界守护异能不触发」
        "DisableTriggers" if p.peek("ValidMode").is_none() && p.peek("ValidTrigger") == Some("Triggered.Ward") => {
            p.take("ValidTrigger");
            StxStatic::WardDisabled { source: card_valid }
        }
        "DisableTriggers" => {
            match p.take("ValidMode").as_deref() {
                Some("ChangesZone,ChangesZoneAll") => {}
                m => return Err(bad(format!("DisableTriggers 的 ValidMode {m:?}"))),
            }
            let cause = take_v(p, "ValidCause")?.ok_or_else(|| bad("DisableTriggers 缺 ValidCause"))?;
            let origin = crate::card::ability::parse_zones_opt(p.take("Origin"))?;
            let destination = crate::card::ability::parse_zones_opt(p.take("Destination"))?;
            StxStatic::DisableTriggers { cause, origin, destination, source: card_valid }
        }
        "NoCleanupDamage" => StxStatic::NoCleanupDamage { valid: card_valid.ok_or_else(|| bad("NoCleanupDamage 缺 ValidCard"))? },
        "UnspentMana" => {
            let player = take_v(p, "ValidPlayer")?.map_or_else(|| ValidExpr::parse("Player.You"), Ok)?;
            let color = match p.take("ManaType") {
                None => None,
                Some(t) => Some(crate::card::statics::layer_mods::color_list(&t)?.into_iter().next().ok_or_else(|| bad(format!("ManaType {t}")))?),
            };
            StxStatic::UnspentMana { player, color }
        }
        "CantChangeLife" | "CantLoseLife" => {
            let player = take_v(p, "ValidPlayer")?.ok_or_else(|| bad(format!("{mode} 缺 ValidPlayer")))?;
            StxStatic::LifeLocked { player, loss_only: mode == "CantLoseLife" }
        }
        "CantPayLife" => {
            match p.take("ValidCause").as_deref() {
                None | Some("Spell,Activated") | Some("Spell,Activated.!ManaAbility") => {}
                Some(c) => return Err(bad(format!("CantPayLife 的 ValidCause {c}"))),
            }
            match p.take("ForCost").as_deref() {
                None | Some("True") => {}
                Some(c) => return Err(bad(format!("CantPayLife 的 ForCost {c}"))),
            }
            StxStatic::CantPayLife { player: take_v(p, "ValidPlayer")?.ok_or_else(|| bad("CantPayLife 缺 ValidPlayer"))? }
        }
        _ => return Ok(None),
    };
    Ok(Some(StaticDef::Stx(Box::new(s))))
}

/// 在任何区都起作用（EffectZone$ All）也说得通的：只改这张牌自己的。
pub fn anywhere_ok(def: &StaticDef) -> bool {
    match def {
        // 「这张牌不能被施放，除非……」
        StaticDef::CantBeCast { valid, .. } => valid.is_self_only(),
        StaticDef::Stx(b) => match &**b {
            StxStatic::CantCast { valid, steps, sorcery_only: false, .. } => valid.is_self_only() && steps.is_empty(),
            // 「指示物留在它身上」：在各区都要看
            StxStatic::CountersRemain { valid } => valid.is_self_only(),
            // 只说这个咒语自己
            StxStatic::SpendOnlyFrom { .. } | StxStatic::OffBattlefieldSelf { .. } => true,
            _ => false,
        },
        // 「这个咒语（从命令区施放时）减费／加费」
        StaticDef::CostChange(m) => !m.valid.alts.is_empty() && m.valid.alts.iter().all(|a| a.props.contains(&crate::card::filter::valid::Prop::Itself)),
        // 特征定义、「这张牌是所有颜色」：在各区都算数；已知简化：战场以外的区仍按印刷值
        StaticDef::Continuous { affected, cda, .. } => *cda || affected.valid.as_ref().is_some_and(|v| v.is_self_only()) && affected.defined.is_none(),
        _ => false,
    }
}

/// 被赋予的持续效果：第 6 层之后才知道有它，第 2 层（控制权、逼战）已经套完，这类改动收不了。
pub fn check_granted_continuous(s: &StaticAbility) -> Result<(), Unsupported> {
    if let StaticDef::Continuous { mods, .. } = &s.def {
        if mods.iter().any(|m| matches!(m, Mod::GainControl | Mod::GainControlMonarch | Mod::Goad)) {
            return Err(bad("赋予的持续效果改控制权"));
        }
    }
    Ok(())
}

/// 「你可以施放／使用……」的附加规定（`MayPlay$ True` 那一族参数）。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct MayPlayExt {
    /// 每回合只能用几次（MayPlayLimit$）
    pub limit: Option<u32>,
    /// 可以用任意类型（或任意颜色）的法术力支付
    pub any_mana: bool,
    /// 雪境来源产的法术力可以当任意颜色用（MayPlaySnowIgnoreColor$）
    pub snow_any: bool,
    /// 改付的费用，代替法术力费用（MayPlayAltManaCost$）
    pub alt: Option<PermitCost>,
    /// 谁可以用；默认是这条能力的操控者
    pub who: PermitWho,
    /// 可以如同有闪现一般施放
    pub flash: bool,
    /// 不给「从这个区施放」的许可，只给费用上的办法（MayPlayDontGrantZonePermissions$）
    pub no_zone: bool,
    /// 只对这类咒语有效（ValidAfterStack$ Spell.…；下地不看）
    pub spell: Option<ValidExpr>,
    /// 只许用这种办法从那个区施放（「你可以用它的闪击异能从坟场施放它」）；不给照常施放的许可
    pub way: Option<PermitWay>,
    /// 只许施放咒语，不能用来下地（`ValidSA$ Spell` 等，CR 305.9）
    pub spells_only: bool,
    /// 这样施放的咒语之后进坟场改为放逐（ReplaceGraveyard$ Exile）
    pub exile_after: bool,
}

/// 许可指定的施放办法。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum PermitWay {
    Alt(crate::decision::AltCast),
    Bestow,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum PermitCost {
    Cost(Cost),
    /// 付等同于它法术力值的生命
    LifeMv,
    /// 付等同于它法术力值的通用法术力
    GenericMv,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub enum PermitWho {
    #[default]
    Controller,
    CardOwner,
    Active,
    /// 把这张牌（面朝下）放逐的牌手（`Exiler`，Shared Fate）
    Exiler,
    /// 任何牌手（`Player`，艾路伦「任何牌手都可以……」）：各人用的还是自己本来就碰得到的牌，
    /// 只给费用办法、不给区的许可（DontGrantZonePermissions）由区的检查管住
    Any,
}

pub fn take_may_play_ext(p: &mut Params, _svars: &BTreeMap<String, String>) -> Result<MayPlayExt, Unsupported> {
    let mut e = MayPlayExt::default();
    if let Some(v) = p.take("MayPlayLimit") {
        e.limit = Some(v.trim().parse().map_err(|_| bad(format!("MayPlayLimit {v}")))?);
    }
    let ignore_type = p.flag("MayPlayIgnoreType");
    let ignore_color = p.flag("MayPlayIgnoreColor");
    e.any_mana = ignore_type || ignore_color;
    e.snow_any = p.flag("MayPlaySnowIgnoreColor");
    if let Some(v) = p.take("MayPlayAltManaCost") {
        e.alt = Some(match v.trim() {
            "PayLife<ConvertedManaCost>" => PermitCost::LifeMv,
            "ConvertedManaCost" => PermitCost::GenericMv,
            c => PermitCost::Cost(Cost::parse(c)?),
        });
    }
    e.who = match p.take("MayPlayPlayer").as_deref().map(str::trim) {
        None => PermitWho::Controller,
        Some("CardOwner") => PermitWho::CardOwner,
        Some("ActivePlayer" | "Player.Active") => PermitWho::Active,
        Some("Exiler") => PermitWho::Exiler,
        Some("Player") => PermitWho::Any,
        Some(x) => return Err(bad(format!("MayPlayPlayer {x}"))),
    };
    e.flash = p.flag("MayPlayWithFlash");
    e.no_zone = p.flag("MayPlayDontGrantZonePermissions");
    // 只给界面的提示字
    p.take("MayPlayText");
    if let Some(v) = p.take("ValidAfterStack") {
        let card = v
            .split(',')
            .map(|a| a.trim().strip_prefix("Spell.").map(|r| format!("Card.{r}")).ok_or_else(|| bad(format!("ValidAfterStack {v}"))))
            .collect::<Result<Vec<_>, _>>()?;
        e.spell = Some(ValidExpr::parse(&card.join(","))?);
    }
    use crate::decision::AltCast;
    match p.take("ValidSA").as_deref() {
        None => {}
        Some("Spell") => e.spells_only = true,
        Some("Spell.Blitz") => {
            e.spells_only = true;
            e.way = Some(PermitWay::Alt(AltCast::Blitz));
        }
        Some("Spell.Warp") => {
            e.spells_only = true;
            e.way = Some(PermitWay::Alt(AltCast::Warp));
        }
        Some("Spell.Mutate") => {
            e.spells_only = true;
            e.way = Some(PermitWay::Alt(AltCast::Mutate));
        }
        Some("Spell.Sneak") => {
            e.spells_only = true;
            e.way = Some(PermitWay::Alt(AltCast::Sneak));
        }
        Some("Spell.Bestow") => {
            e.spells_only = true;
            e.way = Some(PermitWay::Bestow);
        }
        Some(x) => return Err(bad(format!("静态能力 MayPlay 的参数 ValidSA {x}"))),
    }
    match p.take("ReplaceGraveyard").as_deref() {
        None => {}
        Some("Exile") => e.exile_after = true,
        Some(z) => return Err(bad(format!("MayPlay 的 ReplaceGraveyard {z}"))),
    }
    // 效果里的许可写的期限：许可跟着效果走，这里不另算
    match p.take("Duration").as_deref() {
        None | Some("Permanent") => {}
        Some(d) => return Err(bad(format!("静态能力 MayPlay 的参数 Duration {d}"))),
    }
    Ok(e)
}

/// MayPlay 作用的区。`Stack` 是给「这样施放的咒语」再挂别的能力用的，这里不管；
/// 只给费用办法的（no_zone）没写区就是哪里都行。
pub fn may_play_zones(v: Option<String>, no_zone: bool) -> Result<Vec<Zone>, Unsupported> {
    let all = vec![Zone::Hand, Zone::Graveyard, Zone::Library, Zone::Exile, Zone::Command];
    let Some(v) = v else {
        return if no_zone { Ok(all) } else { Err(bad("MayPlay 缺 AffectedZone")) };
    };
    if v.trim() == "All" {
        return Ok(all);
    }
    let mut out = Vec::new();
    for z in crate::card::ability::parse_zones_opt(Some(v))?.unwrap_or_default() {
        match z {
            Zone::Stack => {}
            // 备牌就是「游戏外」（Wish 一类）
            Zone::Graveyard | Zone::Exile | Zone::Library | Zone::Hand | Zone::Command | Zone::Sideboard => out.push(z),
            _ => return Err(bad("MayPlay 的区域")),
        }
    }
    Ok(out)
}

/// 别的咒语的替代费用（「你施放的咒语可以改为付 {W}{U}{B}{R}{G}」）：当作只给费用办法的许可。
pub fn other_spell_alt_cost(mode: &str, valid_sa: Option<&str>, valid_card: Option<&str>, p: &mut Params, svars: &BTreeMap<String, String>) -> Result<Option<StaticAbility>, Unsupported> {
    if mode != "AlternativeCost" {
        return Ok(None);
    }
    // 「你可以付 {0} 而不付装备／循环费用」：当作把这类起动费用的法术力减光
    if let Some(way) = match (valid_sa, p.peek("Cost")) {
        (Some("Activated.Equip"), Some("0")) => Some(crate::card::cost::change::AbilityWay::Equip),
        (Some("Activated.Cycling"), Some("Discard<1/CARDNAME>")) if p.peek("CostDesc") == Some("0") => Some(crate::card::cost::change::AbilityWay::Cycling),
        // 「付 {0} 而不付充能费用」：充能费用里常有有色法术力，整个改成 {0}（CostMod::free）
        (Some("Activated.PowerUp"), Some("0")) => Some(crate::card::cost::change::AbilityWay::PowerUp),
        _ => None,
    } {
        let free = valid_sa == Some("Activated.PowerUp");
        p.take("Cost");
        p.take("CostDesc");
        match p.take("ValidPlayer").as_deref() {
            None | Some("You") => {}
            Some(v) => return Err(bad(format!("{mode} 的 ValidPlayer {v}"))),
        }
        let condition = crate::card::keyword::additions::take_trigger_condition(p, svars)?;
        let rest = std::mem::replace(p, Params::parse("")?);
        rest.finish(&format!("静态能力 {mode}"))?;
        let m = crate::card::cost::change::CostMod {
            raise: false,
            valid: ValidExpr::parse(valid_card.unwrap_or("Card"))?,
            spell: None,
            ability: Some(way),
            activator: Some(ValidExpr::parse("Player.You")?),
            target: None,
            amount: crate::card::Amount::Fixed(99),
            relative: false,
            mana: None,
            parts: None,
            first_only: false,
            your_turn: false,
            steps: vec![],
            cond: None,
            min_mana: 0,
            per_shard: None,
            optional: None,
            per_target: None,
            free,
            target_unless: false,
            colored_only: false,
        };
        return Ok(Some(StaticAbility { def: StaticDef::CostChange(Box::new(m)), condition, anywhere: false }));
    }
    // 「你施放的武士咒语可以改付 {X}，X 是它的法术力值」
    let spell_card = match valid_sa {
        Some("Spell") => valid_card.map(String::from),
        Some(v) if v.starts_with("Spell.") && valid_card.is_none() => Some(format!("Card.{}", &v[6..])),
        _ => return Ok(None),
    };
    let valid_card = spell_card.as_deref();
    match p.take("ValidPlayer").as_deref() {
        None | Some("You") => {}
        Some(v) => return Err(bad(format!("{mode} 的 ValidPlayer {v}"))),
    }
    let anywhere = match p.take("EffectZone").as_deref() {
        None | Some("Battlefield") => false,
        Some(z) => return Err(bad(format!("{mode} 在 {z}"))),
    };
    let c = p.take("Cost").ok_or_else(|| bad(format!("{mode} 缺 Cost")))?;
    let x_mv = p.peek("XAlternative") == Some("Count$CardManaCost");
    if x_mv {
        p.take("XAlternative");
    }
    let alt = match c.trim() {
        "PayLife<ConvertedManaCost>" => PermitCost::LifeMv,
        "X" if x_mv => PermitCost::GenericMv,
        c => {
            let cost = Cost::parse(c)?;
            if cost.mana.x > 0 || cost.tap || cost.untap {
                return Err(bad(format!("{mode} 的费用")));
            }
            PermitCost::Cost(cost)
        }
    };
    let condition = crate::card::keyword::additions::take_trigger_condition(p, svars)?;
    // 地不是咒语
    let alts: Vec<String> = valid_card.unwrap_or("Card").split(',').map(|a| if a.contains('.') { format!("{}+nonLand", a.trim()) } else { format!("{}.nonLand", a.trim()) }).collect();
    let valid = ValidExpr::parse(&alts.join(","))?;
    let rest = std::mem::replace(p, Params::parse("")?);
    rest.finish(&format!("静态能力 {mode}"))?;
    let ext = MayPlayExt { alt: Some(alt), no_zone: true, ..MayPlayExt::default() };
    let zones = vec![Zone::Hand, Zone::Graveyard, Zone::Library, Zone::Exile, Zone::Command];
    Ok(Some(StaticAbility { def: StaticDef::MayPlay { valid, zones, free: false, extra: None, ext: Box::new(ext) }, condition, anywhere }))
}

/// 某一色的法术力可以当别的颜色用（`White->AnyColor`、`White->Red`）；`only`：其余颜色只能当无色用（天使黎明）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct ColorConvert {
    pub from: crate::mana::Color,
    /// 当别的颜色用的是无色法术力（`C->AnyColor`；这时 `from` 不看）
    pub colorless: bool,
    /// None＝任意颜色
    pub to: Option<crate::mana::Color>,
    pub only: bool,
}
