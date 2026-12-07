//! 搜寻牌库途中施放（Panglacial Wurm：「在你搜寻你的牌库时，你可以从你的牌库中施放本牌」）。
//!
//! 搜寻开始、给出挑牌问题之前，若搜寻者的牌库里有这种牌，就在这一步前面插一个「结算中施放」（effects/objects/play.rs，
//! 可以不施放、要付费、不看时机），然后重新执行这次搜寻。插过一次就记下，重来的那次不再插。

use crate::card::ability::{Effect, Node};
use crate::card::Keyword;
use crate::ids::PlayerId;
use crate::state::{Game, StackItem};

impl Game {
    /// 搜寻者牌库里可以这样施放的牌。
    pub(crate) fn search_castable(&self, searcher: PlayerId) -> Vec<crate::ids::ObjectId> {
        self.player(searcher).library.iter().copied().filter(|&c| self.chars(c).keywords.iter().any(|k| *k == Keyword::CastWhileSearching)).collect()
    }

    /// 在这次搜寻（`search` 是它自己的节点效果）前面插入施放的机会：插了返回 true，调用处就此结束这一步（搜寻随后重来）。
    pub(crate) fn offer_cast_while_searching(&mut self, searcher: PlayerId, search: Effect, item: &StackItem) -> bool {
        if std::mem::take(&mut self.kw.search_offered) {
            return false;
        }
        if self.search_castable(searcher).is_empty() {
            return false;
        }
        // 只在正常结算的那一串里插（插进去的节点要能停下来问人）
        let in_chain = self.resolving.as_ref().is_some_and(|r| match (&r.item.ability, &item.ability) {
            (Some(a), Some(b)) => std::sync::Arc::ptr_eq(a, b),
            _ => false,
        });
        if !in_chain {
            return false;
        }
        let play = crate::effects::objects::play::Play::while_searching(searcher);
        let nodes = vec![
            Node { effect: Effect::Obj(Box::new(crate::effects::objects::ObjEffect::Play(play))), condition: None, optional: false },
            Node { effect: search, condition: None, optional: false },
        ];
        self.kw.search_offered = true;
        self.splice(item, nodes);
        true
    }
}
