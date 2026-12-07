//! 616.1 替代效果的先后：同一件事有两个以上替代效果可套时，由受影响的牌手（或受影响物件的操控者）排先后。
//!
//! 「哪些替代效果适用」由 replacement/mod.rs 列出（`replacement_order_candidates`）；
//! 这里只管问、收答案、记下选定的顺序（`kw.repl_order`，套用时按它走，这一步做完清掉）。
//! 用「选项」模式：选项是各个替代效果的来源，要全部选上，点选的先后就是套用的先后。

use crate::card::ability::Node;
use crate::decision::{Action, Decision, EngineError, Opt, Purpose};
use crate::state::{Game, StackItem};

impl Game {
    /// 616.1：这个节点要做的事如果有两个以上替代效果可套，先问受影响方按什么顺序。
    /// 返回要问的问题；答过（或不用问）返回 None。
    pub(crate) fn replacement_order_gate(&mut self, node: &Node, item: &StackItem, answer: &mut Option<Action>) -> Result<Option<Decision>, EngineError> {
        if self.kw.repl_order.is_some() {
            return Ok(None);
        }
        let Some((chooser, sources)) = self.replacement_order_candidates(node, item) else { return Ok(None) };
        match answer.take() {
            Some(Action::PickOptions { picks }) => {
                if picks.len() != sources.len() {
                    return Err(EngineError::Illegal("要把每个替代效果都排上顺序".into()));
                }
                self.kw.repl_order = Some(picks.iter().map(|&i| sources[i]).collect());
                Ok(None)
            }
            Some(a) => {
                *answer = Some(a);
                Err(EngineError::Illegal("要先选替代效果的顺序".into()))
            }
            None => {
                let n = sources.len();
                Ok(Some(Decision::PickOptions {
                    player: chooser,
                    source: Some(item.source),
                    purpose: Purpose::ReplacementOrder,
                    options: sources.into_iter().map(Opt::Source).collect(),
                    min: n,
                    max: n,
                }))
            }
        }
    }

}
