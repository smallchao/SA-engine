//! 指挥官（903）：开局放进命令区、从命令区施放（加指挥官税）、指挥官伤害、回命令区。

use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::card::statics::{Mod, StaticDef};
use crate::card::CardDef;
use crate::decision::{Decision, EngineError, Opt, Purpose};
use crate::events::Event;
use crate::ids::{ObjectId, PlayerId};
use crate::mana::{Color, ManaCost};
use crate::pipeline::MoveOpts;
use crate::state::{Game, Target, Zone};

/// 指挥官赛制的规则差别：指挥官（40 生命、21 点指挥官伤害）、决斗指挥官（20、21）、Brawl（25／30，没有指挥官伤害）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommanderRules {
    pub starting_life: i32,
    /// 同一个指挥官造成这么多战斗伤害就输（903.10a）；None＝不算指挥官伤害
    pub damage_limit: Option<i32>,
    /// 决斗指挥官（法禁）：两个指挥官（搭档、背景……）只能施放其中一个，施放过一个，另一个到本场对局结束都不能施放
    #[serde(default)]
    pub partner_lock: bool,
}

impl CommanderRules {
    pub const COMMANDER: CommanderRules = CommanderRules { starting_life: 40, damage_limit: Some(21), partner_lock: false };
    pub const DUEL: CommanderRules = CommanderRules { starting_life: 20, damage_limit: Some(21), partner_lock: true };
    pub const BRAWL: CommanderRules = CommanderRules { starting_life: 25, damage_limit: None, partner_lock: false };
}

/// 一张牌的颜色标识（903.4）：各面的颜色、法术力费用与规则叙述里法术力符号的颜色。
fn card_identity(card: &CardDef) -> Vec<Color> {
    let mut out: Vec<Color> = Vec::new();
    for f in std::iter::once(card).chain(card.faces.iter().map(|f| f.as_ref())) {
        for c in f.colors.iter().copied().chain(f.mana_cost.colors()).chain(f.seat.text_identity.iter().copied()) {
            if !out.contains(&c) {
                out.push(c);
            }
        }
    }
    out
}

/// 这张牌当指挥官时要在开局前选一种颜色。
fn picks_color(card: &CardDef) -> bool {
    card.statics.iter().any(|st| matches!(&st.def, StaticDef::Continuous { mods, cda: true, .. } if mods.iter().any(|m| matches!(m, Mod::SetCommanderColor))))
}

impl Game {
    /// 开局设成指挥官对局：每位牌手的起始生命按赛制（903.7）。在 `start` 之前调。
    pub fn set_commander_rules(&mut self, rules: CommanderRules) {
        self.seat.rules = Some(rules);
        for p in &mut self.players {
            p.life = rules.starting_life;
        }
    }

    /// 把一张牌作为这位牌手的指挥官放进命令区（903.6）。同伴、背景可以调两次。
    pub fn add_commander(&mut self, owner: PlayerId, def: Arc<CardDef>) -> ObjectId {
        if self.seat.rules.is_none() {
            self.seat.rules = Some(CommanderRules::COMMANDER);
        }
        let id = self.put_in_command(owner, def);
        self.seat.commanders.push((owner, id));
        id
    }

    /// 对局中途让这张牌成为它拥有者的指挥官，税从 0 起；`replace`：他原来的指挥官不再是指挥官。
    /// 不是指挥官对局的，照指挥官规则算伤害与命令区，生命不动。
    pub(crate) fn make_commander(&mut self, card: ObjectId, replace: bool) {
        if self.obj(card).token {
            return;
        }
        let owner = self.obj(card).owner;
        if self.seat.rules.is_none() {
            self.seat.rules = Some(CommanderRules::COMMANDER);
        }
        let old = self.commander_root(card);
        self.seat.commanders.retain(|(o, r)| Some(*r) != old && !(replace && *o == owner));
        self.seat.commanders.push((owner, card));
    }

    /// 先锋化身（先锋玩法）：放进命令区，按修正值改起始生命与手牌（起手、上限）。在 `start` 之前调。
    pub fn add_vanguard(&mut self, owner: PlayerId, def: Arc<CardDef>) -> ObjectId {
        let (hand, life) = def.seat.vanguard.unwrap_or((0, 0));
        self.player_mut(owner).life += life;
        // 双头巨人共用生命：化身的生命加成加在全队的起始生命上（开局摆牌时，不走生命变化事件）
        if self.seat.shared_life {
            for m in self.teammates(owner) {
                self.player_mut(m).life += life;
            }
        }
        *self.seat.hand_mod.entry(owner).or_insert(0) += hand;
        self.put_in_command(owner, def)
    }

    /// 登临模式的遗物：一张类别为 Vanguard 的脚本牌放进命令区，异能照化身在那里起作用；
    /// 和化身不同的是只读手牌修正、不读生命修正（起始生命由登临自己定）。在 `start` 之前调，开局触发（NewGame）才赶得上。
    pub fn add_relic(&mut self, owner: PlayerId, def: Arc<CardDef>) -> Result<ObjectId, EngineError> {
        if !def.types.has_subtype("Vanguard") {
            return Err(EngineError::Illegal(format!("遗物「{}」的类别要写 Vanguard", def.name)));
        }
        if let Some((hand, _)) = def.seat.vanguard {
            *self.seat.hand_mod.entry(owner).or_insert(0) += hand;
        }
        let id = self.put_in_command(owner, def);
        self.seat.relics.push(id);
        Ok(id)
    }

    /// 这个对象是登临的遗物
    pub fn is_relic(&self, id: ObjectId) -> bool {
        self.seat.relics.contains(&id)
    }

    /// 这位牌手的起始生命（「生命变成起始生命」）：开局时记下的，没记（场景直接开局）就按赛制。
    pub fn starting_life(&self, p: PlayerId) -> i32 {
        self.seat.starting_life.get(&p).copied().unwrap_or_else(|| self.seat.rules.map_or(crate::state::STARTING_LIFE, |r| r.starting_life))
    }

    pub(crate) fn note_starting_life(&mut self) {
        self.seat.starting_life = self.players.iter().map(|p| (p.id, p.life)).collect();
    }

    /// 起手张数与手牌上限的修正（先锋化身）。
    pub(crate) fn hand_size_mod(&self, p: PlayerId) -> i32 {
        self.seat.hand_mod.get(&p).copied().unwrap_or(0)
    }

    /// 牌手的指挥官颜色标识（903.4）：各指挥官的颜色、法术力费用与规则叙述里法术力符号的颜色，
    /// 加上指挥官开局前选的那种颜色（特征定义异能定的颜色也算标识）。
    pub fn color_identity(&self, p: PlayerId) -> Vec<Color> {
        let mut out: Vec<Color> = Vec::new();
        for (owner, root) in &self.seat.commanders {
            if *owner != p {
                continue;
            }
            for c in card_identity(&self.obj(*root).card).into_iter().chain(self.seat.commander_colors.get(root).copied()) {
                if !out.contains(&c) {
                    out.push(c);
                }
            }
        }
        out.sort_by_key(|c| c.index());
        out
    }

    /// 这个指挥官开局前选的颜色（换过区照样认）。
    pub(crate) fn commander_color(&self, id: ObjectId) -> Option<Color> {
        if self.seat.commander_colors.is_empty() {
            return None;
        }
        self.commander_root(id).and_then(|r| self.seat.commander_colors.get(&r).copied())
    }

    /// 「如果它是你的指挥官，开局前选一种颜色，它是所选的颜色」（克拉拉、无面者、七彩吹笛人）：洗牌之前问。
    /// 套牌里有别的指挥官盖不住的颜色时，能选的只有那几种（选别的套牌就不合标识）；只剩一种就不问。
    pub(crate) fn choose_commander_colors(&mut self) {
        for (owner, root) in self.seat.commanders.clone() {
            if self.seat.commander_colors.contains_key(&root) || !picks_color(&self.obj(root).card) {
                continue;
            }
            let covered = self.color_identity(owner);
            let mut options: Vec<Color> = Vec::new();
            for &c in &self.player(owner).library {
                for col in card_identity(&self.obj(c).card) {
                    if !covered.contains(&col) && !options.contains(&col) {
                        options.push(col);
                    }
                }
            }
            options.sort_by_key(|c| c.index());
            if options.is_empty() {
                options = Color::ALL.to_vec();
            }
            let pick = if options.len() == 1 {
                Some(options[0])
            } else {
                let d = Decision::PickOptions { player: owner, source: Some(root), purpose: Purpose::ChooseColor, options: options.iter().copied().map(Opt::Color).collect(), min: 1, max: 1 };
                match self.mid_ask(d) {
                    Some(crate::decision::Action::PickOptions { picks }) => picks.first().and_then(|&i| options.get(i).copied()),
                    _ => None,
                }
            };
            if let Some(col) = pick {
                self.seat.commander_colors.insert(root, col);
            }
        }
    }

    /// 法术力异能里「指挥官颜色标识里的颜色」换成具体的几色选一。
    pub(crate) fn identity_mana(&self, id: ObjectId, mut m: crate::card::ManaAbility) -> crate::card::ManaAbility {
        if m.produce == crate::card::ManaProduce::Identity {
            m.produce = crate::card::ManaProduce::OneOf(self.color_identity(self.obj(id).controller));
        }
        m
    }

    /// 这个指挥官现在是哪个对象（换区链的末端）。
    pub(crate) fn commander_now(&self, root: ObjectId) -> ObjectId {
        let mut cur = root;
        while let Some(n) = self.obj(cur).moved_to {
            cur = n;
        }
        cur
    }

    /// 这个对象对应哪个指挥官（最初的编号）。换区前的旧对象（最后已知信息）也算。
    pub(crate) fn commander_root(&self, id: ObjectId) -> Option<ObjectId> {
        self.seat.commanders.iter().map(|(_, r)| *r).find(|&r| {
            let mut cur = r;
            loop {
                if cur == id {
                    return true;
                }
                match self.obj(cur).moved_to {
                    Some(n) => cur = n,
                    None => return false,
                }
            }
        })
    }

    /// 跟着这个对象换区的那张牌本身是指挥官。合变合上去的指挥官让整个永久物算指挥官（903.3），
    /// 但永久物离场时跟着对象走的是最初那张牌，指挥官那张各走各的（见 mutate_split）。
    fn own_card_is_commander(&self, id: ObjectId) -> bool {
        self.seat.commanders.iter().any(|&(_, r)| {
            let mut cur = r;
            loop {
                if cur == id {
                    return true;
                }
                match self.obj(cur).moved_to {
                    // 合进别的永久物的那张牌（已不在任何区）：链从这里接到的不是它自己
                    Some(n) if n == id && self.kw.merged.get(&id).is_some_and(|ps| ps.iter().any(|p| p.origin == Some(cur))) => return false,
                    Some(n) => cur = n,
                    None => return false,
                }
            }
        })
    }

    pub fn is_commander(&self, id: ObjectId) -> bool {
        !self.seat.commanders.is_empty() && self.commander_root(id).is_some()
    }

    /// 从命令区施放要另付的指挥官税：之前每施放过一次加 {2}（903.8）。
    pub(crate) fn commander_tax(&self, card: ObjectId, from: Zone) -> ManaCost {
        if from != Zone::Command {
            return ManaCost::default();
        }
        let n = self.commander_root(card).and_then(|r| self.seat.tax.get(&r)).copied().unwrap_or(0);
        ManaCost { generic: 2 * n, ..ManaCost::default() }
    }

    /// 决斗指挥官的搭档锁：这位主人的另一个指挥官施放过，这个就不能施放（不论从哪个区）。
    pub(crate) fn partner_cast_locked(&self, card: ObjectId) -> bool {
        if !self.seat.rules.is_some_and(|r| r.partner_lock) || self.seat.commander_cast.is_empty() {
            return false;
        }
        let Some(root) = self.commander_root(card) else { return false };
        let Some(&(owner, _)) = self.seat.commanders.iter().find(|(_, r)| *r == root) else { return false };
        self.seat.commanders.iter().any(|&(o, r)| o == owner && r != root && self.seat.commander_cast.contains(&r))
    }

    /// 命令区里能施放的：自己的指挥官。
    pub(crate) fn command_castables(&self, player: PlayerId) -> Vec<ObjectId> {
        self.command_cards_of(player).into_iter().filter(|&c| self.is_commander(c)).collect()
    }

    /// 施放这张牌时按哪个区的办法算：命令区里的指挥官照手里的办法施放。
    pub(crate) fn cast_zone(&self, card: ObjectId) -> Zone {
        match self.obj(card).zone {
            Zone::Command if self.is_commander(card) => Zone::Hand,
            z => z,
        }
    }

    /// 903.9b：指挥官将进主人的手或牌库时，主人可以改放进命令区。进手里、进牌库都在事件当下问主人（crate::suspend）：
    /// 玩家要自己拿主意（锐敏把指挥官放到牌库顶，曾出错：没问就直接回了命令区）。
    /// 两项是去处：第一项命令区、第二项原定的地方（按钮直接写「放到牌库顶」）；要停下来问时先按原定的地方往下走。
    pub(crate) fn commander_redirect(&mut self, id: ObjectId, from: Zone, to: Zone, bottom: bool) -> Zone {
        if from == Zone::Command || !matches!(to, Zone::Library | Zone::Hand) || !self.own_card_is_commander(id) {
            return to;
        }
        let owner = self.obj(id).owner;
        let pos = if to == Zone::Library && bottom { -1 } else { 0 };
        let options = Opt::destinations((Zone::Command, 0), (to, pos));
        let d = Decision::PickOptions { player: owner, source: Some(id), purpose: Purpose::CommandZone, options, min: 1, max: 1 };
        match self.mid_ask(d) {
            Some(crate::decision::Action::PickOptions { picks }) if picks == [0] => Zone::Command,
            _ => to,
        }
    }

    pub(crate) fn commander_observe(&mut self, ev: &Event) {
        if self.seat.commanders.is_empty() {
            return;
        }
        match ev {
            Event::SpellCast { card, .. } => {
                if let Some(r) = self.commander_root(*card) {
                    self.seat.commander_cast.insert(r);
                    if self.obj(*card).ext.cast_from == Some(Zone::Command) {
                        *self.seat.tax.entry(r).or_insert(0) += 1;
                    }
                }
            }
            Event::Damage { source, target: Target::Player(p), amount, combat: true } if !self.is_horde(*p) => {
                if let Some(r) = self.commander_root(*source) {
                    *self.seat.commander_damage.entry((r, *p)).or_insert(0) += amount;
                }
            }
            _ => {}
        }
    }

    /// 指挥官这一块的状态动作：指挥官伤害判负（704.6c）；指挥官进了坟场或放逐区，主人可以把它放回命令区（903.9a）。
    /// 做了什么（或提了问题）返回 true。
    pub(crate) fn commander_state_actions(&mut self) -> bool {
        if self.seat.commanders.is_empty() || self.seat.asking.is_some() {
            return false;
        }
        if let Some(limit) = self.seat.rules.and_then(|r| r.damage_limit) {
            let losers: Vec<PlayerId> = self
                .seat
                .commander_damage
                .iter()
                .filter(|(&(_, p), &n)| n >= limit && !self.player(p).lost && !self.loss_prevented(p, crate::card::replacement::LossReason::Other))
                .map(|(&(_, p), _)| p)
                .collect();
            if !losers.is_empty() {
                for p in losers {
                    if !self.player(p).lost {
                        self.lose(p);
                    }
                }
                return true;
            }
        }
        for (owner, root) in self.seat.commanders.clone() {
            let now = self.commander_now(root);
            if matches!(self.obj(now).zone, Zone::Graveyard | Zone::Exile) && !self.seat.declined.contains(&now) && !self.player(owner).lost {
                self.seat.asking = Some(now);
                self.awaiting = Some(Decision::PickOptions { player: owner, source: Some(now), purpose: Purpose::CommandZone, options: vec![Opt::Yes, Opt::No], min: 1, max: 1 });
                return true;
            }
        }
        false
    }

    /// 回答「放回命令区吗」。形状已由 check_answer 查过。
    pub(crate) fn answer_command_zone(&mut self, picks: &[usize]) -> Result<(), EngineError> {
        let Some(card) = self.seat.asking.take() else { return Err(EngineError::Illegal("没有在问指挥官".into())) };
        if picks == [0] {
            self.move_object(card, Zone::Command, MoveOpts::default());
        } else {
            self.seat.declined.push(card);
        }
        Ok(())
    }
}
