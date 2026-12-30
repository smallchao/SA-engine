//! 替代效果里要问人的（「改为从牌库顶三张里挑一张」「改为牺牲一个树林，否则进坟场」「你可以改为……」）。
//!
//! 替代发生在事件中途：要问人的那段异能当场执行，问题在事件进行到一半时问（crate::suspend 的回放）。
//! 这段异能执行期间，这条替代效果仍算「正在套用」，它自己移动那张牌、照常抓牌时不会再套一次（616.5）。
//! 立即生效（不用堆叠）的触发要问人时（法术力触发选颜色、「你可以」）排在这里，开一次不上堆叠的结算紧接着问。

use std::sync::Arc;

use crate::card::trigger::params::TrxEffect;
use crate::card::Ability;
use crate::decision::{Action, Decision, EngineError};
use crate::ids::{ObjectId, PlayerId};
use crate::resolve::NodeResult;
use crate::state::{Game, Resolving, StackItem, Target, TriggerCtx};

/// 排着等问的替代异能。
#[derive(Clone, Debug)]
pub(crate) struct Deferred {
    pub source: ObjectId,
    /// 哪条替代效果（None：立即生效的触发要问人，见 crate::triggers）
    pub index: Option<usize>,
    /// 「你可以」：先问要不要
    pub optional: bool,
    pub controller: PlayerId,
    pub ability: Arc<Ability>,
    pub ctx: TriggerCtx,
}

impl Game {
    /// 执行一条「改为……」的替代异能：不用问人就当场做完，要问人就排到手头的结算之后。
    pub(crate) fn trx_run_replacement(&mut self, ab: &Ability, source: ObjectId, index: usize, controller: PlayerId, ctx: TriggerCtx) {
        self.replacing.push((source, index));
        if ab.needs_decisions() {
            // 要问人：就在事件中途问（crate::suspend）
            let outer = self.trx.active_repl.replace((source, index));
            self.exec_asking(Arc::new(ab.clone()), source, controller, ctx, false);
            self.trx.active_repl = outer;
        } else {
            self.exec_sync(ab, source, controller, ctx);
        }
        self.replacing.pop();
    }

    /// run() 里手头没有结算时调用：上一段排着的替代异能结算完了就把它从「正在套用」里拿掉；
    /// 还有排着的就开一次结算来问。开了返回 true。
    pub(crate) fn trx_start_deferred(&mut self) -> bool {
        if let Some(k) = self.trx.active_repl.take() {
            if let Some(pos) = self.replacing.iter().rposition(|x| *x == k) {
                self.replacing.remove(pos);
            }
        }
        if self.trx.deferred.is_empty() {
            return false;
        }
        let d = self.trx.deferred.remove(0);
        if let Some(index) = d.index {
            self.replacing.push((d.source, index));
            self.trx.active_repl = Some((d.source, index));
        }
        let item = StackItem { card: None, source: d.source, controller: d.controller, ability: Some(d.ability), targets: vec![], x: self.obj(d.source).x, kicked: self.obj(d.source).kicked, ctx: d.ctx, optional: d.optional };
        self.resolving = Some(Resolving { item, next: 0, optional_answered: false, lki_targets: None, intervening: None, gate_held: None });
        self.progress = 0;
        self.node_confirmed = false;
        true
    }

    pub(crate) fn exec_trx(&mut self, e: &TrxEffect, item: &StackItem, answer: Option<Action>) -> Result<NodeResult, EngineError> {
        match e {
            TrxEffect::MayReplace { who, skip } => {
                let p = self.who(who, item).into_iter().find_map(|t| match t {
                    Target::Player(p) => Some(p),
                    Target::Object(o) => Some(self.obj(o).controller),
                });
                let Some(p) = p else { return Ok(NodeResult::Done) };
                let yes = match answer {
                    Some(Action::PickOptions { picks }) => picks == [0],
                    Some(a) => return Err(EngineError::Illegal(format!("要回答是否改为，不能 {a:?}"))),
                    None => return Ok(NodeResult::Need(Decision::yes_no(p, item.source))),
                };
                if !yes {
                    self.trx_jump(Some(*skip));
                }
            }
            TrxEffect::JumpEnd => self.trx_jump(None),
            TrxEffect::Proceed => self.trx.proceed = true,
            TrxEffect::ReplacedTokens => {
                let key = self.trx.active_repl;
                if let Some(pos) = self.trx.replaced_tokens.iter().position(|e| Some(e.0) == key) {
                    let (_, owner, def, n) = self.trx.replaced_tokens.remove(pos);
                    let batch = self.begin_token_batch();
                    for _ in 0..n {
                        if self.create_token(owner, def.clone(), false).is_none() { break }
                    }
                    self.end_token_batch(batch);
                }
            }
            TrxEffect::Did(what) => self.trx_mechanic(*what, item.controller, None, 0),
            TrxEffect::Championed => {
                let by = item.source;
                let exiled: Vec<ObjectId> = self.memory(by).map(|m| m.remembered.iter().filter_map(|t| if let Target::Object(o) = t { Some(*o) } else { None }).collect()).unwrap_or_default();
                for card in exiled {
                    self.emit(crate::events::Event::Championed { card, by });
                }
            }
            TrxEffect::Emit(what) => {
                let src = item.source;
                if self.is_on_battlefield(src) {
                    let ctl = self.obj(src).controller;
                    self.trx_mechanic(*what, ctl, Some(src), 0);
                }
            }
        }
        Ok(NodeResult::Done)
    }

    /// 跳过后面 n 个节点（None＝其余全部）；结算器做完这个节点还会再加一。
    fn trx_jump(&mut self, n: Option<usize>) {
        if let Some(r) = self.resolving.as_mut() {
            let total = r.item.ability.as_ref().map_or(0, |a| a.nodes.len());
            r.next = match n {
                Some(k) => (r.next + k).min(total),
                None => total,
            };
        }
    }
}
