//! 一行起动式异能（`AB$ …`）的编译：卡面 `A:` 行与「获得异能」（AddAbility$）共用。法术力异能另成一类。

pub mod limits;


use std::collections::BTreeMap;

use serde::Serialize;

use crate::card::ability::{self, Ability, Condition, ManaProduce};
use crate::card::cost::Cost;
use crate::card::script::Params;
use crate::card::statics::StaticAbility;
use crate::card::trigger::TriggerDef;
use crate::card::filter::valid::ValidExpr;
use crate::card::{Activated, ManaAbility, Unsupported};
use crate::state::Zone;

/// 法术力异能的附加定义。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct ManaExt {
    /// 产完法术力接着做的事（痛苦地：对你造成 1 点伤害）
    pub then: Option<Ability>,
    /// 接着做的事要问人（占卜、选颜色）：不等别人拿优先权就马上问（crate::casting::mana_produce）
    pub then_asks: bool,
    /// 这条异能本身产的那几点只在条件成立时才产（「如果你本回合下过地，改为加 {B}」）；附带效果自有条件
    pub produce_if: Option<Condition>,
    /// 这份法术力只能用来施放符合的咒语
    pub restrict: Option<ValidExpr>,
    /// 起动条件（「只有你操控沼泽或山脉时才能起动」）
    pub condition: Option<Condition>,
    /// 产出数量是变量（起动时取值，见 Game::finalize_mana）
    pub amount: Option<ability::Amount>,
    /// 每回合最多起动几次（`ActivationLimit$ n`）
    pub per_turn: Option<u32>,
    /// 用尽（exhaust）：这个对象的这条异能只能起动一次
    pub exhaust: bool,
    /// 「加 {W} 或一点所选颜色的法术力」（`Combo W Chosen`）：产出另加上选过的颜色（crate::casting::mana_produce）
    pub or_chosen: bool,
    /// 只能在法术时机起动
    pub sorcery: bool,
    /// 「只能如同瞬间般起动」：只在有优先权时起动，付费途中不能起动（狮眼钻，605.3a 的例外）
    pub instant_speed: bool,
    /// 在手里或坟场起动的（灵魂向导）；None＝战场
    pub zone: Option<crate::state::Zone>,
    /// 「当这份法术力被用来施放……时」的触发（`TriggersWhenSpent$`，crate::casting::variable_costs）
    pub spent_trigger: Option<Box<TriggerDef>>,
    /// 用这份法术力施放符合的咒语时给它的附带好处（带指示物进场、不能被反击、获得关键字）
    pub riders: Vec<crate::card::cost::parts::ManaRider>,
    /// 每位牌手都加（`Defined$ Player`）：起动者以外的每位牌手也加一份
    pub each_player: bool,
    /// 只能在这些步骤起动（`ActivationPhases$`）
    pub steps: Option<Vec<crate::state::Step>>,
    /// 任何牌手都能起动，但只在他自己的回合（`Activator$ Player | PlayerTurn$ True`，Mana Cache）
    pub anyone_own_turn: bool,
    /// 产的是付费时挑的那张牌能产的（牺牲的、重置的地）：挑牌时只挑能产所选颜色的
    pub reflect_paid: bool,
    /// 「选一种颜色，加一点那色」：产的颜色记成来源选过的颜色，接着做的事（「它变成那色」）按它来
    pub note_color: bool,
    /// 产量随所选颜色变（尼克索斯的献力「加等同于你对该色献力的那色法术力」）：五色（W U B R G）各自的产量算式
    pub amount_by_color: Option<Vec<ability::Amount>>,
    /// 上面那份此刻的取值（Game::finalize_mana 填）：起动时按选的颜色取，付费规划按它挑颜色
    pub color_amounts: Option<[u32; 5]>,
    /// 「展示你手里任意张符合的牌，每展示一张加 n 点」：(能展示的牌, n)。产量按手里能展示的张数算上限，
    /// 起动时问展示哪几张（Game::reveal_for_mana）
    pub reveal: Option<(ValidExpr, u32)>,
    /// 起动后要做的整条异能（选牌手、掷骰、掷硬币、除非任一牌手付费……），产多少由它当场定（produce 是 `Special Script`）。
    /// 结果事先不知道（随机、看别人付不付），自动付费不拿它
    pub script: Option<Ability>,
    /// `then` 最前面几个节点是同一串符号里第一点之后的那几点（「加 {W}{U}{B}{R}{G}」的 {U}{B}{R}{G}）：
    /// 也是这条异能产的法术力，「产几倍」的替代要一起乘（Game::replace_mana_ability）
    pub extra_symbols: u32,
}

/// 第 6 层赋予的异能（「获得……」）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum Granted {
    Activated(Activated),
    Mana(ManaAbility),
    Trigger(TriggerDef),
    Static(StaticAbility),
    /// 替代效果（「所有裂片妖有『如果这个永久物将被置入坟场……』」），规则层见 Game::repls
    Replacement(crate::card::ReplacementDef),
}

pub enum AbilityLine {
    Activated(Activated),
    Mana(ManaAbility),
}

/// SVar:X 的写法在起动前就能算出值（压印的牌、记住的牌、一般计数），不靠起动时选的目标或付费挑的牌。
fn x_known_before_activation(body: &str) -> bool {
    let head_ok = ["Count$", "Imprinted$", "Remembered$"].iter().any(|h| body.starts_with(h));
    head_ok && !body.contains("xPaid") && !body.contains("Targeted") && !body.contains("Chosen")
}

/// 编译一行 `AB$ …`。
pub fn compile_ability_line(line: &str, svars: &BTreeMap<String, String>) -> Result<AbilityLine, Unsupported> {
    let mut p = Params::parse(line)?;
    // 「静态异能」（`ST$`）：不用堆叠，付完费立刻生效（像特殊动作，116.2）；「你可以……」本来就是你选的起动
    let no_stack = match p.take("ST") {
        Some(api) => {
            p.map_insert("AB", &api);
            p.take("Optional");
            p.take("DiscardMessage");
            p.take("InstantSpeed");
            true
        }
        None => false,
    };
    let api = p.peek("AB").ok_or_else(|| Unsupported(format!("异能 {line}")))?.to_string();
    let mut cost = Cost::parse(&p.take("Cost").ok_or_else(|| Unsupported("起动式异能缺 Cost".into()))?)?;
    // 费用里掷骰（`RollDice<1/8/X>`）：掷出的数就是这条异能的 X，脚本不再另写 SVar:X
    let dice_svars;
    let svars = if !svars.contains_key("X") && cost.parts.iter().any(|c| matches!(c, crate::card::CostPart::More(crate::card::cost::parts::MorePart::RollDice { .. }))) {
        let mut m = svars.clone();
        m.insert("X".into(), "Count$xPaid".into());
        dice_svars = m;
        &dice_svars
    } else {
        svars
    };
    // 「费用里每点法术力都可以改为横置一个你的生物来付」
    if p.flag("TapCreaturesForMana") {
        cost.parts.push(crate::card::CostPart::More(crate::card::cost::parts::MorePart::TapCreatures));
    }
    // 「只能用选定颜色的法术力起动」
    match p.take("ManaRestriction").as_deref() {
        None => {}
        Some("ChosenColor") => cost.parts.push(crate::card::CostPart::More(crate::card::cost::parts::MorePart::OnlyChosenColor)),
        Some(r) => return Err(Unsupported(format!("ManaRestriction {r}"))),
    }
    // 「这个异能每有……就多付 {1}」
    if let Some(v) = p.take("RaiseCost") {
        cost.parts.push(crate::card::CostPart::More(crate::card::cost::parts::MorePart::RaiseGeneric(ability::Amount::parse(&v, svars)?)));
    }
    // 「只能在你可以施放瞬间的时机起动」就是起动式异能本来的时机（602.2）；
    // 法术力异能却不一样：平时付费途中也能起动（605.3a），有这句就只能在有优先权时起动（狮眼钻）
    let instant_speed = p.peek("InstantSpeed") == Some("True");
    if instant_speed {
        p.take("InstantSpeed");
    }
    // 「X 至少是 n」（`XMin$`）与费用里写的 XMin 同一回事
    if let Some(n) = p.take("XMin") {
        cost.parts.push(crate::card::cost::CostPart::MinX(n.trim().parse().map_err(|_| Unsupported(format!("XMin {n}")))?));
    }
    // 「X 只能用某色法术力付」（card/effects/flow_rare.rs）
    if let Some(xc) = p.take("XColor") {
        cost.mana.x_colors = crate::card::effects::flow_rare::x_colors(&xc)?;
    }
    // 「一种这些永久物能产的法术力」（ManaReflected），见 card/effects/variants.rs
    if api == "ManaReflected" && p.peek("Planeswalker").is_none() {
        return crate::card::effects::variants::reflected_mana(&mut p, cost, svars).map(AbilityLine::Mana);
    }
    // 「选一种颜色，加一点那色……」（ChooseColor 接 Produced$ Chosen 的 Mana）：也是法术力异能（605.1a），
    // 选色就是选产哪色；数量随所选颜色变的（尼克索斯的献力：等同于你对该色的献力）五色各编一份算式，起动时按选的颜色取
    let mut note_color = false;
    let mut amount_by_color: Option<Vec<ability::Amount>> = None;
    if api == "ChooseColor" && p.peek("Planeswalker").is_none() && matches!(p.peek("Defined"), None | Some("You")) && !targets_in_chain(&p, svars) {
        let sub = p.peek("SubAbility").and_then(|s| svars.get(s)).and_then(|b| Params::parse(b).ok());
        if let Some(mut q) = sub.filter(|q| q.peek("DB") == Some("Mana") && q.peek("Produced") == Some("Chosen")) {
            // 子异能上的 Cost$ Forge 也不看；除此之外还有别的参数（「除非任一牌手付 {1}」）就不这样改写
            let next = q.take("SubAbility");
            for k in ["DB", "Produced", "Cost"] {
                q.take(k);
            }
            let by_color = match q.take("Amount") {
                None => Some(None),
                Some(v) => amounts_by_chosen_color(&v, svars).map(Some),
            };
            if let (Some(by_color), true) = (by_color, q.finish("选色的法术力").is_ok()) {
                amount_by_color = by_color;
                p.take("Defined");
                p.map_insert("AB", "Mana");
                p.map_insert("Produced", "Any");
                p.take("SubAbility");
                if let Some(next) = next {
                    p.map_insert("SubAbility", &next);
                }
                note_color = true;
            }
        }
    }
    // 「展示你手里任意张符合的牌，每展示一张加几点」（金属工匠、萨塞隆传言者）：也是法术力异能（605.1a），
    // 展示哪几张在起动时选（Game::reveal_for_mana）
    let mut reveal: Option<(ValidExpr, u32)> = None;
    if api == "Reveal" && p.peek("Planeswalker").is_none() && !targets_in_chain(&p, svars) {
        if let Some((valid, per, sub)) = reveal_mana_shape(&p, svars) {
            for k in ["RevealValid", "AnyNumber", "RememberRevealed", "Defined"] {
                p.take(k);
            }
            p.map_insert("AB", "Mana");
            p.take("SubAbility");
            let mut q = sub;
            p.map_insert("Produced", &q.take("Produced").unwrap_or_default());
            if let Some(r) = q.take("RestrictValid") {
                p.map_insert("RestrictValid", &r);
            }
            // 后面只是清掉记下的展示牌：展示的牌这里不记，用不着
            if let Some(next) = q.take("SubAbility").filter(|n| !svars.get(n).is_some_and(|b| only_clears_remembered(b))) {
                p.map_insert("SubAbility", &next);
            }
            reveal = Some((valid, per));
        }
    }
    let api = if note_color || reveal.is_some() { "Mana".to_string() } else { api };
    // 费用里有要起动者宣告的 X（「横置 X 个你未横置的衍生物：加 X 点」，繁根教的哈珠儿）：法术力异能的路子没有宣告 X 这一步，
    // 整条会被判付不起、永远点不了。改走起动式异能：起动时宣告 X、挑横置的衍生物，结算加 X 点
    let announced_x = cost.parts.iter().any(|c| matches!(c, crate::card::CostPart::Scaled { n: Some(ability::Amount::X), .. }));
    // 忠诚异能、取目标的产法术力异能都不是法术力异能，要用堆叠（605.1a）
    if api == "Mana" && !announced_x && p.peek("Planeswalker").is_none() && !targets_in_chain(&p, svars) {
        p.take("AB");
        let mut produced = p.take("Produced").ok_or_else(|| Unsupported("Mana 缺 Produced".into()))?;
        let mut ext = ManaExt { note_color, amount_by_color, reveal, ..ManaExt::default() };
        // Paliano 的脚本把说明文字错写在 Condition$ 里（不是条件）
        if produced == "Combo NotedColors" && p.peek("Condition").is_some_and(|c| c.starts_with("Add one mana")) {
            p.take("Condition");
        }
        // 产法术力本身的条件（ConditionCheckSVar$ 这类写在效果上的条件）
        ext.produce_if = ability::take_condition(&mut p, svars)?;
        // `Combo W Chosen`：选过的颜色起动时再并进来
        if let Some(rest) = produced.strip_prefix("Combo ").and_then(|r| r.strip_suffix(" Chosen")) {
            ext.or_chosen = true;
            produced = if rest.split_whitespace().count() == 1 { rest.to_string() } else { format!("Combo {rest}") };
        }
        // 「加 X 点 G 或 X 点 W」：只选一种颜色，Each 就是数量
        let single_color = p.peek("Each").is_some();
        if let Some(e) = p.take("Each") {
            if p.peek("Amount").is_some() || produced == "Combo AnyDifferent" {
                return Err(Unsupported(format!("法术力异能的 Each 与 Amount {produced}")));
            }
            p.map_insert("Amount", &e);
        }
        let amount: u32 = match p.take("Amount") {
            None => 1,
            Some(v) => match v.parse() {
                Ok(n) => n,
                Err(_) => {
                    ext.amount = Some(ability::Amount::parse(&v, svars).map_err(|_| Unsupported(format!("产出数量 {v}")))?);
                    0
                }
            },
        };
        // 「加 {C}{C}」：同一种符号写了几遍就是产几点；「加 {B}{R}」：第一点是这条异能产的，其余几点作为附带效果加进池
        // （要数这条异能一共产哪几点一律用 ManaAbility::symbols）
        let mut amount = amount;
        let (produce, extra) = match ManaProduce::parse_multi(&produced) {
            Some(mut list) if ext.amount.is_none() && list.iter().all(|m| *m == list[0]) => {
                amount *= list.len() as u32;
                (list.swap_remove(0), vec![])
            }
            Some(mut list) => {
                let first = list.remove(0);
                (first, list)
            }
            // 「加 {W}{W}、{W}{U} 或 {U}{U}」（滤色地）、「加 X 点，{R} 与／或 {G} 任意组合」：数量是 Amount 给的就能混着加
            None if !single_color && (amount != 1 || ext.amount.is_some()) => (ManaProduce::parse(&produced)?.into_combo(), vec![]),
            None => (ManaProduce::parse(&produced)?, vec![]),
        };
        if matches!(&produce, ManaProduce::Special(s) if **s == crate::casting::mana_produce::SpecialMana::EnchantedCost) {
            return Err(Unsupported(format!("法术力异能产 {produced}")));
        }
        if ext.amount.is_some() && !extra.is_empty() {
            return Err(Unsupported(format!("产出数量 {produced}")));
        }
        ext.extra_symbols = extra.len() as u32;
        let mut then_nodes: Vec<ability::Node> = extra
            .into_iter()
            .map(|m| ability::Node { effect: ability::Effect::AddMana { produce: m, amount: ability::Amount::Fixed(amount as i32), to: None }, condition: ext.produce_if.clone(), optional: false })
            .collect();
        if let Some(sub) = p.take("SubAbility") {
            let body = svars.get(&sub).ok_or_else(|| Unsupported(format!("找不到子异能 {sub}")))?;
            let ab = ability::compile(body, svars)?;
            // 要问人的：不用堆叠，但也要等产完法术力这一下做完才问；取目标的就不是法术力异能了（605.1a，前面已分走）
            if !crate::card::cost::parts::mana_then_ok(&ab) {
                if !ab.slots.is_empty() || ab.modes.is_some() {
                    return Err(Unsupported("法术力异能的附带效果要做选择".into()));
                }
                ext.then_asks = true;
            }
            then_nodes.extend(ab.nodes);
        }
        if !then_nodes.is_empty() {
            ext.then = Some(Ability { slots: vec![], nodes: then_nodes, modes: None });
        }
        if let Some(v) = p.take("RestrictValid") {
            ext.restrict = Some(crate::card::filter::players_defined::parse_restrict(&v)?);
        }
        // 「任何牌手都可以起动，但只在他自己的回合」：这里的「回合」是起动者的，不是操控者的
        if p.peek("Activator") == Some("Player") && p.peek("PlayerTurn") == Some("True") {
            p.take("Activator");
            p.take("PlayerTurn");
            ext.anyone_own_turn = true;
        }
        ext.condition = crate::card::keyword::additions::take_trigger_condition(&mut p, svars)?;
        if let Some(n) = p.take("ActivationLimit") {
            ext.per_turn = Some(n.parse().map_err(|_| Unsupported(format!("法术力异能的起动次数 {n}")))?);
        }
        ext.exhaust = p.flag("Exhaust");
        // 「加给你」就是默认；「每位牌手各加」：附带加的几色也加给每位牌手
        match p.peek("Defined") {
            Some("You") => {
                p.take("Defined");
            }
            Some("Player") => {
                p.take("Defined");
                ext.each_player = true;
                if let Some(t) = ext.then.as_mut() {
                    for n in t.nodes.iter_mut() {
                        if let ability::Effect::AddMana { to: to @ None, .. } = &mut n.effect {
                            *to = Some(ability::Who::Defined(ability::Defined::EachPlayer));
                        }
                    }
                }
            }
            _ => {}
        }
        // 起动的时机与区域（card/cost/parts.rs）
        crate::card::cost::parts::take_mana_timing(&mut p, &mut ext)?;
        ext.instant_speed |= instant_speed;
        crate::card::cost::parts::take_spent_trigger(&mut p, svars, &mut ext)?;
        ext.riders = crate::card::cost::parts::take_mana_riders(&mut p, svars)?;
        p.finish("法术力异能")?;
        return Ok(AbilityLine::Mana(ManaAbility { cost, produce, amount, ext }));
    }
    let sorcery_speed = p.flag("SorcerySpeed");
    let pw_marked = p.flag("Planeswalker");
    // 预报（702.57）：只能在你的维持步骤、从手上展示它来起动，每回合一次
    let forecast = p.flag("Forecast");
    if forecast {
        if p.peek("ActivationZone").is_some() || p.peek("ActivationPhases").is_some() {
            return Err(Unsupported("预报又写了起动区域".into()));
        }
        p.map_insert("ActivationZone", "Hand");
        p.map_insert("ActivationPhases", "Upkeep");
        p.map_insert("PlayerTurn", "True");
        p.map_insert("ActivationLimit", "1");
    }
    p.take("Ultimate");
    // 谁可以起动、减费、夸耀、预报……（card/effects/params.rs）
    let mut fxp_act = crate::card::effects::params::take_act(&mut p, svars)?;
    if no_stack {
        fxp_act.get_or_insert_with(Default::default).no_stack = true;
    }
    // 起动限制（步骤、条件、第一次战斗、次数），见 card/activated/limits.rs
    let mut restrict = crate::card::activated::limits::take_restrictions(&mut p, svars)?.unwrap_or_default();
    // 起动时宣告的值、X 的上限（card/cost/announce.rs）
    crate::card::cost::announce::take_announce(&mut p, svars, cost.mana.x > 0, &mut cost.parts, &mut restrict)?;
    // 「{X}，{T}：……X 是那张牌的法术力值」（原型通道、灵魂铸场、精英奥术师、巫毒娃娃）：X 不由起动者选，
    // 起动前就按 SVar 算定。只认起动前就有值的写法；按目标、按付费时牺牲／展示的牌算的（`Targeted$`、`Revealed$`）另走付费流程
    if cost.mana.x > 0 && restrict.x_is.is_none() && svars.get("X").is_some_and(|b| x_known_before_activation(b.trim())) {
        restrict.x_is = Some(ability::Amount::parse("X", svars)?);
    }
    let restrict =(restrict != Default::default()).then_some(restrict);
    let once_per_turn = match p.take("ActivationLimit").as_deref() {
        None => false,
        Some("1") => true,
        Some(n) => return Err(Unsupported(format!("起动次数 {n}"))),
    };
    let zone = match p.take("ActivationZone").as_deref() {
        None | Some("Battlefield") => Zone::Battlefield,
        Some("Hand") => Zone::Hand,
        Some("Graveyard") => Zone::Graveyard,
        // 先锋化身、命令区里的指挥官（crate::seat）
        Some("Command") => Zone::Command,
        // 放逐区里起动的（巨型加尔加顿、激流元素）
        Some("Exile") => Zone::Exile,
        // 这张咒语在堆叠上时起动的（闪电风暴）
        Some("Stack") => Zone::Stack,
        Some(z) => return Err(Unsupported(format!("起动区域 {z}"))),
    };
    // 不取目标、可能产法术力、不是忠诚异能的其余起动式异能（选牌手、放指示物、掷骰、掷硬币、除非任一牌手付费……）
    // 也是法术力异能（605.1a）：整条起动时当场做完，不用堆叠（Game::run_mana_script）
    let mana_script = api != "Mana" && !pw_marked && zone == Zone::Battlefield && restrict.is_none() && fxp_act.is_none() && cost.mana.x == 0 && chain_adds_mana(&p, svars) && !chain_targets(&p, svars);
    // 模式起动式异能：起动时选模式（700.2），见 Game::activation_mode_sets
    let ab = crate::card::effects::params::attach_act(crate::card::activated::limits::attach(ability::compile_params(p, svars)?, restrict), fxp_act);
    // 不用堆叠的就地做完；中途要问人（选牌、付费）的由 exec_asking_item 当场问，取目标、选模式的不行
    if no_stack && (!ab.slots.is_empty() || ab.modes.is_some()) {
        return Err(Unsupported("静态异能（ST）要做选择".into()));
    }
    let act = Activated { cost, ability: ab, sorcery_speed, zone, once_per_turn };
    // 忠诚异能就是费用里有忠诚符号的（606.3）；标了却没有的是没读懂
    if pw_marked != act.is_loyalty() {
        return Err(Unsupported("忠诚异能的费用".into()));
    }
    if mana_script && !act.is_loyalty() && act.ability.slots.is_empty() && act.ability.modes.is_none() {
        let ext = ManaExt { script: Some(act.ability), sorcery: act.sorcery_speed, per_turn: act.once_per_turn.then_some(1), ..ManaExt::default() };
        return Ok(AbilityLine::Mana(ManaAbility { cost: act.cost, produce: ManaProduce::Special(Box::new(crate::casting::mana_produce::SpecialMana::Script)), amount: 0, ext }));
    }
    Ok(AbilityLine::Activated(act))
}

/// 「数量随所选颜色变」的产量（`Amount$ X`，`SVar:X:Count$Devotion.Chosen`）：把「所选颜色」依次换成五色各编一份（W U B R G）。
/// 数量不提所选颜色的也照样五份（一样的）。编不出来返回 None（不改写成法术力异能）。
fn amounts_by_chosen_color(v: &str, svars: &BTreeMap<String, String>) -> Option<Vec<ability::Amount>> {
    let expr = svars.get(v.trim()).cloned().unwrap_or_else(|| v.trim().to_string());
    crate::mana::Color::ALL.into_iter().map(|c| ability::Amount::parse(&expr.replace("Chosen", c.word()), svars).ok()).collect()
}

/// `AB$ Reveal | RevealValid$ … | AnyNumber$ True | RememberRevealed$ True | SubAbility$ 加法术力`，
/// 加的数量是「展示的张数」（`Remembered$Amount`，可带 `/Twice`、`/Times.n`）：返回 (能展示的牌, 每张几点, 加法术力那一行)。
fn reveal_mana_shape(p: &Params, svars: &BTreeMap<String, String>) -> Option<(ValidExpr, u32, Params)> {
    if p.peek("AnyNumber") != Some("True") || p.peek("RememberRevealed") != Some("True") || !matches!(p.peek("Defined"), None | Some("You")) {
        return None;
    }
    // 只认这几个参数：多出来的（随机展示、展示别处的）不是这一类
    if !only_keys(p, &["AB", "Cost", "RevealValid", "AnyNumber", "RememberRevealed", "Defined", "SubAbility", "PrecostDesc"]) {
        return None;
    }
    let valid = ValidExpr::parse(p.peek("RevealValid")?).ok()?;
    let sub = Params::parse(svars.get(p.peek("SubAbility")?)?).ok()?;
    if sub.peek("DB") != Some("Mana") || !only_keys(&sub, &["DB", "Produced", "Amount", "RestrictValid", "SubAbility"]) {
        return None;
    }
    let produced = sub.peek("Produced")?;
    if !(produced == "C" || crate::mana::Color::from_symbol(produced).is_some()) {
        return None;
    }
    let amount = sub.peek("Amount")?;
    let expr = svars.get(amount).map(String::as_str).unwrap_or(amount).trim();
    let per = match expr.strip_prefix("Remembered$Amount")? {
        "" => 1,
        "/Twice" => 2,
        rest => rest.strip_prefix("/Times.")?.parse().ok()?,
    };
    Some((valid, per, sub))
}

/// 这一行只是清掉记下的牌（`DB$ Cleanup | ClearRemembered$ True`），后面没有别的。
fn only_clears_remembered(body: &str) -> bool {
    Params::parse(body).is_ok_and(|q| q.peek("DB") == Some("Cleanup") && q.peek("ClearRemembered") == Some("True") && only_keys(&q, &["DB", "ClearRemembered"]))
}

/// 除了这几个参数（和只管提示的）没有别的。
fn only_keys(p: &Params, keys: &[&str]) -> bool {
    let mut rest = p.clone();
    for k in keys {
        rest.take(k);
    }
    rest.finish("").is_ok()
}

/// 这条异能连同它引用的全部子异能（`SubAbility$`、`WinSubAbility$`、`ResultSubAbilities$ 1:A,2:B`……）的每一行。
fn chain_lines(p: &Params, svars: &BTreeMap<String, String>) -> Vec<String> {
    let mut out = vec![p.to_line()];
    let mut seen: Vec<String> = Vec::new();
    let mut i = 0;
    while i < out.len() && out.len() < 64 {
        let line = out[i].clone();
        i += 1;
        for part in line.split('|') {
            let Some((k, v)) = part.split_once('$') else { continue };
            let k = k.trim();
            if !(k.ends_with("SubAbility") || k.ends_with("SubAbilities")) {
                continue;
            }
            for name in v.split(',').map(|n| n.rsplit(':').next().unwrap_or(n).trim()) {
                if let Some(body) = svars.get(name).filter(|_| !seen.iter().any(|s| s == name)) {
                    seen.push(name.to_string());
                    out.push(body.clone());
                }
            }
        }
    }
    out
}

/// 这条异能（连同各种子异能）有没有加法术力。
fn chain_adds_mana(p: &Params, svars: &BTreeMap<String, String>) -> bool {
    chain_lines(p, svars).iter().skip(1).any(|l| Params::parse(l).is_ok_and(|q| q.peek("DB") == Some("Mana")))
}

/// 这条异能（连同各种子异能）有没有取目标。
fn chain_targets(p: &Params, svars: &BTreeMap<String, String>) -> bool {
    chain_lines(p, svars).iter().any(|l| l.contains("ValidTgts$") || l.contains("TgtPrompt$") || l.contains("TargetType$"))
}

/// 这条异能（连同子异能）有没有取目标。
fn targets_in_chain(p: &Params, svars: &BTreeMap<String, String>) -> bool {
    if p.peek("ValidTgts").is_some() {
        return true;
    }
    let mut sub = p.peek("SubAbility").map(str::to_string);
    for _ in 0..16 {
        let Some(line) = sub.as_ref().and_then(|s| svars.get(s)) else { return false };
        let Ok(q) = Params::parse(line) else { return false };
        if q.peek("ValidTgts").is_some() {
            return true;
        }
        sub = q.peek("SubAbility").map(str::to_string);
    }
    false
}

/// 「也可以在另一个区起动」（AdditionalActivationZone$）：拆成两条，各在一个区起动。
/// 牌同一时刻只在一个区，两条合起来就是「在这两个区都能起动」。
pub(crate) fn split_extra_zones(lines: Vec<String>) -> Vec<String> {
    let mut out = Vec::new();
    for l in lines {
        let parts: Vec<&str> = l.split('|').map(str::trim).collect();
        let extra = parts.iter().find_map(|p| p.strip_prefix("AdditionalActivationZone$").map(str::trim));
        let base = parts.iter().find_map(|p| p.strip_prefix("ActivationZone$").map(str::trim));
        match (extra, base) {
            (Some(z), Some(_)) => {
                let keep: Vec<&str> = parts.iter().copied().filter(|p| !p.starts_with("AdditionalActivationZone$")).collect();
                let first = keep.join(" | ");
                let second = keep.iter().map(|p| if p.starts_with("ActivationZone$") { format!("ActivationZone$ {z}") } else { p.to_string() }).collect::<Vec<_>>().join(" | ");
                out.push(first);
                out.push(second);
            }
            _ => out.push(l),
        }
    }
    out
}

/// 「获得异能」的几项：`AddAbility$ A & B`、`AddTrigger$ T`、`AddStaticAbility$ S`（值是 SVar 名）。
pub fn take_granted(p: &mut Params, svars: &BTreeMap<String, String>) -> Result<Vec<Granted>, Unsupported> {
    let mut out = Vec::new();
    let names = |v: String| v.split('&').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect::<Vec<_>>();
    let body = |n: &str| svars.get(n).cloned().ok_or_else(|| Unsupported(format!("找不到 {n}")));
    if let Some(v) = p.take("AddAbility") {
        for n in names(v) {
            out.push(match compile_ability_line(&body(&n)?, svars)? {
                AbilityLine::Activated(a) => Granted::Activated(a),
                AbilityLine::Mana(m) => Granted::Mana(m),
            });
        }
    }
    if let Some(v) = p.take("AddTrigger") {
        for n in names(v) {
            out.push(Granted::Trigger(TriggerDef::compile(&body(&n)?, svars)?));
        }
    }
    if let Some(v) = p.take("AddReplacementEffect") {
        for n in names(v) {
            out.push(Granted::Replacement(crate::card::ReplacementDef::compile(&body(&n)?, svars)?));
        }
    }
    if let Some(v) = p.take("AddStaticAbility") {
        for n in names(v) {
            // 赋予的静态能力里的 ConvertedManaCost 指得到它的那张牌的法术力值（Bludgeon Brawl）
            let text = if svars.contains_key("ConvertedManaCost") { body(&n)? } else { body(&n)?.replace("$ ConvertedManaCost", "$ Count$CardManaCost") };
            for s in StaticAbility::compile(&text, svars)? {
                // 赋予的持续效果在第 6 层之后再收集（statics/layers.rs），控制权那层够不着
                crate::card::statics::restrictions::check_granted_continuous(&s)?;
                out.push(Granted::Static(s));
            }
        }
    }
    if !out.is_empty() {
        // 赋予的异能用到的 SVar 已经在编译时从这张牌的 SVar 里取到了
        p.take("AddSVar");
    }
    Ok(out)
}
