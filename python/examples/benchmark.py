"""How much the Python layer costs, and how native playouts scale with threads.

    python examples/benchmark.py ../cards/cardsfolder [seconds per case]
"""

import os
import random
import sys
import time

import sa_engine

RED = ["Mountain"] * 17 + ["Lightning Bolt"] * 4 + ["Shock"] * 4 + ["Raging Goblin"] * 5 + ["Gray Ogre"] * 5 + ["Hill Giant"] * 5
GREEN = ["Forest"] * 17 + ["Llanowar Elves"] * 4 + ["Grizzly Bears"] * 5 + ["Giant Growth"] * 4 + ["Centaur Courser"] * 5 + ["Craw Wurm"] * 5


def python_loop(lib, seconds):
    """Every decision goes through Python: legal_actions() as dicts, then submit()."""
    start, games, steps = time.perf_counter(), 0, 0
    while time.perf_counter() - start < seconds:
        game, rng = sa_engine.Game(lib, [RED, GREEN], seed=games), random.Random(games)
        while not game.is_over:
            actions = game.legal_actions()
            game.submit(rng.choice(actions) if actions else game.default_action())
            steps += 1
        games += 1
    spent = time.perf_counter() - start
    return games / spent, steps / spent


def native(lib, threads, seconds):
    """Whole games in Rust with the GIL released."""
    batch, start, games, steps = 8 * threads, time.perf_counter(), 0, 0
    while time.perf_counter() - start < seconds:
        out = sa_engine.random_games(lib, [RED, GREEN], batch, threads=threads, seed=games)
        games += batch
        steps += sum(n for _, _, n in out)
    spent = time.perf_counter() - start
    return games / spent, steps / spent


def main():
    lib = sa_engine.CardLibrary(sys.argv[1])
    seconds = float(sys.argv[2]) if len(sys.argv) > 2 else 5
    print(f"{'python loop':<16}{'%8.1f games/s %10.0f decisions/s' % python_loop(lib, seconds)}")
    for t in sorted({1, 4, os.cpu_count() or 1}):
        print(f"{f'native x{t}':<16}{'%8.1f games/s %10.0f decisions/s' % native(lib, t, seconds)}")


if __name__ == "__main__":
    main()
