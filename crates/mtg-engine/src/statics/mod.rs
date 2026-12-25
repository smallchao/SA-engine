//! 静态能力、持续效果、费用改变这一块的规则判断（编译在 card/statics/restrictions.rs）。

pub(crate) mod combat;
pub(crate) mod layer_mods;
pub mod layers;
pub mod locks;
pub(crate) mod permit;
pub(crate) mod restrictions;
pub(crate) mod view;
pub(crate) mod zone_chars;



pub(crate) use crate::statics::permit::stx_any_mana;

use crate::card::statics::restrictions::StxMod;
use crate::statics::layers::Characteristics;

/// 这一块的长尾改动套到特征值上。
pub(crate) fn apply_stx_mod(m: &StxMod, c: &mut Characteristics) {
    match m {
        StxMod::SetName(n) => c.name = n.clone(),
        StxMod::AllNonLegendaryCreatureNames => c.all_creature_names = true,
        StxMod::RemoveArtifactTypes => c.types.subtypes.retain(|s| !crate::card::statics::restrictions::is_artifact_type(s)),
        StxMod::RemoveNonManaAbilities => {
            c.keywords.clear();
            c.granted.retain(|g| matches!(g, crate::card::activated::Granted::Mana(_)));
            c.gained_from.clear();
            c.abilities_removed = true;
            c.keep_mana = true;
        }
    }
}

use crate::ids::ObjectId;

/// 这一块的局面状态。
#[derive(Clone, Debug, Default)]
pub struct StxState {
    /// 「每回合一次，你可以……施放」用掉的次数：(来源, 第几条, 回合)
    pub(crate) permit_used: Vec<(ObjectId, usize, u32)>,
    /// 本回合施放过的咒语：(施放者, 堆叠上的对象, 回合)（「每回合第一个……咒语」）
    pub(crate) cast_this_turn: Vec<(crate::ids::PlayerId, ObjectId, u32)>,
    /// 效果给过关键字的、不在战场上的牌（见 statics/zone_chars.rs）
    pub(crate) offzone: Vec<ObjectId>,
    /// 进过地城的：(牌手, 回合)
    pub(crate) ventured: Vec<(crate::ids::PlayerId, u32)>,
    /// 付费不受某个来源的静态能力影响的：(来源, 牌手, 回合)
    pub(crate) ignored: Vec<(ObjectId, crate::ids::PlayerId, u32)>,
    /// 给堆叠上的咒语关键字的持续效果（时间戳）：咒语成为永久物时跟过去
    pub(crate) carry: Vec<u64>,
    /// 正在造成伤害、且此刻算作无色的伤害来源（Ghostly Flame）：造成伤害这一段里的防止、保护、伤害触发都按无色判
    pub(crate) damage_colorless: Option<ObjectId>,
}

impl crate::state::Game {
    /// 这个对象此刻作为伤害来源是无色的。颜色判断只在这一处改：筛选条件的颜色、反色保护都经这里。
    pub(crate) fn colorless_as_damage_source(&self, id: ObjectId) -> bool {
        self.stx.damage_colorless == Some(id)
    }

    /// 造成伤害前：这个来源要不要当无色（在设上记号之前判，免得筛选条件绕回自己）。
    pub(crate) fn enter_damage_source(&mut self, source: ObjectId) -> Option<ObjectId> {
        let colorless = self.stx_statics().iter().any(|(s, st)| matches!(st, crate::card::statics::restrictions::StxStatic::ColorlessDamageSource { valid } if self.card_matches(valid, source, *s, self.obj(*s).controller)));
        std::mem::replace(&mut self.stx.damage_colorless, colorless.then_some(source))
    }
}
