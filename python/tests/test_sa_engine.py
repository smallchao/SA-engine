import copy
import pathlib
import random

import pytest
import sa_engine

CARDS = pathlib.Path(__file__).resolve().parents[2] / "cards" / "cardsfolder"
RED = ["Mountain"] * 17 + ["Lightning Bolt"] * 4 + ["Shock"] * 4 + ["Raging Goblin"] * 5 + ["Hill Giant"] * 10
GREEN = ["Forest"] * 17 + ["Llanowar Elves"] * 4 + ["Grizzly Bears"] * 9 + ["Craw Wurm"] * 10


@pytest.fixture(scope="session")
def lib():
    return sa_engine.CardLibrary(CARDS)


def drive(game, seed):
    """Play to the end through the Python API and return every event."""
    rng = random.Random(seed)
    log = []
    while not game.is_over and game.turn < 100:
        actions = game.legal_actions()
        if actions:
            log += game.submit(rng.choice(actions))
        else:
            log += game.submit(game.default_action())
    return log


def to_priority(game):
    while game.pending()["kind"] != "priority":
        game.submit(game.default_action())
    return game


def test_library(lib):
    assert lib.supports("Lightning Bolt")
    assert not lib.supports("No Such Card")
    assert "NumDmg$ 3" in lib.script("Lightning Bolt")
    assert lib.script("No Such Card") is None


def test_bad_arguments(lib):
    with pytest.raises(ValueError):
        sa_engine.CardLibrary("no/such/dir")
    with pytest.raises(KeyError, match="No Such Card"):
        sa_engine.Game(lib, [["No Such Card"], RED])
    with pytest.raises(ValueError):
        sa_engine.Game(lib, [RED])
    with pytest.raises(IndexError):
        sa_engine.Game(lib, [RED, GREEN], first_player=2)
    with pytest.raises(IndexError):
        sa_engine.Game(lib, [RED, GREEN]).view(5)


def test_full_game_is_deterministic(lib):
    a, b = (sa_engine.Game(lib, [RED, GREEN], seed=7) for _ in range(2))
    assert drive(a, 1) == drive(b, 1)
    assert a.is_over and a.winners == b.winners
    assert a.winners in ([0], [1], [])
    assert a.player is None and a.default_action() is None and a.legal_actions() == []


def test_illegal_action_changes_nothing(lib):
    g = to_priority(sa_engine.Game(lib, [RED, GREEN], seed=3))
    before = g.view(0), g.view(1)
    with pytest.raises(sa_engine.IllegalAction):
        g.submit({"kind": "declareBlockers", "blocks": []})
    with pytest.raises(ValueError):
        g.submit({"kind": "not a kind"})
    with pytest.raises(IndexError):
        g.submit_index(10_000)
    assert (g.view(0), g.view(1)) == before


def test_submit_index_matches_submit(lib):
    a = to_priority(sa_engine.Game(lib, [RED, GREEN], seed=5))
    b = a.clone()
    i = len(a.legal_actions()) - 1
    assert a.submit(a.legal_actions()[i]) == b.submit_index(i)
    assert a.view(0) == b.view(0)


@pytest.mark.parametrize("dup", [lambda g: g.clone(), copy.copy, copy.deepcopy])
def test_clone_is_independent(lib, dup):
    g = to_priority(sa_engine.Game(lib, [RED, GREEN], seed=11))
    before = g.view(0)
    branch = dup(g)
    branch.playout(seed=1)
    assert branch.is_over
    assert g.view(0) == before


def test_view_hides_the_other_hand(lib):
    g = to_priority(sa_engine.Game(lib, [RED, GREEN], seed=2))
    mine, theirs = str(g.view(0)), str(g.view(1))
    assert not any(n in mine for n in set(GREEN))
    assert not any(n in theirs for n in set(RED))


def test_random_games_do_not_depend_on_threads(lib):
    one = sa_engine.random_games(lib, [RED, GREEN], 12, threads=1, seed=100)
    four = sa_engine.random_games(lib, [RED, GREEN], 12, threads=4, seed=100)
    assert one == four and len(one) == 12
    assert all(winners in ([0], [1], []) for winners, _, _ in one)
