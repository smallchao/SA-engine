//! 事件进行到一半要问人：替代效果、伤害、步骤／回合开始、奔流、宣告阻挡、ST$ 静态异能……这些路径同步执行，停不下来。
//!
//! 做法是回放。引擎确定，同一局面加同一串回答，结果一字不差：
//! 一次推进（提交、开局）走到某处要问人时，[`Game::mid_ask`] 记下问题和那一刻的局面，本次余下的部分照默认往下走完、整个丢掉；
//! 局面停在提问那一刻（界面看到的就是事件做到一半的样子），待决问题就是它。
//! 回答后回到这次推进之前的局面，带着已有的回答把同一个动作重做一遍：走到同一处直接取回答接着做，
//! 又遇到新问题就再停一次。这样替代效果的选择在事件发生的当下就问，不用排到结算之后。

use std::sync::Arc;

use crate::card::Ability;
use crate::decision::{check_answer, Action, Decision, EngineError};
use crate::events::Event;
use crate::ids::{ObjectId, PlayerId};
use crate::state::{Game, Resolving, StackItem, Step, TriggerCtx};

/// 一次推进是怎么开始的（回放时照做一遍）。
#[derive(Clone, Debug)]
pub(crate) enum Op {
    Submit(PlayerId, Action),
    Start(PlayerId, usize),
    StartAt(u32, PlayerId, Step),
    /// 开发者动作（crate::dev）
    Dev(crate::dev::DevOp),
}

#[derive(Clone, Debug, Default)]
pub(crate) struct MidState {
    /// 正在等的问题；这时的局面是提问那一刻的样子，只给人看，不往下推进
    question: Option<Decision>,
    /// 回放的起点：这次推进之前的局面，和推进它的那个动作
    base: Option<Box<(Game, Op)>>,
    /// 已经答过的，按提问先后
    answers: Vec<Action>,
    /// 这一遍回放用到第几个回答
    cursor: usize,
    /// 这一遍里遇到的第一个还没回答的问题，和那一刻的局面
    hit: Option<Box<(Decision, Game)>>,
    /// 之前停下时已经交出去的事件条数（回放会重新发一遍，要跳过）
    delivered: usize,
    /// 回放时回答用不上（语义不合法）
    bad: Option<String>,
    /// 等别人回答时认输的牌手：这件事做完再离局
    conceded: Vec<PlayerId>,
    /// 正在当场执行几层异能（[`Game::exec_asking`]）
    inline: u32,
}

impl Game {
    /// 有个中途的问题还没回答（试算里遇到就放弃这条路）。
    pub(crate) fn mid_pending(&self) -> bool {
        self.mid.hit.is_some()
    }

    /// 事件中途要人回答。回放时有回答就直接给；没有就记下问题、返回 None：调用处照默认（不做可选的那件事）往下走，
    /// 这一遍的结果最后会被丢掉。
    pub(crate) fn mid_ask(&mut self, d: Decision) -> Option<Action> {
        if self.mid.hit.is_some() {
            return None;
        }
        if let Some(a) = self.mid.answers.get(self.mid.cursor).cloned() {
            self.mid.cursor += 1;
            // 摆出来给他挑的牌，问的时候他就看到了
            let shown = self.for_decider(d);
            self.knowledge_on_answer(&shown);
            return Some(a);
        }
        // 给人看的是提问那一刻的局面：先按层重算一遍特征值（事件做到一半时还没刷新）。
        // 这份只用来显示和提问，回答后照样从起点回放，不影响结果
        let mut at = self.clone();
        at.mid = MidState::default();
        // 刷新顺带发的事件不交出去（回放时按条数跳过已交出的，多出来会错位）
        let n = at.events.len();
        at.refresh();
        at.events.truncate(n);
        self.mid.hit = Some(Box::new((d, at)));
        None
    }

    /// 「你可以……」：中途问是否。没有回答（要停下来问）时当作否。
    pub(crate) fn mid_yes(&mut self, player: PlayerId, source: ObjectId) -> bool {
        matches!(self.mid_ask(Decision::yes_no(player, source)), Some(Action::PickOptions { picks }) if picks == [0])
    }

    /// 多人局里由 `chooser` 从这些牌手里选一位（「一位对手」「进攻哪位对手」）：只有一位就不问；
    /// 要停下来问时先按第一位往下走（这一遍会被丢掉）。
    pub(crate) fn mid_pick_player(&mut self, chooser: PlayerId, source: Option<ObjectId>, options: Vec<PlayerId>) -> Option<PlayerId> {
        if options.len() <= 1 {
            return options.first().copied();
        }
        let d = Decision::PickOptions {
            player: chooser,
            source,
            purpose: crate::decision::Purpose::ChoosePlayer,
            options: options.iter().map(|&p| crate::decision::Opt::Player(p)).collect(),
            min: 1,
            max: 1,
        };
        match self.mid_ask(d) {
            Some(Action::PickOptions { picks }) => picks.first().and_then(|&i| options.get(i)).copied().or(options.first().copied()),
            _ => options.first().copied(),
        }
    }

    /// 508.4：进场即进攻且未指定进攻对象时，由 `chooser` 从所有合法防御者（各对手、对手操控的鹏洛客、
    /// 对手守护的战役）中任选一个。只有一个可选防御者时不问；要停下来问时先按第一个往下走（这一遍会被丢掉）。
    pub(crate) fn mid_pick_defender(&mut self, chooser: PlayerId, source: Option<ObjectId>) -> Option<crate::state::Target> {
        let options = self.attack_defenders(chooser);
        if options.len() <= 1 {
            return options.first().copied();
        }
        let d = Decision::PickTargets {
            player: chooser,
            source,
            purpose: crate::decision::Purpose::AttackDefender,
            options: options.clone(),
            min: 1,
            max: 1,
        };
        match self.mid_ask(d) {
            Some(Action::PickTargets { targets }) => targets.first().copied().filter(|t| options.contains(t)).or_else(|| options.first().copied()),
            _ => options.first().copied(),
        }
    }

    /// 回放时发现回答用不上：这次回答整个退回。
    pub(crate) fn mid_reject(&mut self, why: String) {
        if self.mid.bad.is_none() {
            self.mid.bad = Some(why);
        }
    }

    /// 这一遍已经遇到要停下来问的问题了（主循环据此停手）。
    pub(crate) fn mid_halted(&self) -> bool {
        self.mid.hit.is_some()
    }

    /// 正在当场执行异能：手头的「结算」只是借来的，做完不发「已结算」、不给优先权。
    pub(crate) fn mid_inline(&self) -> bool {
        self.mid.inline > 0
    }

    /// 正在等的中途问题。
    pub(crate) fn mid_question(&self) -> Option<&Decision> {
        self.mid.question.as_ref()
    }

    /// 等别人回答中途问题时有人认输：记下，这件事做完再离局。
    pub(crate) fn mid_concede_later(&mut self, p: PlayerId) {
        if !self.mid.conceded.contains(&p) {
            self.mid.conceded.push(p);
        }
    }

    /// 一次推进做完：途中有人要回答就停在提问那一刻，否则收尾。返回这次交出去的事件。
    pub(crate) fn mid_settle(&mut self, base: Game, op: Op) -> Vec<Event> {
        let Some(hit) = self.mid.hit.take() else {
            let skip = self.mid.delivered;
            let conceded = std::mem::take(&mut self.mid.conceded);
            self.mid = MidState::default();
            let mut out = std::mem::take(&mut self.events);
            out.drain(..skip.min(out.len()));
            if !conceded.is_empty() {
                for p in conceded {
                    if !self.player(p).lost {
                        self.lose(p);
                    }
                }
                self.run();
                // 认输后的推进里又要问人：按默认答（已经照默认走完了）
                self.mid.hit = None;
                out.append(&mut self.events);
            }
            return out;
        };
        let (question, mut shown) = *hit;
        let delivered = self.mid.delivered;
        let out: Vec<Event> = std::mem::take(&mut shown.events).into_iter().skip(delivered).collect();
        shown.mid = MidState {
            question: Some(question),
            base: Some(Box::new((base, op))),
            answers: std::mem::take(&mut self.mid.answers),
            delivered: delivered + out.len(),
            conceded: std::mem::take(&mut self.mid.conceded),
            ..MidState::default()
        };
        let d = shown.pending();
        shown.knowledge_on_answer(&d);
        *self = shown;
        out
    }

    /// 回答中途的问题：回到推进之前，带着全部回答重做一遍。
    pub(crate) fn mid_answer(&mut self, player: PlayerId, action: Action) -> Result<Vec<Event>, EngineError> {
        let Some(q) = self.mid.question.clone() else { return Err(EngineError::Illegal("没有等人回答的中途问题".into())) };
        if self.pending().player() != Some(player) {
            return Err(EngineError::NotYourDecision);
        }
        check_answer(&q, &action)?;
        let backup = self.clone();
        let mut mid = std::mem::take(&mut self.mid);
        let Some(b) = mid.base.take() else { return Err(EngineError::Illegal("中途问题缺回放起点".into())) };
        let (base, op) = *b;
        mid.answers.push(action);
        *self = base.clone();
        self.mid = MidState { answers: mid.answers, delivered: mid.delivered, conceded: mid.conceded, ..MidState::default() };
        let replay = match &op {
            Op::Submit(p, a) => self.apply(*p, a.clone()).map(|_| self.run()),
            Op::Start(first, n) => {
                self.start_inner(*first, *n);
                Ok(())
            }
            Op::StartAt(turn, active, step) => {
                self.start_at_inner(*turn, *active, *step);
                Ok(())
            }
            Op::Dev(op) => self.dev_apply(op).map(|_| self.run()),
        };
        if let Err(e) = replay {
            *self = backup;
            return Err(e);
        }
        if let Some(why) = self.mid.bad.take() {
            *self = backup;
            return Err(EngineError::Illegal(why));
        }
        Ok(self.mid_settle(base, op))
    }

    /// 当场执行一条异能（替代效果的「改为……」、进场时的选择、ST$ 静态异能），要问人就在事件中途问（[`Game::mid_ask`]）。
    /// 借用结算状态机逐个节点地做，所以和上堆叠结算的异能是同一套执行；做完把手头那次结算原样还回去。
    /// `optional`：先问控制者要不要做。做完了返回 true；中途停下来等人（这一遍要作废）返回 false。
    pub(crate) fn exec_asking(&mut self, ab: Arc<Ability>, source: ObjectId, controller: PlayerId, ctx: TriggerCtx, optional: bool) -> bool {
        let item = StackItem { card: None, source, controller, ability: Some(ab), targets: vec![], x: self.obj(source).x, kicked: self.obj(source).kicked, ctx, optional };
        self.exec_asking_item(item)
    }

    /// 同上，堆叠项由调用处给（起动时宣告的 X……）。
    pub(crate) fn exec_asking_item(&mut self, item: StackItem) -> bool {
        let source = item.source;
        let outer = self.resolving.replace(Resolving { item, next: 0, optional_answered: false, lki_targets: None, intervening: None, gate_held: None });
        let saved = (self.progress, self.node_confirmed, self.priority, self.awaiting.take(), self.kw.repl_order.take(), self.kw.opening_active, self.kw.gate.take());
        self.progress = 0;
        self.node_confirmed = false;
        self.kw.opening_active = false;
        self.track.acting.push(source);
        self.mid.inline += 1;
        let mut answer = None;
        let mut done = false;
        for _ in 0..1000 {
            if let Err(e) = self.continue_resolution(answer.take()) {
                self.mid_reject(e.to_string());
                break;
            }
            if self.resolving.is_none() {
                done = true;
                break;
            }
            let Some(d) = self.awaiting.take() else { break };
            match self.mid_ask(d) {
                Some(a) => answer = Some(a),
                None => break,
            }
        }
        self.mid.inline -= 1;
        self.track.acting.pop();
        self.resolving = outer;
        (self.progress, self.node_confirmed, self.priority, self.awaiting, self.kw.repl_order, self.kw.opening_active, self.kw.gate) = saved;
        done
    }
}
