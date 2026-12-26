# SA-engine for Python

Python bindings for [SA-engine](https://github.com/smallchao/SA-engine), a deterministic *Magic: The Gathering* rules engine written in Rust. Decisions, actions and events are plain dicts in the same shape as the engine's JSON protocol.

## Install

Not on PyPI yet. Build from a clone; this needs Python 3.10+ and [Rust](https://rustup.rs/):

```bash
git clone https://github.com/smallchao/SA-engine.git
pip install ./SA-engine/python
```

The card scripts are not inside the package. Point `CardLibrary` at the `cards/cardsfolder` directory of the clone.

## Play a game

```python
import random
import sa_engine

lib = sa_engine.CardLibrary("SA-engine/cards/cardsfolder")
red = ["Mountain"] * 17 + ["Lightning Bolt"] * 4 + ["Raging Goblin"] * 9 + ["Hill Giant"] * 10

game = sa_engine.Game(lib, [red, red], seed=42)
while not game.is_over:
    actions = game.legal_actions()              # non-empty while someone has priority
    if actions:
        events = game.submit(random.choice(actions))
    else:
        events = game.submit(game.default_action())   # attacks, blocks, mulligans, picks...
print(game.winners)
```

## API

| | |
|---|---|
| `CardLibrary(path)` | Compiles scripts on first use. `supports(name)`, `script(name)` |
| `Game(library, decks, seed, first_player, opening_hand)` | 2 to 16 seats, one list of card names per seat |
| `game.pending()` | The decision being asked, with its full range of legal answers |
| `game.legal_actions()` | Every legal action while someone has priority |
| `game.submit(action)` | Returns the ordered events; raises `IllegalAction` and changes nothing if illegal |
| `game.submit_index(i)` | Same as submitting `legal_actions()[i]`, without converting the list |
| `game.default_action()` | A legal default answer to any decision |
| `game.view(seat)` | What that seat may see. Use this, not `submit()`'s events, as an agent's observation |
| `game.clone()` | A cheap independent copy; `copy.copy` and `copy.deepcopy` work too |
| `game.playout(seed)` | Random moves to the end, in Rust, with the GIL released |
| `random_games(library, decks, games, threads)` | Many random games on native threads; the result does not depend on `threads` |

`submit()` returns everything that happened, including cards the opponent drew. Do not feed those events to an agent that should not see them.

## Examples and tests

```bash
python examples/mcts.py ../cards/cardsfolder         # search with clone() and playout()
python examples/benchmark.py ../cards/cardsfolder    # speed on your machine
pip install pytest && pytest tests
```
