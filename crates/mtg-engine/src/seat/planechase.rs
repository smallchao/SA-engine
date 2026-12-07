//! 时空竞逐（901）：每位牌手带一叠时空牌（时空牌库），也可以整桌共用一叠（901.15 单一时空牌库）。
//!
//! 时空牌库只在这里记牌的定义（面朝下、按顺序，0 是顶）；翻开时才在命令区造出面朝上的对象（同魔王的阴谋）。
//! 面朝上的时空／现象由时空操控者操控（901.6：一般就是主动牌手），它上面的「你」都是他。
//! 时空骰（901.9）：主动牌手在自己主阶段、堆叠为空、拿着优先权时可以掷，第 N 次掷要付 {N-1}；
//! 这是特殊动作，不用堆叠：做法挂在面朝上的时空上，当作一条起动式异能列进合法动作（crate::keywords::abilities）。
//! 掷出混沌：混沌降临（触发时空的「每当混沌降临时」）；掷出时空行走符号：时空行走；空白什么也不做。
//! 时空行走（701.24）：把面朝上的时空／现象放到拥有者时空牌库底，再翻开自己时空牌库顶那张。
//! 现象（901.11）：遭遇它的触发离开堆叠后，时空操控者就时空行走（704.6f，按状态动作做）。

use std::sync::Arc;

use serde::Serialize;

use crate::card::CardDef;
use crate::decision::EngineError;
use crate::events::Event;
use crate::ids::{ObjectId, PlayerId};
use crate::resolve::NodeResult;
use crate::state::{Game, StackItem, Zone};

/// 时空骰的一面（六面：一面混沌、一面时空行走、四面空白，901.3b）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum PlanarFace {
    Chaos,
    Planeswalk,
    Blank,
}

/// 是什么让人时空行走（「掷时空骰掷出来的时空行走改为混沌降临」只管掷出来的）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WalkCause {
    Die,
    Effect,
    /// 现象遭遇完（704.6f）
    Phenomenon,
}

/// 翻时空套牌的几种做法（时空套牌只存牌的定义，不是牌区：Forge 那几串挖牌、换区在编译时换成这一条，card::seat::planar_deck_svars）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum PlanarOp {
    /// 从顶上翻，直到翻出 n 张时空；选一张时空放回顶上，其余随机放底，然后时空换境（跨时空通道）
    Tunnel(u32),
    /// 从顶上翻，直到翻出 n 张时空，换入它们；`keep`：不离开当前的时空（诺恩种核）；翻到的别的牌放底（空间融合）
    WalkTo { count: u32, keep: bool },
    /// 展示时空套牌顶那张，你可以把它放到底（无限阶梯）
    Scry,
    /// 看时空套牌顶 n 张，选一张放回顶上、其余放到底（苏珊·福尔曼）
    PickTop(u32),
    /// 在翻出的时空上引发混沌，然后都放底：`top` 给了就翻顶上这么多张（悟道池），否则翻到第一张时空为止（索尔维尼亚沃土）
    RunChaos { top: Option<u32> },
}

impl PlanarOp {
    pub fn asks(&self) -> bool {
        matches!(self, PlanarOp::Tunnel(_) | PlanarOp::Scry | PlanarOp::PickTop(_))
    }
}

/// 时空竞逐这一局的状态。
#[derive(Clone, Debug, Default)]
pub struct Planechase {
    /// 时空牌库：共用时只有一叠（下标 0），否则按座位
    pub decks: Vec<Vec<Arc<CardDef>>>,
    pub shared: bool,
    /// 开局翻过第一张时空了
    pub started: bool,
    /// 这回合（`rolls_turn`）主动牌手掷了几次时空骰
    pub rolls: u32,
    pub rolls_turn: u32,
    /// 这回合各牌手时空行走到了哪些时空（按牌名；「这回合时空行走到某时空的次数」）
    pub walked: Vec<(PlayerId, String)>,
    pub walked_turn: u32,
    /// 这一局走过的时空（按先后；界面画旅程）
    pub journey: Vec<String>,
    /// 这一局掷了几次时空骰、最近一次掷出哪一面（界面按序号变化演骰子）
    pub roll_count: u32,
    pub last_face: Option<PlanarFace>,
    /// 这一局引发了几次混沌（界面按它的变化演混沌）
    pub chaos_count: u32,
    /// 翻出来摆给人看、等他选的那几张（临时对象：在命令区但不算面朝上）
    pub revealed: Vec<ObjectId>,
}

pub fn is_plane(def: &CardDef) -> bool {
    def.types.has_subtype("Plane")
}

pub fn is_phenomenon(def: &CardDef) -> bool {
    def.types.has_subtype("Phenomenon")
}

/// 时空牌（时空或现象）。
pub fn is_planar(def: &CardDef) -> bool {
    is_plane(def) || is_phenomenon(def)
}

/// 视图：桌上这一局的时空竞逐。
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanarView {
    /// 面朝上的时空／现象（通常一张；空间融合时两张）
    pub face_up: Vec<ObjectId>,
    /// 时空操控者
    pub controller: Option<PlayerId>,
    /// 时空牌库各剩几张（共用时一个数）
    pub deck_counts: Vec<usize>,
    pub shared: bool,
    /// 这回合已经掷了几次（下一次的费用就是它）
    pub rolls_this_turn: u32,
    pub journey: Vec<String>,
    /// 最近一次掷骰：(这一局第几次, 掷出哪一面)
    pub last_roll: Option<(u32, PlanarFace)>,
    pub chaos_count: u32,
}

impl Game {
    /// 设成时空竞逐对局。`decks`：共用时传一叠，否则按座位各一叠（空的也要占位）；牌库在这里洗。在 `start` 之前调。
    pub fn set_planechase(&mut self, mut decks: Vec<Vec<Arc<CardDef>>>, shared: bool) {
        for d in &mut decks {
            self.rng.shuffle(d);
        }
        self.seat.planechase = Some(Box::new(Planechase { decks, shared, ..Default::default() }));
    }

    pub fn is_planechase(&self) -> bool {
        self.seat.planechase.is_some()
    }

    fn pc(&self) -> Option<&Planechase> {
        self.seat.planechase.as_deref()
    }

    fn pc_mut(&mut self) -> Option<&mut Planechase> {
        self.seat.planechase.as_deref_mut()
    }

    fn planar_deck_index(&self, p: PlayerId) -> usize {
        if self.pc().is_some_and(|pc| pc.shared) {
            0
        } else {
            p.index()
        }
    }

    /// 时空操控者（901.6）：主动牌手；他离开了对局就是下一位还在的牌手。
    pub fn planar_controller(&self) -> PlayerId {
        let n = self.players.len();
        (0..n).map(|k| PlayerId(((self.active.index() + k) % n) as u8)).find(|&p| !self.player(p).lost).unwrap_or(self.active)
    }

    /// 此刻面朝上的时空与现象（命令区里）。
    pub fn face_up_planes(&self) -> Vec<ObjectId> {
        if self.seat.planechase.is_none() {
            return vec![];
        }
        self.command_cards().into_iter().filter(|&id| is_planar(&self.obj(id).def)).collect()
    }

    /// 这回合已经掷过几次时空骰（下一次要付这么多通用法术力，901.9）。
    pub fn planar_rolls_this_turn(&self) -> u32 {
        self.pc().filter(|pc| pc.rolls_turn == self.turn).map_or(0, |pc| pc.rolls)
    }

    /// 视图。不是时空竞逐对局为空。
    pub fn planar_view(&self) -> Option<PlanarView> {
        let pc = self.pc()?;
        Some(PlanarView {
            face_up: self.face_up_planes(),
            controller: pc.started.then(|| self.planar_controller()),
            deck_counts: pc.decks.iter().map(|d| d.len()).collect(),
            shared: pc.shared,
            rolls_this_turn: self.planar_rolls_this_turn(),
            journey: pc.journey.clone(),
            last_roll: pc.last_face.map(|f| (pc.roll_count, f)),
            chaos_count: pc.chaos_count,
        })
    }

    /// 这回合这位牌手时空行走到名为 `name` 的时空几次。
    pub(crate) fn planeswalked_to_this_turn(&self, p: PlayerId, name: Option<&str>) -> i32 {
        self.pc().filter(|pc| pc.walked_turn == self.turn).map_or(0, |pc| pc.walked.iter().filter(|(q, n)| *q == p && name.map_or(true, |x| x == n)).count() as i32)
    }

    /// 开局（第 1 回合之前）：先手翻开时空牌库顶，是现象就放到底再翻，直到翻出一张时空（901.5）。
    /// 正常开局由引擎自己调；从中途摆出来的局面（场景、残局）设好时空牌库后调一次。翻过就不再翻。
    pub fn planar_start(&mut self) {
        let Some(pc) = self.pc() else { return };
        if pc.started {
            return;
        }
        let p = self.planar_controller();
        let i = self.planar_deck_index(p);
        let n = pc.decks.get(i).map_or(0, |d| d.len());
        if let Some(pc) = self.pc_mut() {
            pc.started = true;
            if let Some(deck) = pc.decks.get_mut(i) {
                // 现象放到底；整叠都是现象就用顶上那张照常翻
                for _ in 0..n {
                    if deck.first().is_some_and(|d| is_phenomenon(d)) {
                        let d = deck.remove(0);
                        deck.push(d);
                    } else {
                        break;
                    }
                }
            }
        }
        self.planar_turn_up(p);
    }

    /// 新回合：面朝上的时空归新的主动牌手操控（901.6）。
    pub(crate) fn planar_new_turn(&mut self) {
        if self.seat.planechase.is_none() {
            return;
        }
        let p = self.planar_controller();
        for id in self.face_up_planes() {
            if self.obj(id).controller != p {
                self.obj_mut(id).controller = p;
            }
        }
    }

    /// 翻开 `p` 的时空牌库顶那张，发「时空行走到」。牌库空了就什么都不做。
    fn planar_turn_up(&mut self, p: PlayerId) -> Option<ObjectId> {
        let i = self.planar_deck_index(p);
        let deck = self.pc_mut()?.decks.get_mut(i)?;
        if deck.is_empty() {
            return None;
        }
        let def = deck.remove(0);
        let name = def.name.clone();
        // 共用的时空牌库：翻开的人当拥有者（放回时回到同一叠）
        let id = self.put_in_command(p, def);
        self.obj_mut(id).controller = p;
        let turn = self.turn;
        if let Some(pc) = self.pc_mut() {
            if pc.walked_turn != turn {
                pc.walked.clear();
                pc.walked_turn = turn;
            }
            pc.walked.push((p, name.clone()));
            pc.journey.push(name);
        }
        self.refresh();
        self.emit(Event::PlaneswalkedTo { player: p, plane: id });
        Some(id)
    }

    /// 面朝上的时空牌翻面放到拥有者时空牌库底（编号作废，下次翻开是新对象）。
    fn planar_to_bottom(&mut self, id: ObjectId) {
        let (owner, def) = (self.obj(id).owner, self.obj(id).def.clone());
        self.obj_mut(id).zone = Zone::Gone;
        let i = self.planar_deck_index(owner);
        if let Some(deck) = self.pc_mut().and_then(|pc| pc.decks.get_mut(i)) {
            deck.push(def);
        }
    }

    /// 时空行走（701.24）：先套「如果你将时空行走，改为……」，再把面朝上的都放到底、翻开新的一张。
    pub(crate) fn planeswalk(&mut self, cause: WalkCause) {
        if self.seat.planechase.is_none() {
            return;
        }
        let p = self.planar_controller();
        if self.trx_replace_planeswalk(p, cause) {
            return;
        }
        self.planar_leave_all(p);
        self.planar_turn_up(p);
    }

    /// 时空换出：面朝上的都放到拥有者时空套牌底。
    fn planar_leave_all(&mut self, p: PlayerId) {
        let old = self.face_up_planes();
        // 「当你时空行走离开它时」：趁它还面朝上发，自己的离开触发照常收到
        for &id in &old {
            self.emit(Event::PlaneswalkedFrom { player: p, plane: id });
        }
        for id in old {
            self.planar_to_bottom(id);
        }
    }

    /// 混沌降临（901.9a）：面朝上时空的「每当混沌降临时」触发。
    pub(crate) fn chaos_ensues(&mut self, p: PlayerId) {
        let Some(pc) = self.pc_mut() else { return };
        pc.chaos_count += 1;
        self.emit(Event::ChaosEnsued { player: p, plane: None });
    }

    /// 时空套牌里翻出来的一张，造个临时对象给人看、给它触发：在命令区但不进命令区清单（不算面朝上，静态不生效）。
    fn planar_phantom(&mut self, p: PlayerId, def: Arc<CardDef>) -> ObjectId {
        let id = self.create_card(p, def, Zone::Command);
        self.obj_mut(id).controller = p;
        id
    }

    /// 从时空套牌顶上往下数，直到数够 `planes` 张时空（`planes` 为 None＝就数 `top` 张）：翻到的下标。
    fn planar_reveal(&self, i: usize, planes: Option<u32>, top: u32) -> Vec<usize> {
        let Some(deck) = self.pc().and_then(|pc| pc.decks.get(i)) else { return vec![] };
        match planes {
            Some(n) => {
                let mut out = Vec::new();
                let mut found = 0;
                for (k, d) in deck.iter().enumerate() {
                    if found >= n {
                        break;
                    }
                    out.push(k);
                    if is_plane(d) {
                        found += 1;
                    }
                }
                out
            }
            None => (0..deck.len().min(top as usize)).collect(),
        }
    }

    /// 时空套牌里这几张（按下标）拿出来，其余照旧；`top` 放回顶上，`bottom` 按顺序放到底。
    fn planar_rearrange(&mut self, i: usize, taken: &[usize], top: Vec<Arc<CardDef>>, bottom: Vec<Arc<CardDef>>) {
        let Some(deck) = self.pc_mut().and_then(|pc| pc.decks.get_mut(i)) else { return };
        let mut k = 0;
        deck.retain(|_| {
            let keep = !taken.contains(&k);
            k += 1;
            keep
        });
        for d in top.into_iter().rev() {
            deck.insert(0, d);
        }
        deck.extend(bottom);
    }

    fn planar_deck_def(&self, i: usize, k: usize) -> Option<Arc<CardDef>> {
        self.pc().and_then(|pc| pc.decks.get(i)).and_then(|d| d.get(k)).cloned()
    }

    pub(crate) fn exec_planar_op(&mut self, item: &StackItem, op: PlanarOp, answer: Option<crate::decision::Action>) -> Result<NodeResult, EngineError> {
        use crate::decision::{Action, Decision, Purpose};
        if self.seat.planechase.is_none() {
            return Ok(NodeResult::Done);
        }
        let p = self.planar_controller();
        let i = self.planar_deck_index(p);
        match op {
            PlanarOp::Tunnel(n) => {
                let shown = self.planar_reveal(i, Some(n), 0);
                let planes: Vec<usize> = shown.iter().copied().filter(|&k| self.planar_deck_def(i, k).is_some_and(|d| is_plane(&d))).collect();
                if planes.is_empty() {
                    return Ok(NodeResult::Done);
                }
                let pick = if planes.len() == 1 {
                    planes[0]
                } else {
                    // 摆出翻到的几张时空让他挑；回答时还是这几张（时空套牌没动）
                    let kept = self.pc().map(|pc| pc.revealed.clone()).unwrap_or_default();
                    let phantoms = if kept.len() == planes.len() {
                        kept
                    } else {
                        let defs: Vec<Arc<CardDef>> = planes.iter().filter_map(|&k| self.planar_deck_def(i, k)).collect();
                        let v: Vec<ObjectId> = defs.into_iter().map(|d| self.planar_phantom(p, d)).collect();
                        if let Some(pc) = self.pc_mut() {
                            pc.revealed = v.clone();
                        }
                        // 翻出来是展示（人人看得到）：界面靠这条把几张时空摆进「已展示」给他点，不然候选在牌桌上无处可点
                        self.emit(Event::Revealed { player: p, cards: v.clone() });
                        v
                    };
                    match answer {
                        Some(Action::PickCards { cards }) if cards.len() == 1 && phantoms.contains(&cards[0]) => planes[phantoms.iter().position(|&x| x == cards[0]).unwrap_or(0)],
                        Some(a) => return Err(EngineError::Illegal(format!("要选一张时空放到时空套牌顶，不能 {a:?}"))),
                        None => return Ok(NodeResult::Need(Decision::PickCards { player: p, source: Some(item.source), purpose: Purpose::PlanarTop, options: phantoms, min: 1, max: 1 })),
                    }
                };
                self.planar_drop_phantoms();
                let top: Vec<Arc<CardDef>> = self.planar_deck_def(i, pick).into_iter().collect();
                let mut rest: Vec<Arc<CardDef>> = shown.iter().filter(|&&k| k != pick).filter_map(|&k| self.planar_deck_def(i, k)).collect();
                self.rng.shuffle(&mut rest);
                self.planar_rearrange(i, &shown, top, rest);
                self.planeswalk(WalkCause::Effect);
            }
            PlanarOp::WalkTo { count, keep } => {
                let shown = self.planar_reveal(i, Some(count), 0);
                let (to, rest): (Vec<usize>, Vec<usize>) = shown.iter().copied().partition(|&k| self.planar_deck_def(i, k).is_some_and(|d| is_plane(&d)));
                if to.is_empty() {
                    return Ok(NodeResult::Done);
                }
                let defs: Vec<Arc<CardDef>> = to.iter().filter_map(|&k| self.planar_deck_def(i, k)).collect();
                let bottom: Vec<Arc<CardDef>> = rest.iter().filter_map(|&k| self.planar_deck_def(i, k)).collect();
                self.planar_rearrange(i, &shown, defs, bottom);
                if !keep {
                    self.planar_leave_all(p);
                }
                for _ in 0..to.len() {
                    self.planar_turn_up(p);
                }
            }
            PlanarOp::Scry => {
                let Some(top) = self.planar_deck_def(i, 0) else { return Ok(NodeResult::Done) };
                let phantom = match self.pc().and_then(|pc| pc.revealed.first().copied()) {
                    Some(x) => x,
                    None => {
                        let x = self.planar_phantom(p, top);
                        if let Some(pc) = self.pc_mut() {
                            pc.revealed = vec![x];
                        }
                        self.emit(Event::Revealed { player: p, cards: vec![x] });
                        x
                    }
                };
                let bottom = match answer {
                    Some(Action::PickCards { cards }) => cards.contains(&phantom),
                    Some(a) => return Err(EngineError::Illegal(format!("要答放不放到时空套牌底，不能 {a:?}"))),
                    None => return Ok(NodeResult::Need(Decision::PickCards { player: p, source: Some(item.source), purpose: Purpose::PlanarBottom, options: vec![phantom], min: 0, max: 1 })),
                };
                self.planar_drop_phantoms();
                if bottom {
                    let d: Vec<Arc<CardDef>> = self.planar_deck_def(i, 0).into_iter().collect();
                    self.planar_rearrange(i, &[0], vec![], d);
                }
            }
            PlanarOp::PickTop(n) => {
                let shown = self.planar_reveal(i, None, n);
                if shown.len() <= 1 {
                    return Ok(NodeResult::Done);
                }
                let kept = self.pc().map(|pc| pc.revealed.clone()).unwrap_or_default();
                let phantoms = if kept.len() == shown.len() {
                    kept
                } else {
                    let defs: Vec<Arc<CardDef>> = shown.iter().filter_map(|&k| self.planar_deck_def(i, k)).collect();
                    let v: Vec<ObjectId> = defs.into_iter().map(|d| self.planar_phantom(p, d)).collect();
                    if let Some(pc) = self.pc_mut() {
                        pc.revealed = v.clone();
                    }
                    self.emit(Event::Revealed { player: p, cards: v.clone() });
                    v
                };
                let pick = match answer {
                    Some(Action::PickCards { cards }) if cards.len() == 1 && phantoms.contains(&cards[0]) => shown[phantoms.iter().position(|&x| x == cards[0]).unwrap_or(0)],
                    Some(a) => return Err(EngineError::Illegal(format!("要选一张放到时空套牌顶，不能 {a:?}"))),
                    None => return Ok(NodeResult::Need(Decision::PickCards { player: p, source: Some(item.source), purpose: Purpose::PlanarTop, options: phantoms, min: 1, max: 1 })),
                };
                self.planar_drop_phantoms();
                let top: Vec<Arc<CardDef>> = self.planar_deck_def(i, pick).into_iter().collect();
                let rest: Vec<Arc<CardDef>> = shown.iter().filter(|&&k| k != pick).filter_map(|&k| self.planar_deck_def(i, k)).collect();
                self.planar_rearrange(i, &shown, top, rest);
            }
            PlanarOp::RunChaos { top } => {
                let shown = match top {
                    Some(n) => self.planar_reveal(i, None, n),
                    None => self.planar_reveal(i, Some(1), 0),
                };
                let defs: Vec<Arc<CardDef>> = shown.iter().filter_map(|&k| self.planar_deck_def(i, k)).collect();
                // 在翻出的每张时空上引发混沌：临时对象只为收它的混沌触发，收完就作废
                for d in defs.iter().filter(|d| is_plane(d)) {
                    let x = self.planar_phantom(p, d.clone());
                    if let Some(pc) = self.pc_mut() {
                        pc.chaos_count += 1;
                    }
                    self.emit(Event::ChaosEnsued { player: p, plane: Some(x) });
                    self.obj_mut(x).zone = Zone::Gone;
                }
                self.planar_rearrange(i, &shown, vec![], defs);
            }
        }
        Ok(NodeResult::Done)
    }

    /// 摆出来等人挑的那几张收起来（作废）。
    fn planar_drop_phantoms(&mut self) {
        let v = self.pc_mut().map(|pc| std::mem::take(&mut pc.revealed)).unwrap_or_default();
        for x in v {
            self.obj_mut(x).zone = Zone::Gone;
        }
    }

    /// 掷时空骰（特殊动作，901.9）：记一次、掷、照结果做。
    pub(crate) fn roll_planar_die(&mut self, p: PlayerId) {
        let turn = self.turn;
        let Some(pc) = self.pc_mut() else { return };
        if pc.rolls_turn != turn {
            pc.rolls = 0;
            pc.rolls_turn = turn;
        }
        pc.rolls += 1;
        let mut face = match self.rng.below(6) {
            0 => PlanarFace::Chaos,
            1 => PlanarFace::Planeswalk,
            _ => PlanarFace::Blank,
        };
        // 「时空骰掷出的空白都算混沌」（混沌以太）
        if face == PlanarFace::Blank && self.trx_blank_is_chaos(p) {
            face = PlanarFace::Chaos;
        }
        if let Some(pc) = self.pc_mut() {
            pc.roll_count += 1;
            pc.last_face = Some(face);
        }
        self.emit(Event::PlanarDieRolled { player: p, face });
        match face {
            PlanarFace::Chaos => self.chaos_ensues(p),
            PlanarFace::Planeswalk => self.planeswalk(WalkCause::Die),
            PlanarFace::Blank => {}
        }
    }

    pub(crate) fn exec_planeswalk(&mut self, _item: &StackItem) -> Result<NodeResult, EngineError> {
        self.planeswalk(WalkCause::Effect);
        Ok(NodeResult::Done)
    }

    pub(crate) fn exec_chaos_ensues(&mut self, item: &StackItem) -> Result<NodeResult, EngineError> {
        self.chaos_ensues(item.controller);
        Ok(NodeResult::Done)
    }

    /// 状态动作：面朝上的现象，它触发的异能都离开堆叠了，时空操控者就时空行走（704.6f）；
    /// 面朝上的一张都没了（拥有者离开对局带走了它）也时空行走（901.10）。
    pub(crate) fn planar_state_actions(&mut self) -> bool {
        let Some(pc) = self.pc() else { return false };
        if !pc.started {
            return false;
        }
        let up = self.face_up_planes();
        let busy = |g: &Game, id: ObjectId| {
            g.pending_triggers.iter().any(|t| t.source == id)
                || g.placing.as_ref().is_some_and(|p| p.trigger.source == id)
                || g.stack.iter().any(|s| s.source == id)
                || g.resolving.as_ref().is_some_and(|r| r.item.source == id)
        };
        let done_phenomenon = up.iter().any(|&id| is_phenomenon(&self.obj(id).def) && !busy(self, id));
        let none_left = up.is_empty() && pc.decks.iter().any(|d| !d.is_empty());
        if !(done_phenomenon || none_left) {
            return false;
        }
        let before = self.pc().map_or(0, |pc| pc.journey.len());
        self.planeswalk(WalkCause::Phenomenon);
        // 没翻出新的（牌库空了、被替代成别的事）就别再来一遍
        self.pc().map_or(0, |pc| pc.journey.len()) != before
    }
}
