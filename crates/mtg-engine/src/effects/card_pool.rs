//! 游戏外的牌：按牌名拿定义、从全卡池随机造牌（Momir、Jhoira 化身、按说出的牌名复制……）。
//! 牌来自比赛层开局装进局面的卡牌库（db::CardLibrary）；脚本里写死的牌名在读牌时已随来源读好（衍生物表）。
//! 随机只用 self.rng，候选池排好了序，同一个种子抽到同一张。

use std::sync::Arc;

use crate::card::{CardDef, ValidExpr, Who};
use crate::ids::{ObjectId, PlayerId};
use crate::state::{Game, StackItem, Target};

impl Game {
    /// 给 AI、界面用：召现挑牌时亮出的那个牌名的定义（按正在问的来源取）。
    pub fn outside_card_def(&self, src: ObjectId, name: &str) -> Option<Arc<CardDef>> {
        self.outside_card(src, name)
    }

    /// 按牌名拿一张游戏外的牌：先看来源随身读好的（脚本里写死的牌名），再问卡牌库。没有或引擎读不懂为 None。
    pub(crate) fn outside_card(&self, src: ObjectId, name: &str) -> Option<Arc<CardDef>> {
        if let Some(d) = self.token_def(src, crate::card::effects::params::card_token(name)).as_ref() {
            return Some(d.clone());
        }
        self.card_library.as_ref()?.get(name)
    }

    /// 从模拟器支持范围内的全卡池随机抽 `n` 张符合约束的牌（不重复；引擎读不懂的跳过、换一张）。
    /// 约束里要看局面的部分（「法术力值等于 X」）按来源 `src` 算。没装卡牌库时抽不到。
    pub(crate) fn random_outside_cards(&mut self, valid: &ValidExpr, n: usize, src: ObjectId, you: PlayerId) -> Vec<Arc<CardDef>> {
        let Some(lib) = self.card_library.clone() else { return vec![] };
        let mut cands: Vec<&String> = lib.index.pool.iter().filter(|name| self.name_fits(Some(valid), name, Some((src, you)))).collect();
        let mut out = Vec::new();
        while out.len() < n && !cands.is_empty() {
            let i = self.rng.below(cands.len() as u64) as usize;
            let name = cands.swap_remove(i);
            if let Some(d) = lib.get(name) {
                out.push(d);
            }
        }
        out
    }

    /// 产生这些牌的衍生物复制品（每张 `each` 份，经产生衍生物的替代）：归 `controller`（默认这一项的操控者），
    /// 有 `attach_to` 就贴到它身上（装备、灵气的复制品）。
    pub(crate) fn copy_tokens_of(&mut self, defs: &[Arc<CardDef>], each: i32, controller: Option<&Who>, tapped: bool, attach_to: Option<&Who>, item: &StackItem) -> Vec<ObjectId> {
        let owner = match controller {
            Some(w) => match self.who(w, item).first() {
                Some(Target::Player(p)) => *p,
                Some(Target::Object(o)) => self.obj(*o).controller,
                None => return vec![],
            },
            None => item.controller,
        };
        let host = attach_to.and_then(|w| self.who_objects(w, item).into_iter().find(|&o| self.is_on_battlefield(o)));
        let mut made = Vec::new();
        let batch = self.begin_token_batch();
        for def in defs {
            let n = self.replace_amount(crate::keywords::ReplQuery::Token { player: owner, def }, each);
            for _ in 0..n {
                let Some(id) = self.create_token_copy(owner, def.clone(), tapped, item.source) else { break };
                if let Some(h) = host {
                    if self.fxp_can_attach(id, h) {
                        self.fxp_attach(id, h);
                    }
                }
                made.push(id);
            }
        }
        self.end_token_batch(batch);
        made
    }
}
