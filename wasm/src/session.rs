//! 一局演示：座位 0 是网页上的人，座位 1 是一个很笨的电脑。
//! 这里只做「接引擎」该做的事：读牌 → 建局 → 循环「看待决问题、交答案」。没有任何规则判断。

use std::sync::Arc;

use mtg_engine::db::CardLibrary;
use mtg_engine::{Action, CardDb, Decision, Game, PlayerId, Step, Zone};
use serde::Deserialize;
use serde_json::{json, Value};

/// 牌包里每张牌（或衍生物）的开头标记行。
const CARD_MARK: &str = "@@@@ card";
const TOKEN_MARK: &str = "@@@@ token ";

#[derive(Deserialize)]
struct NewGame {
    decks: [Vec<String>; 2],
    #[serde(default = "default_seed")]
    seed: u64,
}

fn default_seed() -> u64 {
    1
}

#[derive(Default)]
pub struct Session {
    scripts: Vec<String>,
    tokens: Vec<(String, String)>,
    game: Option<Game>,
    /// 演示里的人在这一座位
    human: u8,
    log: Vec<String>,
}

impl Session {
    /// 读入牌包。返回牌的张数。
    pub fn load(&mut self, pack: &str) -> usize {
        self.scripts.clear();
        self.tokens.clear();
        let mut cur: Option<(Option<String>, String)> = None;
        let flush = |cur: &mut Option<(Option<String>, String)>, s: &mut Self| {
            if let Some((token, text)) = cur.take() {
                match token {
                    Some(name) => s.tokens.push((name, text)),
                    None => s.scripts.push(text),
                }
            }
        };
        for line in pack.lines() {
            if line.trim_end() == CARD_MARK {
                flush(&mut cur, self);
                cur = Some((None, String::new()));
            } else if let Some(name) = line.strip_prefix(TOKEN_MARK) {
                flush(&mut cur, self);
                cur = Some((Some(name.trim().to_string()), String::new()));
            } else if let Some((_, text)) = cur.as_mut() {
                text.push_str(line);
                text.push('\n');
            }
        }
        flush(&mut cur, self);
        self.scripts.len()
    }

    fn build_db(&self) -> CardDb {
        let mut db = CardDb::from_texts(self.scripts.iter().map(String::as_str));
        for (name, text) in &self.tokens {
            db.add_token_script(name, text);
        }
        db
    }

    pub fn new_game(&mut self, req: &str) -> Result<(), String> {
        let req: NewGame = serde_json::from_str(req).map_err(|e| format!("开局参数不对：{e}"))?;
        let mut db = self.build_db();
        let mut decks = Vec::new();
        for list in &req.decks {
            let mut cards = Vec::new();
            for name in list {
                cards.push(db.get(name).map_err(|e| format!("{name}：{e}"))?);
            }
            decks.push(cards);
        }
        let mut g = Game::new(2, req.seed);
        g.set_card_library(Arc::new(CardLibrary::new(db)));
        for (p, cards) in decks.into_iter().enumerate() {
            for def in cards {
                g.create_card(PlayerId(p as _), def, Zone::Library);
            }
        }
        g.start(PlayerId(0), 7);
        self.human = 0;
        self.log.clear();
        self.game = Some(g);
        self.run_until_human();
        Ok(())
    }

    /// 人交一个答案（JSON，格式同 `Action`）。
    pub fn act(&mut self, action: &str) -> Result<(), String> {
        let action: Action = serde_json::from_str(action).map_err(|e| format!("答案格式不对：{e}"))?;
        self.submit_human(action)
    }

    /// 人不想自己答的问题，用引擎给的缺省答案。
    pub fn auto(&mut self) -> Result<(), String> {
        let g = self.game.as_ref().ok_or("还没开局")?;
        let (_, action) = mtg_engine::scenario::default_answer(g).ok_or("没有待答的问题")?;
        self.submit_human(action)
    }

    fn submit_human(&mut self, action: Action) -> Result<(), String> {
        let human = PlayerId(self.human);
        let g = self.game.as_mut().ok_or("还没开局")?;
        if g.pending().player() != Some(human) {
            return Err("现在不该你答".into());
        }
        let events = g.submit(human, action).map_err(|e| format!("引擎拒绝了这个答案：{e:?}"))?;
        self.note(&events);
        self.run_until_human();
        Ok(())
    }

    fn note(&mut self, events: &[mtg_engine::Event]) {
        for e in events {
            if let Ok(s) = serde_json::to_string(e) {
                self.log.push(s);
            }
        }
        // 只留最近的，免得越攒越大
        let n = self.log.len();
        if n > 400 {
            self.log.drain(..n - 400);
        }
    }

    /// 电脑座位和「只有让过可做」的优先权都自动走，直到轮到人真正要选。
    fn run_until_human(&mut self) {
        let human = PlayerId(self.human);
        for _ in 0..20_000 {
            let Some(g) = self.game.as_mut() else { return };
            if g.game_over.is_some() {
                return;
            }
            let d = g.pending();
            let Some(who) = d.player() else { return };
            let answer = if who == human {
                match auto_for_human(g, &d, human) {
                    Some(a) => a,
                    None => return,
                }
            } else {
                match bot_choice(g, &d, who) {
                    Some(a) => a,
                    None => return,
                }
            };
            let result = g.submit(who, answer).or_else(|_| {
                // 笨办法选出的答案不合法：改用引擎的缺省答案
                let (who, a) = mtg_engine::scenario::default_answer(g).ok_or(())?;
                g.submit(who, a).map_err(|_| ())
            });
            match result {
                Ok(events) => self.note(&events),
                Err(()) => return,
            }
        }
    }

    pub fn state(&self) -> Value {
        let Some(g) = self.game.as_ref() else { return json!({ "ready": false, "cards": self.scripts.len() }) };
        json!({
            "ready": true,
            "human": self.human,
            "view": g.view_for(PlayerId(self.human)),
            "over": g.game_over,
            "log": self.log,
        })
    }
}

/// 人的优先权上，只有「让过」可做、而且栈是空的非主要阶段，就替他过：不然一个回合要点十几下。
fn auto_for_human(g: &Game, d: &Decision, human: PlayerId) -> Option<Action> {
    let Decision::Priority { .. } = d else { return None };
    let acts = g.legal_actions(human);
    if acts.iter().all(|a| matches!(a, Action::Pass)) {
        return Some(Action::Pass);
    }
    // 有事可做，但栈是空的、又是不起眼的阶段：也替他过（要打断就在主要阶段、攻击阶段、结束阶段）
    let quiet = g.stack.is_empty() && matches!(g.step, Step::Untap | Step::Upkeep | Step::Draw | Step::BeginCombat | Step::EndCombat | Step::Cleanup);
    quiet.then_some(Action::Pass)
}

/// 一个很笨的电脑：下地 → 施放，什么都做不了就让过；能攻击的全上，不阻挡；其余问题用缺省答案。
fn bot_choice(g: &Game, d: &Decision, who: PlayerId) -> Option<Action> {
    Some(match d {
        Decision::Priority { player } => {
            let rank = |a: &Action| match a {
                Action::PlayLand { .. } => 0,
                Action::Cast { .. } => 1,
                _ => 9,
            };
            g.legal_actions(*player).into_iter().filter(|a| rank(a) < 9).min_by_key(rank).unwrap_or(Action::Pass)
        }
        Decision::DeclareAttackers { candidates, defenders, .. } => Action::DeclareAttackers { attackers: candidates.iter().map(|&c| (c, defenders[0])).collect() },
        Decision::DeclareBlockers { .. } => Action::DeclareBlockers { blocks: vec![] },
        _ => {
            let (p, a) = mtg_engine::scenario::default_answer(g)?;
            debug_assert_eq!(p, who);
            a
        }
    })
}
