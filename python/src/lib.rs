//! SA-engine 的 Python 接口。规则全在 mtg-engine 里，这里只做类型转换：
//! Rust 的 `Decision`／`Action`／`Event` 与 Python 的字典互转，格式同 README 里的 JSON 协议。

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use mtg_engine::db::CardLibrary as Lib;
use mtg_engine::{Action, CardDb, CardDef, Decision, Game as Engine, PlayerId, Zone};
use pyo3::exceptions::{PyIndexError, PyKeyError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::PyDict;
use pythonize::{depythonize, pythonize};

/// 每收一步都要复制局面，分配很密：mimalloc 比系统自带的分配器快。
#[global_allocator]
static ALLOC: mimalloc::MiMalloc = mimalloc::MiMalloc;

#[path = "../../crates/mtg-engine/examples/support/random_player.rs"]
mod random_player;
use random_player::{step, Rand};

pyo3::create_exception!(_native, IllegalAction, PyValueError, "The engine rejected the action; the game is unchanged.");

fn to_py<'py, T: serde::Serialize>(py: Python<'py>, v: &T) -> PyResult<Bound<'py, PyAny>> {
    pythonize(py, v).map_err(|e| PyValueError::new_err(e.to_string()))
}

/// Compiled card scripts, shared by any number of games.
#[pyclass(frozen, module = "sa_engine")]
struct CardLibrary(Arc<Lib>);

impl CardLibrary {
    fn deck(&self, names: &[String]) -> PyResult<Vec<Arc<CardDef>>> {
        self.0.with_db(|db| names.iter().map(|n| db.get(n).map_err(|e| PyKeyError::new_err(format!("{n}: {e}")))).collect())
    }
}

#[pymethods]
impl CardLibrary {
    /// Open a `cardsfolder` directory. Scripts are compiled on first use.
    #[new]
    fn new(py: Python<'_>, cardsfolder: std::path::PathBuf) -> PyResult<Self> {
        if !cardsfolder.is_dir() {
            return Err(PyValueError::new_err(format!("not a directory: {}", cardsfolder.display())));
        }
        Ok(py.detach(|| CardLibrary(Arc::new(Lib::new(CardDb::from_dir(cardsfolder))))))
    }

    /// Can the engine play this card?
    fn supports(&self, name: &str) -> bool {
        self.0.get(name).is_some()
    }

    /// The card's script text, or None if there is no such card.
    fn script(&self, name: &str) -> Option<String> {
        self.0.script_text(name)
    }
}

/// One game. Copying is cheap, so it can be used directly as a search node.
#[pyclass(module = "sa_engine", skip_from_py_object)]
#[derive(Clone)]
struct Game(Engine);

impl Game {
    fn seat(&self, seat: u8) -> PyResult<PlayerId> {
        if (seat as usize) < self.0.players.len() {
            Ok(PlayerId(seat))
        } else {
            Err(PyIndexError::new_err(format!("no seat {seat}")))
        }
    }

    fn actions(&self) -> Vec<Action> {
        match self.0.pending() {
            Decision::Priority { player } => self.0.legal_actions(player),
            _ => vec![],
        }
    }

    fn apply<'py>(&mut self, py: Python<'py>, who: PlayerId, action: Action) -> PyResult<Bound<'py, PyAny>> {
        let events = self.0.submit(who, action).map_err(|e| IllegalAction::new_err(e.to_string()))?;
        to_py(py, &events)
    }

    fn decider(&self) -> PyResult<PlayerId> {
        self.0.pending().player().ok_or_else(|| IllegalAction::new_err("the game is over"))
    }
}

fn build(lib: &Arc<Lib>, decks: &[Vec<Arc<CardDef>>], seed: u64, first: PlayerId, hand: usize) -> Engine {
    let mut g = Engine::new(decks.len(), seed);
    g.set_card_library(lib.clone());
    for (p, deck) in decks.iter().enumerate() {
        for def in deck {
            g.create_card(PlayerId(p as _), def.clone(), Zone::Library);
        }
    }
    g.start(first, hand);
    g
}

#[pymethods]
impl Game {
    /// Start a game: one deck (a list of card names) per seat. Same arguments, same game.
    #[new]
    #[pyo3(signature = (library, decks, seed = 0, first_player = 0, opening_hand = 7))]
    fn new(library: &CardLibrary, decks: Vec<Vec<String>>, seed: u64, first_player: u8, opening_hand: usize) -> PyResult<Self> {
        if decks.len() < 2 || decks.len() > 16 {
            return Err(PyValueError::new_err("need between 2 and 16 decks"));
        }
        if first_player as usize >= decks.len() {
            return Err(PyIndexError::new_err(format!("no seat {first_player}")));
        }
        let decks = decks.iter().map(|d| library.deck(d)).collect::<PyResult<Vec<_>>>()?;
        Ok(Game(build(&library.0, &decks, seed, PlayerId(first_player), opening_hand)))
    }

    /// What the engine is waiting for, as a dict with a `kind` key.
    fn pending<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        to_py(py, &self.0.pending())
    }

    /// The seat that must answer, or None when the game is over.
    #[getter]
    fn player(&self) -> Option<u8> {
        self.0.pending().player().map(|p| p.0)
    }

    /// Every legal action while someone has priority; empty for other decisions (their options are in `pending()`).
    fn legal_actions<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        to_py(py, &self.actions())
    }

    /// Answer the pending decision. Returns the ordered events. Raises IllegalAction and changes nothing if it is not legal.
    fn submit<'py>(&mut self, py: Python<'py>, action: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
        let action: Action = depythonize(action).map_err(|e| PyValueError::new_err(format!("not an action: {e}")))?;
        let who = self.decider()?;
        self.apply(py, who, action)
    }

    /// Submit `legal_actions()[index]` without converting the list to Python.
    fn submit_index<'py>(&mut self, py: Python<'py>, index: usize) -> PyResult<Bound<'py, PyAny>> {
        let who = self.decider()?;
        let action = self.actions().into_iter().nth(index).ok_or_else(|| PyIndexError::new_err(format!("no legal action {index}")))?;
        self.apply(py, who, action)
    }

    /// The engine's default answer to the pending decision, or None when the game is over.
    fn default_action<'py>(&self, py: Python<'py>) -> PyResult<Option<Bound<'py, PyAny>>> {
        mtg_engine::scenario::default_answer(&self.0).map(|(_, a)| to_py(py, &a)).transpose()
    }

    /// What this seat may see: hidden hands, libraries and face-down cards are masked.
    fn view<'py>(&self, py: Python<'py>, seat: u8) -> PyResult<Bound<'py, PyAny>> {
        to_py(py, &self.0.view_for(self.seat(seat)?))
    }

    fn life(&self, seat: u8) -> PyResult<i32> {
        Ok(self.0.player(self.seat(seat)?).life)
    }

    #[getter]
    fn turn(&self) -> u32 {
        self.0.turn
    }

    #[getter]
    fn is_over(&self) -> bool {
        self.0.game_over.is_some()
    }

    /// Winning seats, or None while the game is running. An empty list is a draw.
    #[getter]
    fn winners(&self) -> Option<Vec<u32>> {
        winners(&self.0)
    }

    /// Play uniformly random moves until the game ends or a limit is reached. Changes this game; returns the number of decisions.
    #[pyo3(signature = (seed = 0, max_steps = 20_000, max_turns = 200))]
    fn playout(&mut self, py: Python<'_>, seed: u64, max_steps: u64, max_turns: u32) -> u64 {
        let g = &mut self.0;
        py.detach(|| run(g, seed, max_steps, max_turns))
    }

    fn clone(&self) -> Self {
        Clone::clone(self)
    }

    fn __copy__(&self) -> Self {
        Clone::clone(self)
    }

    fn __deepcopy__(&self, _memo: &Bound<'_, PyDict>) -> Self {
        Clone::clone(self)
    }

    fn __repr__(&self) -> String {
        let life: Vec<_> = self.0.players.iter().map(|p| p.life.to_string()).collect();
        format!("<sa_engine.Game turn={} life={} over={}>", self.0.turn, life.join(":"), if self.is_over() { "True" } else { "False" })
    }
}

/// 赢家的座位号。不用 `Vec<u8>`：PyO3 会把它变成 bytes，不是列表。
fn winners(g: &Engine) -> Option<Vec<u32>> {
    g.game_over.as_ref().map(|w| w.iter().map(|p| p.0 as u32).collect())
}

fn run(g: &mut Engine, seed: u64, max_steps: u64, max_turns: u32) -> u64 {
    let mut r = Rand::new(seed);
    let mut steps = 0;
    while g.game_over.is_none() && steps < max_steps && g.turn <= max_turns && step(g, &mut r) {
        steps += 1;
    }
    steps
}

/// Play `games` random games on `threads` native threads with the GIL released.
/// Returns one `(winners or None, turns, decisions)` tuple per seed, in seed order.
#[pyfunction]
#[pyo3(signature = (library, decks, games, threads = 1, seed = 0, max_steps = 20_000, max_turns = 200))]
#[allow(clippy::type_complexity, clippy::too_many_arguments)]
fn random_games(
    py: Python<'_>,
    library: &CardLibrary,
    decks: Vec<Vec<String>>,
    games: u64,
    threads: usize,
    seed: u64,
    max_steps: u64,
    max_turns: u32,
) -> PyResult<Vec<(Option<Vec<u32>>, u32, u64)>> {
    if decks.len() < 2 || decks.len() > 16 {
        return Err(PyValueError::new_err("need between 2 and 16 decks"));
    }
    let decks = decks.iter().map(|d| library.deck(d)).collect::<PyResult<Vec<_>>>()?;
    let lib = &library.0;
    let next = AtomicU64::new(0);
    let mut out = py.detach(|| {
        std::thread::scope(|s| {
            let hs: Vec<_> = (0..threads.max(1))
                .map(|_| {
                    s.spawn(|| {
                        let mut mine = Vec::new();
                        loop {
                            let i = next.fetch_add(1, Ordering::Relaxed);
                            if i >= games {
                                return mine;
                            }
                            let sd = seed.wrapping_add(i);
                            let mut g = build(lib, &decks, sd, PlayerId((sd % decks.len() as u64) as _), 7);
                            let n = run(&mut g, sd, max_steps, max_turns);
                            mine.push((i, (winners(&g), g.turn, n)));
                        }
                    })
                })
                .collect();
            hs.into_iter().flat_map(|h| h.join().expect("playout thread panicked")).collect::<Vec<_>>()
        })
    });
    out.sort_by_key(|(i, _)| *i);
    Ok(out.into_iter().map(|(_, r)| r).collect())
}

#[pymodule]
fn _native(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<CardLibrary>()?;
    m.add_class::<Game>()?;
    m.add_function(wrap_pyfunction!(random_games, m)?)?;
    m.add("IllegalAction", m.py().get_type::<IllegalAction>())
}
