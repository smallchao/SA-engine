"""Flat Monte Carlo player against a random player: clone, try each action, play out, keep the best.

It shows how to use a Game as a search node. The search clones the full state, hidden cards
included, so the searching seat effectively sees through the opponent's hand.

    python examples/mcts.py ../cards/cardsfolder
"""

import random
import sys

import sa_engine

RED = ["Mountain"] * 17 + ["Lightning Bolt"] * 4 + ["Shock"] * 4 + ["Raging Goblin"] * 5 + ["Hill Giant"] * 10


def search(game, me, playouts, rng):
    n = len(game.legal_actions())
    if n == 1:
        return 0
    score = [0] * n
    for i in range(n):
        for _ in range(playouts):
            node = game.clone()
            node.submit_index(i)
            node.playout(seed=rng.getrandbits(63))
            score[i] += node.winners == [me]
    return max(range(n), key=score.__getitem__)


def main():
    lib = sa_engine.CardLibrary(sys.argv[1])
    game = sa_engine.Game(lib, [RED, RED], seed=1)
    rng = random.Random(1)
    while not game.is_over:
        options = len(game.legal_actions())
        if not options:
            game.submit(game.default_action())
        elif game.player == 0:
            game.submit_index(search(game, 0, 4, rng))
        else:
            game.submit_index(rng.randrange(options))
    print(game, "winners:", game.winners)


if __name__ == "__main__":
    main()
