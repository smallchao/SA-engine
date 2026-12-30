//! 触发、替代、持续时间、阶段这一块在编译层的补充（匹配在 crate::triggers::params）：
//! 新的触发模式（犯罪、掷骰、昼夜交替、耗用法术力……）、各模式通用的触发参数
//! （只触发一次、每回合结算一次、本回合第一次、反抗、生命值、另一个出现条件……）、阶段写法的展开。

use std::collections::BTreeMap;

pub use crate::card::trigger::modes::TrxMode;
pub use crate::card::replacement::events::{compile_replacement, TrxReplEvent};

use serde::Serialize;

use crate::card::ability::{Amount, Condition};
use crate::card::script::Params;
use crate::card::filter::valid::{Cmp, ValidExpr};
use crate::card::{TriggerMode, Unsupported};
use crate::state::Step;

fn bad(s: impl Into<String>) -> Unsupported {
    Unsupported(s.into())
}

/// 这一块补的触发模式。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum TrxTrigger {
    /// 犯罪（700.13）：咒语或异能指定了对手、对手的东西为目标；每个咒语或异能只算一次
    CommitCrime { player: Option<ValidExpr> },
    /// 掷骰；`once`：一次掷好几颗只触发一次；`visit_attractions`：只算为拜访游乐设施掷骰；
    /// `sa_only`/`non_sa_only`：只在咒语异能结算中／不在咒语异能结算中（Goblin Blastronauts）
    RolledDie { player: Option<ValidExpr>, result: Option<DieResult>, sides: Option<i32>, number: Option<u32>, once: bool, visit_attractions: bool, sa_only: bool, non_sa_only: bool },
    /// 昼夜交替（726.2）
    DayTimeChanges,
    /// 一批伤害里有符合的（「一个或数个来源对一位或数位牌手造成伤害」）
    DamageAll { source: Option<ValidExpr>, target: Option<ValidExpr>, combat: Option<bool> },
    /// 本回合耗用的法术力达到 n（耗用 n）
    ManaExpend { player: Option<ValidExpr>, amount: u32 },
    /// 翻硬币；`win`：只算猜对的
    /// 掷硬币；`once`：一次掷好几枚只触发一次
    FlippedCoin { player: Option<ValidExpr>, win: Option<bool>, once: bool },
    /// 其余的事件型触发（card/trigger/modes.rs）
    More(Box<crate::card::trigger::modes::TrxMode>),
}

/// 掷骰结果的条件（`ValidResult$`）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum DieResult {
    Any(Vec<i32>),
    Cmp(Cmp, i32),
    /// 骰子的最大面
    Highest,
}

impl DieResult {
    pub fn test(&self, r: i32, sides: i32) -> bool {
        match self {
            DieResult::Any(l) => l.contains(&r),
            DieResult::Cmp(c, n) => c.test(r, *n),
            DieResult::Highest => r == sides,
        }
    }
}

/// 各模式通用的触发参数（放在 TriggerExt 里，判断在 crate::triggers::params）。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct TrxExt {
    /// 只触发一次（效果对象里的「下一次……时」）
    pub one_off: bool,
    /// 每回合只结算 n 次（「每回合只能这样做一次」）
    pub resolved_limit: Option<u32>,
    /// 整盘游戏只触发 n 次
    pub game_limit: Option<u32>,
    /// 本回合第一次发生这件事时才触发
    pub first_time: bool,
    /// 触发它的牌手（抓牌、弃牌……的那位）要符合
    pub player: Option<ValidExpr>,
    /// 触发它的数量（伤害量……）的比较
    pub amount: Option<(Cmp, Amount)>,
    /// 做这件事的（咒语或异能的操控者）要符合：`ValidCause$ SpellAbility.OppCtrl`
    pub cause_player: Option<ValidExpr>,
    /// 被阻挡的进攻生物要符合（`ValidBlocked$`）
    pub blocked: Option<ValidExpr>,
    /// 施放的咒语要符合（`ValidSA$ Spell.…`）
    pub spell: Option<SpellFilter>,
    /// 放指示物后那种指示物的数量
    pub counter_amount: Option<(Cmp, i32)>,
    /// 抓的是（不是）抓牌步骤里的第一张
    pub first_in_draw_step: Option<bool>,
    /// 英勇：本回合第一次成为你的咒语或异能的目标
    pub valiant: bool,
    /// 横置它的不是进攻（`Attacker$ False`）
    pub not_attacking_tap: bool,
    /// 伤害的受伤者要是触发它的那张牌的拥有者（`TargetRelativeToSource$ Player.CardOwner`）
    pub target_is_source_owner: bool,
    /// 下的地是从这些区来的
    pub origin: Option<Vec<crate::state::Zone>>,
    /// 不是本回合下的第一个地
    pub not_first_land: bool,
    /// 换操控者之前的操控者要符合
    pub original_controller: Option<ValidExpr>,
    /// 这条触发由谁操控：触发它的那张牌的操控者、触发它的牌手
    pub controller_from: Option<CtlFrom>,
    /// 移去指示物后那种指示物剩几个
    pub new_counter_amount: Option<i32>,
    /// 本回合第一次进攻
    pub first_attack: bool,
    /// 施放的咒语恰好有一个目标
    pub single_target: bool,
    /// 那个咒语还能改以符合这个条件的别的对象为目标（`CanTargetOtherCondition$`，复制它的触发要看）
    pub can_target_other: Option<ValidExpr>,
    /// 由咒语或异能造成的（洗牌）；`by_self`：而且是那个咒语或异能的操控者洗自己的牌库
    pub from_effect: bool,
    pub by_self: bool,
    /// 没被阻挡的进攻生物在攻击的牌手要符合
    pub defender: Option<ValidExpr>,
    /// 阻挡它的生物要符合
    pub blocker: Option<ValidExpr>,
    /// 阻挡它的生物数比较
    pub blocker_amount: Option<(Cmp, i32)>,
    /// 不是这条异能自己放进来的
    pub not_this_ability: bool,
    /// 得到的生命来自符合的咒语
    pub life_from_spell: Option<ValidExpr>,
    /// 横置它产的是无色法术力
    pub produced_colorless: bool,
    /// 只在付这种费用时（「在你施放具异变咒语时牺牲它」「为协力横置」「起动工艺异能时被放逐」）
    pub while_paying: Option<PayingFor>,
    /// 它和至少另一个进攻生物攻击的是不同的牌手
    pub attack_different: bool,
    /// 这一批伤害里这个来源至少有一处恰好（比较）这么多（`AtLeastOneInstance$ EQ2`）
    pub instance_amount: Option<(Cmp, i32)>,
    /// 造成伤害的咒语恰好一个目标，受伤的就是它（`ValidCause$ Spell.numTargets EQ1 | TargetRelativeToCause$ Creature.targetedBy`）
    pub single_target_hit: bool,
    /// 施放的咒语是施放者本回合施放的第一个符合其中某一项的（`ActivatorThisTurnCastEach$ EQ1`）
    pub first_of_each: Option<ValidExpr>,
    /// 施放它时花了与它同色的雪境法术力（`SnowSpentForCardsColor$`）
    pub snow_color_spent: bool,
    /// 这一批里至少有一张不是作为地下出来的
    pub not_played: bool,
    /// 横置它产的是来源选过的颜色
    pub produced_chosen: bool,
    /// 占卜时至少放了一张到牌库底
    pub scry_to_bottom: bool,
    /// 只算随机做的（随机弃牌、随机选目标、随机选模式，`Random$ True`，crate::triggers::cause）
    pub random: bool,
    /// 造成它的咒语或异能（那张牌、异能的来源）要符合（`ValidCause$ Card.YouCtrl`）
    pub cause_card: Option<ValidExpr>,
}

/// 正在付哪种费用（crate::triggers::params 的 `paying`）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum PayingFor {
    /// 施放具突现（emerge）的咒语：牺牲生物
    Emerge,
    /// 起动工艺（craft）异能：放逐自己与材料
    Craft,
    /// 协力（teamwork）：横置生物
    Teamwork,
    /// 循环：弃掉这张牌
    Cycling,
}

/// 触发的操控者另有其人（`TriggerController$`）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum CtlFrom {
    TriggeredCard,
    TriggeredPlayer,
    /// 触发它的那张牌换操控者之前的操控者（「当你失去对它的操控权时」）
    OriginalController,
}

impl TrxExt {
    pub fn is_empty(&self) -> bool {
        *self == TrxExt::default()
    }
}

/// 施放的咒语要符合的条件（`ValidSA$`／`ValidSAonCard$` 里咒语自己的性质）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SpellFilter {
    pub alts: Vec<Vec<SpellProp>>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum SpellProp {
    /// 付的法术力总数比较
    ManaSpent(Cmp, Amount),
    /// 付的法术力里有来自财宝的
    ManaFromTreasure,
    /// 付的法术力里至少 n 点来自生物
    ManaFromCreature(u32),
    /// 付的法术力里有来自这个来源本身的
    ManaFromSelf,
    /// 施放者以外的牌手替它付过法术力（`ManaSpentBy Player.Other`，协助）
    ManaSpentByOther,
    /// 增幅了
    Kicked,
    /// 以协力施放
    Teamwork,
    /// 没有付有色法术力
    NoColoredMana,
    /// 那张牌要符合（`Spell.Creature+…` 里除咒语性质以外的部分）
    Card(ValidExpr),
    /// 施放的是 X 费用的咒语
    HasX,
    /// 目标数（不同的目标个数）比较；「单一目标」＝正好一个（115.7）
    NumTargets(Cmp, i32),
    /// 模式咒语（700.2）
    Modal,
    /// 施放者不拥有这张牌（晚市司贡提「施放不归他拥有的咒语」：比的是施放者，不是触发的操控者）
    CasterDoesntOwn,
}

/// 这一块的条件（放进 Condition::Trx）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum TrxCond {
    /// 现在是这些步骤之一
    Steps(Vec<Step>),
    /// 这是本回合第一个战斗阶段
    FirstCombat,
    /// 这是本回合第一个维持步骤
    FirstUpkeep,
    /// 这是这盘游戏的第一个维持步骤
    FirstUpkeepOfGame,
    /// 有一位牌手的生命比其他每位都多
    MostLifeUnique,
    /// 施放来源时付了（没付）这种颜色的法术力
    ManaSpent { color: usize, spent: bool },
    /// 施放来源时付了至少三点同色法术力（坚毅，任意颜色）
    AdamantAny,
    /// 触发它的防御牌手中毒了
    DefendingPoisoned,
    /// 你（或主动牌手）的生命值比较
    Life { active: bool, cmp: Cmp, rhs: Amount },
    /// 本回合你施放过的咒语数比较
    CastThisTurn(Cmp, i32),
    /// 触发它的那张牌满足比较（`CheckOnTriggeredCard$ X GE4`：X 按那张牌来算）
    OnTriggered { amount: Amount, cmp: Cmp, rhs: i32 },
    /// 被替代的那件事的数量比较（还不知道数量时当成立）
    ReplAmount(Cmp, Amount),
    /// 放指示物的是符合的牌手
    PlacedBy(ValidExpr),
    /// 是咒语或异能做的（不是付费用）
    ByEffect,
    /// 这次换区是弃牌
    MoveIsDiscard,
    /// 这个咒语刚结算完（不是没合法目标被移除）
    SpellResolved,
    /// 做这件事的咒语或异能的操控者要符合
    CauseBy(ValidExpr),
    /// 做这件事的咒语或异能的操控者就是受影响的牌手
    CauseIsAffected,
    /// 你有（没有）不朽传说
    EnduringStory(bool),
    /// 正在结算的咒语（做这件事的）要符合
    CauseSpell(ValidExpr),
    /// 既不是昼也不是夜
    DayNeither,
    /// 有一位牌手的手牌比其他每位都多
    MostCardsUnique,
    /// 受伤的是与伤害来源有共同颜色的生物（`RelativeToSource$ Creature.SharesColorWith`）
    VictimSharesColorWithSource,
    /// 正在结算的咒语（`spell_only`）或异能以受伤者为目标；`cause_is_source`：造成伤害的就是那个咒语
    CauseTargetsVictim { spell_only: bool, cause_is_source: bool },
    /// 不是在付循环费用（「不是被循环掉的」）
    NotCycling,
    /// 本回合这位牌手还没抓过「抓牌步骤第一张以外」的牌
    FirstExtraDraw,
    /// 正在结算的是循环异能（`nonland`：循环的是非地牌）
    ByCycling { nonland: bool },
    /// 这张牌是被「下」出来的：作为地下出（`land`）、或作为咒语施放后结算进场；`player` 是下它的牌手
    PlayedBy(Vec<PlayedAlt>),
    /// 放指示物的是模组的触发式异能（crate::replacement::midway）
    ByModular,
    /// 这张牌是牌手搜寻牌库时找到、正要移出牌库的（`FoundSearchingLibrary$`）
    FoundSearching,
}

/// 「被谁下出来的」的一项（`ValidCause$ LandAbility.OppCtrl,Spell.wasCast+Permanent+CastSa Spell.OppCtrl`）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PlayedAlt {
    pub land: bool,
    pub spell: bool,
    pub player: Option<ValidExpr>,
    /// 只认靠这个来源给的许可下的（MayPlaySource）：「如果你以此法施放咒语」不能管到照常施放的
    pub via_permit: bool,
}

/// 读 `LandAbility…`／`Spell…`／`SpellAbility.MayPlaySource` 这类「被下出来」的起因；不是这类返回 None。
pub fn played_by(c: &str) -> Result<Option<Vec<PlayedAlt>>, Unsupported> {
    if !c.split(',').all(|a| a.trim().starts_with("LandAbility") || a.trim().starts_with("Spell")) || !c.contains("LandAbility") && !c.contains("MayPlaySource") && !c.contains("wasCast") {
        return Ok(None);
    }
    let mut out = Vec::new();
    for alt in c.split(',') {
        let alt = alt.trim();
        let (head, rest) = alt.split_once('.').unwrap_or((alt, ""));
        let (land, spell) = match head {
            "LandAbility" => (true, false),
            "Spell" => (false, true),
            "SpellAbility" => (true, true),
            x => return Err(bad(format!("ValidCause {x}"))),
        };
        let mut player = None;
        let mut via_permit = false;
        for t in rest.split(|ch| ch == '+' || ch == ' ') {
            match t {
                "" | "wasCast" | "Permanent" | "CastSa" => {}
                "MayPlaySource" | "Spell.MayPlaySource" => via_permit = true,
                "OppCtrl" | "Spell.OppCtrl" => player = Some(ValidExpr::parse("Opponent")?),
                "YouCtrl" | "Spell.YouCtrl" => player = Some(ValidExpr::parse("You")?),
                x => return Err(bad(format!("ValidCause {alt} 的 {x}"))),
            }
        }
        out.push(PlayedAlt { land, spell, player, via_permit });
    }
    Ok(Some(out))
}

/// 这一块自带的效果节点（结算器交给 crate::triggers::params 执行）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum TrxEffect {
    /// 「你可以改为……」：问 who；不要就跳过后面 n 个节点（替代的那部分），去做原来那件事
    MayReplace { who: crate::card::Who, skip: usize },
    /// 替代做完了：跳过其余（原来那件事）
    JumpEnd,
    /// 关键字异能做完了：发一个「关键字动作」事件（进化、训练、导师……），来源是这条异能的来源
    Emit(crate::card::trigger::modes::Mechanic),
    /// 这一项的操控者做了这个关键字动作（调查……）：发事件
    Did(crate::card::trigger::modes::Mechanic),
    /// 拥护完了：来源记住的（被放逐的）那张就是被拥护的
    Championed,
    /// 没改成别的：照原样产生被替代掉的衍生物
    ReplacedTokens,
    /// 替代做完后原来那件事照常发生（`ReplaceEffect` 不改任何量，crate::pipeline 的换区接着做）
    Proceed,
}

/// 发「关键字动作」事件的节点。
pub fn emit_node(what: crate::card::trigger::modes::Mechanic) -> crate::card::ability::Node {
    crate::card::ability::Node { effect: crate::card::Effect::Trx(Box::new(TrxEffect::Emit(what))), condition: None, optional: false }
}

impl TrxEffect {
    pub fn needs_decisions(&self) -> bool {
        matches!(self, TrxEffect::MayReplace { .. })
    }
}

/// 替代效果里要问人的：换区、抓牌、伤害、得生命可以排到手头的结算之后再问（crate::triggers::params）。
pub fn repl_may_defer(event: &crate::card::ReplEvent) -> bool {
    use crate::card::ReplEvent as E;
    matches!(event, E::Moved { .. } | E::Draw { .. } | E::DamageDone { .. } | E::GainLife { .. } | E::Counter { .. })
}

/// 替代效果上不影响规则、或我们本来就这样做的参数。
/// 替代效果的附加参数：认得的取走，变成条件并进 `condition`；`ValidObject$` 并进放指示物的对象筛选。
pub fn take_repl_extras(p: &mut Params, event: crate::card::ReplEvent, condition: Option<Condition>, svars: &BTreeMap<String, String>) -> Result<(crate::card::ReplEvent, Option<Condition>), Unsupported> {
    use crate::card::ReplEvent as E;
    let mut conds: Vec<Condition> = condition.into_iter().collect();
    let mut event = event;
    let cond = |c: TrxCond| Condition::Trx(Box::new(c));
    match &mut event {
        E::Moved { .. } => {
            // 换区替代分层（控制、复制、其他）：多个替代的先后按时间戳／受影响方选，不另分层；
            // 「不能进战场」这类 Prevent 已由 Prevent$ 表达
            if matches!(p.peek("Layer"), Some("Control" | "Copy" | "Other")) || (p.peek("Layer") == Some("CantHappen") && p.peek("Prevent") == Some("True")) {
                p.take("Layer");
            }
            if p.flag("Discard") {
                conds.push(cond(TrxCond::MoveIsDiscard));
            }
            match p.take("Fizzle").as_deref() {
                None => {}
                Some("False") => conds.push(cond(TrxCond::SpellResolved)),
                Some(x) => return Err(bad(format!("Fizzle {x}"))),
            }
            if let Some(c) = p.take("ValidCause") {
                match played_by(&c)? {
                    Some(alts) => conds.push(cond(TrxCond::PlayedBy(alts))),
                    None => conds.push(cond(TrxCond::CauseBy(cause_player(&c)?))),
                }
            }
            if p.flag("EffectOnly") {
                conds.push(cond(TrxCond::ByEffect));
            }
            if p.flag("FoundSearchingLibrary") {
                conds.push(cond(TrxCond::FoundSearching));
            }
            match p.take("Cycling").as_deref() {
                None => {}
                Some("False") => conds.push(cond(TrxCond::NotCycling)),
                Some(x) => return Err(bad(format!("Cycling {x}"))),
            }
            match p.take("DayTime").as_deref() {
                None => {}
                Some("Neither") => conds.push(cond(TrxCond::DayNeither)),
                Some(x) => return Err(bad(format!("DayTime {x}"))),
            }
        }
        E::DamageDone { .. } => {
            // 逐个受伤者／逐个来源执行：我们的伤害本来就是一笔一笔替代的
            if matches!(p.peek("ExecuteMode"), Some("PerTarget" | "PerSource")) {
                p.take("ExecuteMode");
            }
            // 「防止这些伤害，改为……」：就是改成别的事
            if p.peek("Prevent") == Some("True") && p.peek("ReplaceWith").is_some() {
                p.take("Prevent");
            }
            if let Some(a) = p.take("DamageAmount") {
                let (cmp, rhs) = crate::card::count::turn_stats::parse_cmp(&a, svars)?;
                conds.push(cond(TrxCond::ReplAmount(cmp, rhs)));
            }
            match p.take("RelativeToSource").as_deref() {
                None => {}
                Some("Creature.SharesColorWith") => conds.push(cond(TrxCond::VictimSharesColorWithSource)),
                Some(x) => return Err(bad(format!("RelativeToSource {x}"))),
            }
            // 「以它为目标的咒语（或异能）对它造成的伤害」
            let cause_is_source = p.flag("CauseIsSource");
            // 受伤者本身由 ValidTarget 限定（它自己／记住的那个），这里只看「以受伤者为目标」
            match p.take("ValidCause").as_deref() {
                None if cause_is_source => return Err(bad("CauseIsSource 缺 ValidCause")),
                None => {}
                Some("Spell.IsTargeting Self") => conds.push(cond(TrxCond::CauseTargetsVictim { spell_only: true, cause_is_source })),
                Some("SpellAbility.IsTargeting Remembered") => conds.push(cond(TrxCond::CauseTargetsVictim { spell_only: false, cause_is_source })),
                Some(x) => return Err(bad(format!("伤害替代的 ValidCause {x}"))),
            }
        }
        E::Counter { .. } => {
            // 被哪种咒语反击（「不能被蓝色或黑色咒语反击」）
            // 「你操控的咒语或异能将反击一个咒语时」：做这件事的操控者
            if matches!(p.peek("ValidCause"), Some("SpellAbility.YouCtrl" | "SpellAbility.OppCtrl")) {
                let c = p.take("ValidCause").unwrap_or_default();
                conds.push(cond(TrxCond::CauseBy(cause_player(&c)?)));
            }
            if let Some(c) = p.take("ValidCause") {
                let alts: Vec<String> = c.split(',').map(|a| a.trim().strip_prefix("Spell.").map(|r| format!("Card.{r}")).ok_or_else(|| bad(format!("反击替代的 ValidCause {c}")))).collect::<Result<_, _>>()?;
                conds.push(cond(TrxCond::CauseSpell(ValidExpr::parse(&alts.join(","))?)));
            }
        }
        // 「每回合你第一次抓牌（抓牌步骤里的第一张不算）」
        // 「另一张非地牌的循环异能使你抓牌时」
        E::Draw { .. } if p.peek("ValidCause") == Some("Activated.Cycling+nonLand") => {
            p.take("ValidCause");
            conds.push(cond(TrxCond::ByCycling { nonland: true }));
        }
        E::Draw { not_first_in_draw_step, .. } if p.peek("FirstExtraCardDrawnThisTurn") == Some("True") => {
            p.take("FirstExtraCardDrawnThisTurn");
            *not_first_in_draw_step = true;
            conds.push(cond(TrxCond::FirstExtraDraw));
        }
        E::GainLife { .. } => {
            // 「咒语或异能使它的操控者得到生命」
            if p.peek("ValidSource") == Some("SpellAbility") {
                p.take("ValidSource");
                conds.push(cond(TrxCond::ByEffect));
            }
            if p.flag("SourceController") {
                conds.push(cond(TrxCond::CauseIsAffected));
            }
        }
        E::Untap { .. } => {
            // AddSVar 只给 AI 看
            p.take("AddSVar");
            match p.take("EnduringStory").as_deref() {
                None => {}
                Some("False") => conds.push(cond(TrxCond::EnduringStory(false))),
                Some("True") => conds.push(cond(TrxCond::EnduringStory(true))),
                Some(x) => return Err(bad(format!("EnduringStory {x}"))),
            }
        }
        E::AddCounter { card, .. } => {
            if let Some(v) = p.take("ValidObject") {
                // 放在牌手身上的指示物不过这里的替代：只留永久物那几项
                let alts: Vec<&str> = v.split(',').map(str::trim).filter(|a| !matches!(*a, "Player" | "You" | "Opponent") && !a.starts_with("Player.")).collect();
                if card.is_some() || alts.is_empty() {
                    return Err(bad(format!("放指示物替代的 ValidObject {v}")));
                }
                *card = Some(ValidExpr::parse(&alts.join(","))?);
            }
            if let Some(s) = p.take("ValidSource") {
                conds.push(cond(TrxCond::PlacedBy(ValidExpr::parse(&s)?)));
            }
            if p.flag("EffectOnly") {
                conds.push(cond(TrxCond::ByEffect));
            }
            // 「模组的触发式异能将放……时」
            if p.peek("ValidCause") == Some("Triggered.Modular") {
                p.take("ValidCause");
                conds.push(cond(TrxCond::ByModular));
            }
        }
        _ => {}
    }
    // 牌手这一块的条件（「当你是君主时」「速度满格」），见 card::seat
    if let Some(c) = crate::card::seat::trigger_condition(p, "Replacement")? {
        conds.push(c);
    }
    if p.flag("MaxSpeed") {
        conds.push(Condition::Seat(crate::card::seat::SeatCond::MaxSpeed));
    }
    // 通用的附加条件（反抗、另一个出现条件、更多 CheckSVar……）
    let (more, ext) = take_extras(p, "Replacement", svars)?;
    if !ext.is_empty() {
        return Err(bad("替代效果上的触发参数"));
    }
    conds.extend(more);
    let condition = match conds.len() {
        0 => None,
        1 => conds.pop(),
        _ => Some(Condition::All(conds)),
    };
    Ok((event, condition))
}

/// 「你可以改为……」的换区替代：问要不要替代；改为的那件事做完就结束，不要就照常去原来那个区。
/// 进场时附带做的（Updated）不要就什么也不做。
pub fn optional_move(ab: crate::card::Ability, who: crate::card::Who, dest: crate::state::Zone, updated: bool) -> Result<crate::card::Ability, Unsupported> {
    use crate::card::ability::{Effect, Node};
    let node = |effect| Node { effect, condition: None, optional: false };
    let n = ab.nodes.len();
    let mut nodes = vec![node(Effect::Trx(Box::new(TrxEffect::MayReplace { who, skip: if updated { n } else { n + 1 } })))];
    nodes.extend(ab.nodes);
    if !updated {
        let zone = match dest {
            crate::state::Zone::Graveyard => "Graveyard",
            crate::state::Zone::Exile => "Exile",
            crate::state::Zone::Hand => "Hand",
            crate::state::Zone::Library => "Library",
            crate::state::Zone::Battlefield => "Battlefield",
            z => return Err(bad(format!("「你可以改为」的换区去 {z:?}"))),
        };
        let fallback = crate::card::ability::compile(&format!("DB$ ChangeZone | Hidden$ True | Origin$ All | Destination$ {zone} | Defined$ ReplacedCard"), &BTreeMap::new())?;
        nodes.push(node(Effect::Trx(Box::new(TrxEffect::JumpEnd))));
        nodes.extend(fallback.nodes);
    }
    Ok(crate::card::Ability { nodes, ..ab })
}

/// 「你可以改为……」的抓牌替代：问要不要替代，不要就照常抓那张牌。
pub fn optional_draw(ab: crate::card::Ability, who: crate::card::Who) -> crate::card::Ability {
    optional_instead(ab, who, crate::card::Effect::Draw { amount: Amount::Fixed(1), who: crate::card::Who::Defined(crate::card::Defined::TriggeredPlayer) })
}

/// 「你可以改为……」的通用形状：问 who；要就做替代的那几步，不要就做 `original`（原来那件事）。
pub fn optional_instead(ab: crate::card::Ability, who: crate::card::Who, original: crate::card::Effect) -> crate::card::Ability {
    use crate::card::ability::{Effect, Node};
    let node = |effect| Node { effect, condition: None, optional: false };
    let n = ab.nodes.len();
    let mut nodes = vec![node(Effect::Trx(Box::new(TrxEffect::MayReplace { who, skip: n + 1 })))];
    nodes.extend(ab.nodes);
    nodes.push(node(Effect::Trx(Box::new(TrxEffect::JumpEnd))));
    nodes.push(node(original));
    crate::card::Ability { nodes, ..ab }
}



/// 「你可以改为产生……」：问 who；不要就照原样产生被替代的那些衍生物（crate::replacement 记下的）。
pub fn optional_token(ab: crate::card::Ability, who: crate::card::Who) -> crate::card::Ability {
    optional_instead(ab, who, crate::card::Effect::Trx(Box::new(TrxEffect::ReplacedTokens)))
}

/// 可选的衍生物替代里 `ReplaceToken` 改写成一般效果：改为产生别的衍生物（数量同原来），
/// 或改为产生那么多个某永久物的复制品（`TokenScript$ Chosen | ValidChoices$ …`）。
pub fn token_choice_svars(svars: &BTreeMap<String, String>) -> Result<BTreeMap<String, String>, Unsupported> {
    const NUM: &str = "\u{1}ReplacedTokenNum";
    let mut out = svars.clone();
    out.insert(NUM.into(), "ReplaceCount$TokenNum".into());
    for (k, v) in svars {
        if !v.trim_start().starts_with("DB$ ReplaceToken") {
            continue;
        }
        let mut bp = Params::parse(v)?;
        bp.take("DB");
        if bp.take("Type").as_deref() != Some("ReplaceToken") {
            return Err(bad("可选的衍生物替代不是改为产生别的"));
        }
        let script = bp.take("TokenScript").ok_or_else(|| bad("ReplaceToken 缺 TokenScript"))?;
        let new = match (script.as_str(), bp.take("ValidChoices").as_deref()) {
            ("Chosen", Some("Card.EnchantedBy")) => format!("DB$ CopyPermanent | Defined$ Enchanted | NumCopies$ {NUM}"),
            ("Chosen", Some("Card.EquippedBy")) => format!("DB$ CopyPermanent | Defined$ Equipped | NumCopies$ {NUM}"),
            ("Chosen", Some(c)) => format!("DB$ CopyPermanent | Choices$ {c} | NumCopies$ {NUM}"),
            (s, None) if s != "Chosen" => format!("DB$ Token | TokenScript$ {s} | TokenAmount$ {NUM} | TokenOwner$ TriggeredPlayer"),
            _ => return Err(bad("ReplaceToken 的 TokenScript")),
        };
        bp.finish("替代 ReplaceToken")?;
        out.insert(k.clone(), new);
    }
    Ok(out)
}

/// 换一种已有的触发模式来写：「地的法术力异能让你加了选定颜色的法术力」就是「地横置产选定颜色」。
pub fn rewrite_mode(p: &mut Params) -> Result<(), Unsupported> {
    if p.peek("Mode") == Some("ManaAdded") && p.peek("ValidSA") == Some("SpellAbility.ManaAbility") {
        p.take("ValidSA");
        p.map_insert("Mode", "TapsForMana");
        if let Some(v) = p.take("ValidSource") {
            p.map_insert("ValidCard", &v);
        }
        if let Some(v) = p.take("Player") {
            p.map_insert("Activator", &v);
        }
    }
    Ok(())
}

/// 触发参数的预处理：出现条件限定牌手、限定为自己（在通用条件被取走之前改写）；阶段写法展开。
pub fn prepare(p: &mut Params, mode: &str) -> Result<(), Unsupported> {
    // 脚本笔误：`TriggerZone$`、效果对象里的 `EffectZone$` 就是 `TriggerZones$`
    let zones_key = if mode == "Replacement" { "ActiveZones" } else { "TriggerZones" };
    for alias in ["TriggerZone", "EffectZone"] {
        if p.peek(zones_key).is_none() {
            if let Some(z) = p.take(alias) {
                p.map_insert(zones_key, &z);
            }
        }
    }
    // 「本回合第一个瞬间、第一个法术或第一个……咒语」：ValidCard 的每一项各数各的（留给 take_extras）
    if mode == "SpellCast" {
        match p.take("ActivatorThisTurnCastEach").as_deref() {
            None => {}
            Some("EQ1") => {
                let v = p.peek("ValidCard").ok_or_else(|| bad("ActivatorThisTurnCastEach 缺 ValidCard"))?.to_string();
                p.map_insert("\u{1}FirstOfEach", &v);
            }
            Some(x) => return Err(bad(format!("ActivatorThisTurnCastEach {x}"))),
        }
    }
    // 写错位置的目标数（本来就是一个目标）
    if p.peek("TargetMin") == Some("1") && p.peek("TargetMax") == Some("1") {
        p.take("TargetMin");
        p.take("TargetMax");
    }
    for (present, player, defined) in [("IsPresent", "PresentPlayer", "PresentDefined"), ("IsPresent2", "PresentPlayer2", "PresentDefined2")] {
        let Some(v) = p.peek(present).map(str::to_string) else { continue };
        let mut suffix = String::new();
        match p.take(player).as_deref() {
            None => {}
            Some("You") => suffix.push_str("+YouCtrl"),
            Some("Opponent") => suffix.push_str("+OppCtrl"),
            Some(x) => return Err(bad(format!("出现条件的牌手 {x}"))),
        }
        match p.take(defined).as_deref() {
            None => {}
            Some("Self") => suffix.push_str("+Self"),
            // 记住的牌不论现在在哪都算（Planetarium 靠它「每回合只做一次」）：改成数记住了几个
            Some("Remembered") if v == "Card" && present == "IsPresent" && p.peek("CheckSVar").is_none() => {
                p.take(present);
                let cmp = p.take("PresentCompare").unwrap_or_else(|| "GE1".into());
                p.map_insert("CheckSVar", "Count$RememberedSize");
                p.map_insert("SVarCompare", &cmp);
                continue;
            }
            Some(x) => return Err(bad(format!("出现条件的对象 {x}"))),
        }
        if !suffix.is_empty() {
            let rewritten: Vec<String> = v.split(',').map(|a| format!("{}{suffix}", a.trim())).collect();
            p.map_insert(present, &rewritten.join(","));
        }
    }
    // 放指示物的触发：「由你放的」「放完后有 n 个」由这里管（关键字那一块的编译见到会判不支持）
    if matches!(mode, "CounterAdded" | "CounterAddedOnce") {
        for (from, to) in [("ValidSource", "TrxCounterSource"), ("CounterAmount", "TrxCounterAmount")] {
            if let Some(v) = p.take(from) {
                p.map_insert(to, &v);
            }
        }
        if p.peek("ValidCard").is_none() {
            if let Some(v) = p.take("Valid") {
                p.map_insert("ValidCard", &v);
            }
        }
    }
    // 由触发它的伤害来源的操控者操控：来源就是自己时就是默认
    if p.peek("TriggerController") == Some("TriggeredSourceController") && p.peek("ValidSource") == Some("Card.Self") {
        p.take("TriggerController");
    }
    // 「凭这张牌的许可下的地」：并进地的筛选（许可来源记在 crate::filter::players_defined）
    if mode == "LandPlayed" && p.peek("ValidSA") == Some("SpellAbility.MayPlaySource") {
        p.take("ValidSA");
        let card = p.take("ValidCard").unwrap_or_else(|| "Land".into());
        let joined = if card.contains('.') { format!("{card}+CastSa Spell.MayPlaySource") } else { format!("{card}.CastSa Spell.MayPlaySource") };
        p.map_insert("ValidCard", &joined);
    }
    // 被反击的是咒语（反击触发本来只管咒语）；`Spell.…` 并进被反击的牌的筛选
    if mode == "Countered" {
        match p.take("ValidSA") {
            None => {}
            Some(s) if s == "Spell" => {}
            Some(s) => match (s.strip_prefix("Spell."), p.peek("ValidCard")) {
                (Some(rest), None) => p.map_insert("ValidCard", &format!("Card.{rest}")),
                _ => return Err(bad(format!("反击触发的 ValidSA {s}"))),
            },
        }
    }
    // 不是从这些区来的／去这些区的
    if mode == "ChangesZone" || mode == "Replacement" {
        // 脚本笔误：换区触发上的 `ValidCards$` 就是 `ValidCard$`
        if mode == "ChangesZone" && p.peek("ValidCard").is_none() {
            if let Some(v) = p.take("ValidCards") {
                p.map_insert("ValidCard", &v);
            }
        }
        const ALL: [&str; 7] = ["Battlefield", "Graveyard", "Hand", "Library", "Exile", "Stack", "Command"];
        for (ex, key) in [("ExcludedOrigins", "Origin"), ("ExcludedDestinations", "Destination"), ("ExcludeDestination", "Destination")] {
            if let Some(x) = p.take(ex) {
                if p.peek(key).is_some_and(|v| v != "Any") {
                    return Err(bad(format!("{ex} 与 {key} 同时写")));
                }
                let keep: Vec<&str> = ALL.iter().copied().filter(|z| !x.split(',').any(|e| e.trim() == *z)).collect();
                p.map_insert(key, &keep.join(","));
            }
        }
    }
    // 延迟触发「那位牌手的……开始时」
    if mode == "Phase" && p.peek("ValidPlayer").is_none() {
        match p.take("DelayedTriggerDefinedPlayer").as_deref() {
            None => {}
            Some("You") => p.map_insert("ValidPlayer", "You"),
            Some(x) => return Err(bad(format!("DelayedTriggerDefinedPlayer {x}"))),
        }
    }
    // 进攻时「必须」触发（不是「你可以」）：本来就是；进攻触发上的 ValidSource 是 Forge 脚本里没用的残留
    if mode == "Attacks" {
        p.take("Mandatory");
        p.take("ValidSource");
    }
    // 受伤害的来源任意（本来就是）
    if mode == "DamageDoneOnce" && p.peek("DamageSource") == Some("Any") {
        p.take("DamageSource");
    }
    // 多个同时触发时的排序（我们按发生顺序）
    p.take("OrderDuplicates");
    if mode == "Phase" {
        if let Some(ph) = p.take("Phase") {
            let count = p.take("PhaseCount");
            p.map_insert("Phase", &expand_phases(&ph, count.as_deref())?);
        }
    }
    Ok(())
}

const PHASE_NAMES: [(&str, Step); 13] = [
    ("Untap", Step::Untap),
    ("Upkeep", Step::Upkeep),
    ("Draw", Step::Draw),
    ("Main1", Step::Main1),
    ("BeginCombat", Step::BeginCombat),
    ("Declare Attackers", Step::DeclareAttackers),
    ("Declare Blockers", Step::DeclareBlockers),
    ("First Strike Damage", Step::FirstStrikeDamage),
    ("Combat Damage", Step::CombatDamage),
    ("EndCombat", Step::EndCombat),
    ("Main2", Step::Main2),
    ("End of Turn", Step::End),
    ("Cleanup", Step::Cleanup),
];

fn phase_name(s: &str) -> Option<&'static str> {
    let s = s.trim();
    let s = if s.eq_ignore_ascii_case("End Of Turn") { "End of Turn" } else { s };
    PHASE_NAMES.iter().find(|(n, _)| *n == s).map(|(n, _)| *n)
}

/// 步骤写法（`Main`＋`PhaseCount$ 2`、`Upkeep->`、`BeginCombat->EndCombat`、大小写不同的写法）展开成逗号列表。
pub fn expand_phases(s: &str, count: Option<&str>) -> Result<String, Unsupported> {
    let mut out: Vec<&str> = Vec::new();
    for part in s.split(',') {
        let part = part.trim();
        if part == "Main" {
            match count {
                None => out.extend(["Main1", "Main2"]),
                Some("1") => out.push("Main1"),
                Some("2") => out.push("Main2"),
                Some(c) => return Err(bad(format!("第 {c} 个行动阶段"))),
            }
            continue;
        }
        if let Some((a, b)) = part.split_once("->") {
            let from = if a.trim().is_empty() { 0 } else { PHASE_NAMES.iter().position(|(n, _)| Some(*n) == phase_name(a)).ok_or_else(|| bad(format!("阶段 {a}")))? };
            let to = if b.trim().is_empty() { PHASE_NAMES.len() - 1 } else { PHASE_NAMES.iter().position(|(n, _)| Some(*n) == phase_name(b)).ok_or_else(|| bad(format!("阶段 {b}")))? };
            out.extend(PHASE_NAMES[from..=to.max(from)].iter().map(|(n, _)| *n));
            continue;
        }
        out.push(phase_name(part).ok_or_else(|| bad(format!("阶段 {part}")))?);
    }
    if count.is_some() && !s.split(',').any(|x| x.trim() == "Main") {
        return Err(bad("PhaseCount 只认行动阶段"));
    }
    Ok(out.join(","))
}

/// 步骤名 → 步骤（已展开的写法）。
pub fn step_of(s: &str) -> Option<Step> {
    let n = phase_name(s)?;
    PHASE_NAMES.iter().find(|(x, _)| *x == n).map(|(_, st)| *st)
}

/// 步骤写法 → 步骤表。
pub fn parse_steps(s: &str) -> Result<Vec<Step>, Unsupported> {
    expand_phases(s, None)?.split(',').map(|x| step_of(x).ok_or_else(|| bad(format!("阶段 {x}")))).collect()
}

/// 这条触发要不要由这里编译模式。
pub fn trigger_wants(name: &str) -> bool {
    matches!(name, "CommitCrime" | "RolledDie" | "RolledDieOnce" | "DayTimeChanges" | "DamageAll" | "ManaExpend" | "FlippedCoin" | "FlippedCoinOnce" | "Exiled" | "TurnBegin") || crate::card::trigger::modes::wants(name)
}

pub fn compile_trigger_mode(name: &str, p: &mut Params) -> Result<TriggerMode, Unsupported> {
    let valid = |p: &mut Params, key: &str| p.take(key).map(|v| ValidExpr::parse(&v)).transpose();
    let t = match name {
        "CommitCrime" => TrxTrigger::CommitCrime { player: valid(p, "ValidPlayer")? },
        "RolledDie" | "RolledDieOnce" => {
            let visit_attractions = p.flag("RolledToVisitAttractions");
            let has_valid_sa = p.take("ValidSA").is_some();
            let invert_sa = p.flag("InvertValidSA");
            let sa_only = has_valid_sa && !invert_sa;
            let non_sa_only = has_valid_sa && invert_sa;
            let result = match p.take("ValidResult") {
                None => None,
                Some(r) if r == "Highest" => Some(DieResult::Highest),
                Some(r) => match Cmp::parse_with_number(&r) {
                    Some((c, n)) => Some(DieResult::Cmp(c, n)),
                    None => Some(DieResult::Any(r.split(',').map(|x| x.trim().parse().map_err(|_| bad(format!("ValidResult {r}")))).collect::<Result<_, _>>()?)),
                },
            };
            let sides = p.take("ValidSides").map(|s| s.parse().map_err(|_| bad(format!("ValidSides {s}")))).transpose()?;
            let number = p.take("Number").map(|s| s.parse().map_err(|_| bad(format!("Number {s}")))).transpose()?;
            // 「自然掷出」：我们没有改掷骰结果的效果，掷出来的都是自然的
            p.take("Natural");
            TrxTrigger::RolledDie { player: valid(p, "ValidPlayer")?, result, sides, number, once: name == "RolledDieOnce", visit_attractions, sa_only, non_sa_only }
        }
        "DayTimeChanges" => TrxTrigger::DayTimeChanges,
        "DamageAll" => {
            let combat = match p.take("CombatDamage").as_deref() {
                None => None,
                Some("True") => Some(true),
                Some("False") => Some(false),
                Some(x) => return Err(bad(format!("CombatDamage {x}"))),
            };
            TrxTrigger::DamageAll { source: valid(p, "ValidSource")?, target: valid(p, "ValidTarget")?, combat }
        }
        "ManaExpend" => {
            let n = p.take("Amount").ok_or_else(|| bad("耗用缺数量"))?;
            TrxTrigger::ManaExpend { player: valid(p, "Player")?, amount: n.parse().map_err(|_| bad(format!("耗用 {n}")))? }
        }
        "FlippedCoin" | "FlippedCoinOnce" => {
            let win = match p.take("ValidResult").as_deref() {
                None => None,
                Some("Win") => Some(true),
                Some("Lose") => Some(false),
                Some(x) => return Err(bad(format!("翻硬币结果 {x}"))),
            };
            TrxTrigger::FlippedCoin { player: valid(p, "ValidPlayer")?, win, once: name == "FlippedCoinOnce" }
        }
        // 被放逐＝进放逐区的换区
        "Exiled" => {
            return Ok(TriggerMode::ChangesZone {
                origin: crate::card::ability::parse_zones_opt(p.take("Origin"))?,
                destination: Some(vec![crate::state::Zone::Exile]),
                valid: valid(p, "ValidCard")?,
            });
        }
        // 回合开始＝重置步骤开始
        "TurnBegin" => return Ok(TriggerMode::Phase { steps: vec![Step::Untap], player: valid(p, "ValidPlayer")? }),
        other if crate::card::trigger::modes::wants(other) => return crate::card::trigger::modes::compile(other, p),
        other => return Err(bad(format!("触发 {other}"))),
    };
    Ok(TriggerMode::Trx(Box::new(t)))
}

/// 通用触发参数：认得的取走，变成条件（并进插入式条件）或 TrxExt 里的检查。
pub fn take_extras(p: &mut Params, mode: &str, svars: &BTreeMap<String, String>) -> Result<(Vec<Condition>, TrxExt), Unsupported> {
    let mut conds: Vec<Condition> = Vec::new();
    let mut ext = TrxExt::default();
    let valid = |p: &mut Params, key: &str| p.take(key).map(|v| ValidExpr::parse(&v)).transpose();
    ext.while_paying = match (mode, p.take("WhileKeyword").as_deref()) {
        (_, None) => None,
        ("Sacrificed", Some("Spell.withEmerge")) => Some(PayingFor::Emerge),
        ("Exiled", Some("Ability.Craft")) => Some(PayingFor::Craft),
        (_, Some(x)) => return Err(bad(format!("触发 {mode} 的 WhileKeyword {x}"))),
    };
    if mode == "Taps" && p.flag("Teamwork") {
        ext.while_paying = Some(PayingFor::Teamwork);
    }
    if matches!(mode, "DiscardedAll" | "BecomesTargetOnce" | "FacesDilemma") {
        ext.random = p.flag("Random");
    }
    if mode == "BecomesTargetOnce" {
        ext.cause_card = valid(p, "ValidCause")?;
    }
    if mode == "Attacks" {
        ext.attack_different = p.flag("AttackDifferentPlayers");
    }
    ext.first_of_each = valid(p, "\u{1}FirstOfEach")?;
    if mode == "Scry" {
        ext.scry_to_bottom = p.flag("ToBottom");
    }
    if mode == "SpellCast" {
        ext.snow_color_spent = p.flag("SnowSpentForCardsColor");
    }
    if mode == "DamageDealtOnce" {
        if let Some(c) = p.take("AtLeastOneInstance") {
            ext.instance_amount = Some(Cmp::parse_with_number(&c).ok_or_else(|| bad(format!("AtLeastOneInstance {c}")))?);
        }
    }
    if mode == "DamageDone" && p.peek("TargetRelativeToCause") == Some("Creature.targetedBy") && p.peek("ValidCause") == Some("Spell.numTargets EQ1") {
        p.take("TargetRelativeToCause");
        p.take("ValidCause");
        ext.single_target_hit = true;
    }
    // 第二个出现条件
    if let Some(v) = p.take("IsPresent2") {
        let mut q = Params::parse(&format!("IsPresent$ {v}"))?;
        if let Some(z) = p.take("PresentZone2") {
            q.map_insert("PresentZone", &z);
        }
        if let Some(c) = p.take("PresentCompare2") {
            q.map_insert("PresentCompare", &c);
        }
        if let Some(c) = crate::card::ability::take_static_condition(&mut q, svars)? {
            conds.push(c);
        }
    }
    // 第三、四个 CheckSVar
    for (k, c) in [("CheckThirdSVar", "ThirdSVarCompare"), ("CheckFourthSVar", "FourthSVarCompare")] {
        if let Some(v) = p.take(k) {
            let (cmp, rhs) = crate::card::count::turn_stats::parse_cmp(&p.take(c).unwrap_or_else(|| "GE1".into()), svars)?;
            conds.push(crate::card::count::turn_stats::compare(Amount::parse(&v, svars)?, cmp, rhs));
        }
    }
    match p.take("Revolt").as_deref() {
        None => {}
        Some("True") => conds.push(flag_cond("Revolt", true, svars)?),
        Some("None") | Some("False") => conds.push(flag_cond("Revolt", false, svars)?),
        Some(x) => return Err(bad(format!("Revolt {x}"))),
    }
    if p.flag("Blessing") {
        conds.push(Condition::Kw(crate::card::keyword::rare::KwCond::Blessing));
    }
    match p.take("Adamant").as_deref() {
        None => {}
        Some("Any") => conds.push(Condition::Trx(Box::new(TrxCond::AdamantAny))),
        Some(a) => return Err(bad(format!("Adamant {a}"))),
    }
    if let (Some(who), Some(amt)) = (p.peek("LifeTotal").map(str::to_string), p.peek("LifeAmount").map(str::to_string)) {
        p.take("LifeTotal");
        p.take("LifeAmount");
        let active = match who.as_str() {
            "You" => false,
            "ActivePlayer" => true,
            x => return Err(bad(format!("LifeTotal {x}"))),
        };
        let (cmp, rhs) = crate::card::count::turn_stats::parse_cmp(&amt, svars)?;
        conds.push(Condition::Trx(Box::new(TrxCond::Life { active, cmp, rhs })));
    }
    if p.flag("APlayerHasMoreLifeThanEachOther") {
        conds.push(Condition::Trx(Box::new(TrxCond::MostLifeUnique)));
    }
    if p.flag("APlayerHasMostCardsInHand") {
        conds.push(Condition::Trx(Box::new(TrxCond::MostCardsUnique)));
    }
    // 在这些步骤里才起作用（替代效果的 ActivePhases$）
    if let Some(ph) = p.take("ActivePhases") {
        conds.push(Condition::Trx(Box::new(TrxCond::Steps(parse_steps(&ph)?))));
    }
    // 触发区写成 ActiveZones$ Battlefield 的，就是默认
    if mode != "Replacement" && p.peek("ActiveZones") == Some("Battlefield") {
        p.take("ActiveZones");
    }
    if p.flag("NotPlayerTurn") {
        conds.push(Condition::NotYourTurn);
    }
    if p.flag("FirstCombat") {
        conds.push(Condition::Trx(Box::new(TrxCond::FirstCombat)));
    }
    if p.flag("FirstUpkeep") {
        conds.push(Condition::Trx(Box::new(TrxCond::FirstUpkeep)));
    }
    if p.flag("FirstUpkeepThisGame") {
        conds.push(Condition::Trx(Box::new(TrxCond::FirstUpkeepOfGame)));
    }
    if p.flag("DefendingPlayerPoisoned") {
        conds.push(Condition::Trx(Box::new(TrxCond::DefendingPoisoned)));
    }
    for (k, spent) in [("ManaSpent", true), ("ManaNotSpent", false)] {
        if let Some(c) = p.take(k) {
            let color = crate::mana::Color::from_symbol(&c).ok_or_else(|| bad(format!("{k} {c}")))?;
            conds.push(Condition::Trx(Box::new(TrxCond::ManaSpent { color: color.index(), spent })));
        }
    }
    if let Some(c) = p.take("ConditionYouCastThisTurn") {
        let (cmp, n) = Cmp::parse_with_number(&c).ok_or_else(|| bad(format!("ConditionYouCastThisTurn {c}")))?;
        conds.push(Condition::Trx(Box::new(TrxCond::CastThisTurn(cmp, n))));
    }
    if let Some(c) = p.take("CheckOnTriggeredCard") {
        let (v, cmp) = c.split_once(' ').ok_or_else(|| bad(format!("CheckOnTriggeredCard {c}")))?;
        let (cmp, n) = Cmp::parse_with_number(cmp.trim()).ok_or_else(|| bad(format!("CheckOnTriggeredCard {c}")))?;
        conds.push(Condition::Trx(Box::new(TrxCond::OnTriggered { amount: Amount::parse(v.trim(), svars)?, cmp, rhs: n })));
    }
    // 非阶段触发的 Phase$ 是「在这些步骤里」
    if mode != "Phase" {
        if let Some(ph) = p.take("Phase") {
            conds.push(Condition::Trx(Box::new(TrxCond::Steps(parse_steps(&ph)?))));
        }
    }
    ext.one_off = p.flag("OneOff");
    ext.resolved_limit = p.take("ResolvedLimit").map(|n| n.parse().map_err(|_| bad(format!("ResolvedLimit {n}")))).transpose()?;
    ext.game_limit = p.take("GameActivationLimit").map(|n| n.parse().map_err(|_| bad(format!("GameActivationLimit {n}")))).transpose()?;
    // n 次恩赐（boon）：这条触发一共只触发 n 次
    if let Some(n) = p.take("BoonAmount") {
        if ext.game_limit.is_some() {
            return Err(bad("BoonAmount 又有 GameActivationLimit"));
        }
        ext.game_limit = Some(n.parse().map_err(|_| bad(format!("BoonAmount {n}")))?);
    }
    if first_time_mode(mode) {
        ext.first_time = p.flag("FirstTime");
    }
    if matches!(mode, "Drawn" | "Discarded" | "Taps" | "CounterRemoved") {
        ext.player = valid(p, "ValidPlayer")?;
    }
    // 「每当你横置……」：横置它的是谁的咒语、异能或费用（宣告进攻自己横置的不算谁横置的）
    if mode == "Taps" && ext.player.is_none() {
        ext.player = valid(p, "ValidActivatingPlayer")?;
    }
    if matches!(mode, "DamageDone" | "DamageDoneOnce") {
        if let Some(a) = p.take("DamageAmount") {
            let (cmp, rhs) = if let Some(c) = a.strip_suffix("TargetToughness") {
                // 与受伤者的防御力比
                let cmp = Cmp::parse(c).ok_or_else(|| bad(format!("DamageAmount {a}")))?;
                (cmp, Amount::parse("TriggeredTarget$CardToughness", svars)?)
            } else {
                crate::card::count::turn_stats::parse_cmp(&a, svars)?
            };
            ext.amount = Some((cmp, rhs));
        }
        // 由触发它的伤害来源的操控者操控：来源就是自己时就是默认
        if p.peek("TriggerController") == Some("TriggeredSourceController") && p.peek("ValidSource") == Some("Card.Self") {
            p.take("TriggerController");
        }
        if p.take("TargetRelativeToSource").as_deref() == Some("Player.CardOwner") {
            ext.target_is_source_owner = true;
        }
    }
    // 「一个或数个地不是被下出来而进场」（`ValidCause$ LandAbility | InvertValidCause$ True`）
    if mode == "ChangesZoneAll" && p.peek("ValidCause") == Some("LandAbility") && p.peek("InvertValidCause") == Some("True") {
        p.take("ValidCause");
        p.take("InvertValidCause");
        ext.not_played = true;
    }
    if matches!(mode, "Discarded" | "DiscardedAll" | "ChangesZone" | "ChangesZoneAll" | "Countered" | "TurnFaceUp") {
        if let Some(c) = p.take("ValidCause") {
            ext.cause_player = Some(cause_player(&c)?);
        }
    }
    if mode == "Blocks" {
        ext.blocked = valid(p, "ValidBlocked")?;
    }
    if matches!(mode, "SpellCast" | "SpellCastOrCopy") {
        let mut filters = Vec::new();
        for k in ["ValidSA", "ValidSAonCard"] {
            if let Some(v) = p.take(k) {
                filters.push(spell_filter(&v, svars)?);
            }
        }
        if p.flag("NoColoredMana") {
            filters.push(SpellFilter { alts: vec![vec![SpellProp::NoColoredMana]] });
        }
        if p.flag("HasXManaCost") {
            filters.push(SpellFilter { alts: vec![vec![SpellProp::HasX]] });
        }
        ext.spell = match filters.len() {
            0 => None,
            1 => filters.pop(),
            // 几个都要成立：两两组合
            _ => {
                let mut acc = filters.remove(0);
                for f in filters {
                    acc.alts = acc.alts.iter().flat_map(|a| f.alts.iter().map(move |b| a.iter().cloned().chain(b.iter().cloned()).collect())).collect();
                }
                Some(acc)
            }
        };
    }
    if matches!(mode, "CounterAdded" | "CounterAddedOnce") {
        if let Some(c) = p.take("TrxCounterAmount") {
            ext.counter_amount = Some(Cmp::parse_with_number(&c).ok_or_else(|| bad(format!("CounterAmount {c}")))?);
        }
        if let Some(s) = p.take("TrxCounterSource") {
            ext.cause_player = Some(ValidExpr::parse(&s)?);
        }
    }
    if mode == "Drawn" {
        if let Some(v) = p.take("FirstCardInDrawStep") {
            ext.first_in_draw_step = Some(v.eq_ignore_ascii_case("true"));
        }
        // 「亮出你每回合抓的第一张牌」：亮出只影响显示
        p.take("ForReveal");
    }
    if mode == "BecomesTarget" {
        ext.valiant = p.flag("Valiant");
    }
    if mode == "Taps" && p.peek("Attacker").is_some() {
        match p.take("Attacker").as_deref() {
            Some("False") => ext.not_attacking_tap = true,
            x => return Err(bad(format!("Attacker {x:?}"))),
        }
    }
    if mode == "Sacrificed" {
        // 牺牲触发上的 Origin／Destination 是 Forge 脚本里没用的残留
        p.take("Origin");
        p.take("Destination");
    }
    if mode == "LandPlayed" {
        ext.origin = crate::card::ability::parse_zones_opt(p.take("Origin"))?;
        ext.not_first_land = p.flag("NotFirstLand");
        ext.player = valid(p, "ValidActivatingPlayer")?;
    }
    if mode == "ChangesController" {
        ext.original_controller = valid(p, "ValidOriginalController")?;
    }
    ext.controller_from = match p.take("TriggerController").as_deref() {
        None => None,
        Some("TriggeredCardController") => Some(CtlFrom::TriggeredCard),
        Some("TriggeredPlayer") => Some(CtlFrom::TriggeredPlayer),
        Some("TriggeredOriginalController") => Some(CtlFrom::OriginalController),
        Some(x) => return Err(bad(format!("TriggerController {x}"))),
    };
    if mode == "CounterRemoved" {
        ext.new_counter_amount = p.take("NewCounterAmount").map(|n| n.parse().map_err(|_| bad(format!("NewCounterAmount {n}")))).transpose()?;
    }
    if mode == "Attacks" {
        ext.first_attack = p.flag("FirstAttack");
    }
    if matches!(mode, "SpellCast" | "SpellCastOrCopy") {
        ext.single_target = p.flag("IsSingleTarget");
        ext.can_target_other = valid(p, "CanTargetOtherCondition")?;
    }
    if mode == "Shuffled" {
        ext.from_effect = p.flag("ShuffleFromEffect");
        ext.by_self = p.flag("ShuffleBySelfControlled");
    }
    if mode == "AttackerUnblocked" {
        ext.defender = valid(p, "ValidDefender")?;
    }
    if mode == "ChangesZone" {
        ext.not_this_ability = p.flag("NotThisAbility");
    }
    if mode == "TapsForMana" {
        match p.take("Produced").as_deref() {
            None => {}
            Some("C") => ext.produced_colorless = true,
            Some("ChosenColor") => ext.produced_chosen = true,
            Some(x) => return Err(bad(format!("TapsForMana 的 Produced {x}"))),
        }
    }
    if mode == "LifeGained" && p.peek("Spell") == Some("True") {
        p.take("Spell");
        ext.life_from_spell = Some(ValidExpr::parse(&p.take("ValidSource").unwrap_or_else(|| "Card".into()))?);
    }
    if mode == "AttackerBlockedByCreature" {
        ext.blocker = valid(p, "ValidBlocked")?;
    }
    if mode == "AttackerBlocked" {
        if let Some(c) = p.take("ValidBlockerAmount") {
            ext.blocker_amount = Some(Cmp::parse_with_number(&c).ok_or_else(|| bad(format!("ValidBlockerAmount {c}")))?);
        }
    }
    if mode == "LifeLost" {
        if let Some(a) = p.take("LifeAmount") {
            ext.amount = Some(crate::card::count::turn_stats::parse_cmp(&a, svars)?);
        }
        if let Some(c) = p.take("ValidCause") {
            ext.cause_player = Some(cause_player(&c)?);
        }
    }
    Ok((conds, ext))
}

fn first_time_mode(mode: &str) -> bool {
    matches!(
        mode,
        "LifeGained" | "LifeLost" | "Cycled" | "Surveil" | "Scry" | "CounterAddedOnce" | "DamageDoneOnce" | "DiscardedAll" | "ChangesZoneAll" | "BecomesTarget" | "Taps" | "CounterTypeAddedAll" | "Investigated"
    )
}

/// `Count$<名>.1.0` 这类条件取值为 1 才成立。
fn flag_cond(name: &str, want: bool, svars: &BTreeMap<String, String>) -> Result<Condition, Unsupported> {
    let a = Amount::parse(&format!("Count${name}.1.0"), svars)?;
    Ok(Condition::Compare { amount: a, cmp: Cmp::Eq, n: want as i32 })
}

/// `SpellAbility.OppCtrl` / `SpellAbility.YouCtrl` → 做这件事的咒语或异能的操控者。
fn cause_player(c: &str) -> Result<ValidExpr, Unsupported> {
    Ok(ValidExpr::parse(match c {
        "SpellAbility.OppCtrl" | "Spell.OppCtrl" => "Opponent",
        "SpellAbility.YouCtrl" | "Spell.YouCtrl" => "You",
        x => return Err(bad(format!("ValidCause {x}"))),
    })?)
}

/// `Spell.ManaSpent GE4`、`Spell.ManaFromTreasure`、`Spell.Creature+sharesNameWith YourGraveyard`……
fn spell_filter(v: &str, svars: &BTreeMap<String, String>) -> Result<SpellFilter, Unsupported> {
    let mut alts = Vec::new();
    for alt in v.split(',') {
        let alt = alt.trim();
        // 开头直接是类别（`Instant.singleTarget`、`Equipment`）：当成 `Spell.类别+…`
        let owned;
        let alt = if alt.starts_with("Spell") {
            alt
        } else {
            let (head, rest) = alt.split_once('.').unwrap_or((alt, ""));
            if !(is_type_word(head) || ValidExpr::parse(head).is_ok_and(|v| v.alts.len() == 1 && matches!(v.alts[0].base, crate::card::filter::valid::Base::Subtype(_)))) {
                return Err(bad(format!("咒语筛选 {alt}")));
            }
            owned = if rest.is_empty() { format!("Spell.{head}") } else { format!("Spell.{head}+{rest}") };
            owned.as_str()
        };
        let rest = match alt.strip_prefix("Spell") {
            Some("") => {
                alts.push(vec![]);
                continue;
            }
            Some(r) => r.strip_prefix('.').ok_or_else(|| bad(format!("咒语筛选 {alt}")))?,
            None => return Err(bad(format!("咒语筛选 {alt}"))),
        };
        let mut props = Vec::new();
        if let Some(m) = rest.strip_prefix("ManaSpent ") {
            let (cmp, rhs) = crate::card::count::turn_stats::parse_cmp(m.trim(), svars)?;
            props.push(SpellProp::ManaSpent(cmp, rhs));
        } else {
            let mut card_props: Vec<&str> = Vec::new();
            for part in rest.split('+') {
                match part {
                    "ManaFromTreasure" => props.push(SpellProp::ManaFromTreasure),
                    "ManaFromCard.StrictlySelf" => props.push(SpellProp::ManaFromSelf),
                    "ManaSpentBy Player.Other" => props.push(SpellProp::ManaSpentByOther),
                    "Kicked" => props.push(SpellProp::Kicked),
                    "Teamwork" => props.push(SpellProp::Teamwork),
                    // 凭来源的「你可以施放」许可施放的：是那张牌的施放记录（card::filter::players_defined 的 CastSa）
                    "MayPlaySource" => card_props.push("CastSa Spell.MayPlaySource"),
                    "Warp" => card_props.push("CastSa Spell.Warp"),
                    "singleTarget" => props.push(SpellProp::NumTargets(Cmp::Eq, 1)),
                    "Modal" => props.push(SpellProp::Modal),
                    "YouDontOwn" => props.push(SpellProp::CasterDoesntOwn),
                    p if p.starts_with("numTargets ") => {
                        let (c, n) = Cmp::parse_with_number(&p["numTargets ".len()..]).ok_or_else(|| bad(format!("咒语筛选 {p}")))?;
                        props.push(SpellProp::NumTargets(c, n))
                    }
                    p if p.starts_with("ManaFromCreature_") => props.push(SpellProp::ManaFromCreature(p["ManaFromCreature_".len()..].parse().map_err(|_| bad(format!("咒语筛选 {p}")))?)),
                    p => card_props.push(p),
                }
            }
            if !card_props.is_empty() {
                // 余下的是那张牌自己的筛选：第一段可以是类别
                let first = card_props[0];
                let text = if is_type_word(first) {
                    let rest = &card_props[1..];
                    if rest.is_empty() {
                        first.to_string()
                    } else {
                        format!("{first}.{}", rest.join("+"))
                    }
                } else {
                    format!("Card.{}", card_props.join("+"))
                };
                props.push(SpellProp::Card(ValidExpr::parse(&text)?));
            }
        }
        alts.push(props);
    }
    Ok(SpellFilter { alts })
}

fn is_type_word(w: &str) -> bool {
    matches!(w, "Creature" | "Instant" | "Sorcery" | "Artifact" | "Enchantment" | "Planeswalker" | "Land" | "Battle" | "Permanent" | "Card")
}
