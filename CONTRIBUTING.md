# Contributing to SA-engine

Issues and pull requests in English or Chinese are both welcome.

## Before you change rules code

- Read the module map at the top of [`crates/mtg-engine/src/lib.rs`](crates/mtg-engine/src/lib.rs) and put new code in the domain it belongs to.
- One rule lives in one place. Ordering goes in `order/`, allocation in `allocate.rs`, last-known information in `lki.rs`. Reuse them instead of adding a special case for one card.
- The card compiler is all or nothing. If a script line uses something the engine does not support, reject the card with a clear reason; never run it half understood.
- Cite the Comprehensive Rules number (for example `613.8`, `702.85a`) in comments where a rule decides the behaviour.

## Verification

```bash
sh scripts/fetch-forge-cards.sh        # once, card scripts into ../forge
cargo test
cargo run --release --bin card-coverage -- ../forge/forge-gui/res/cardsfolder
cargo run --release --example fuzz -- ../forge/forge-gui/res/cardsfolder 100
```

A rules fix should come with a test: a JSON scenario in the matching spec under `docs/开发者/引擎/规格/`,
or a Rust test under `crates/mtg-engine/tests/`. Test card scripts go in `crates/mtg-engine/tests/cards/<first letter>/`.

## Pull requests

- Keep one change per pull request.
- Sign off your commits (`git commit -s`, [Developer Certificate of Origin](https://developercertificate.org/)).

## License

By contributing you agree that your contribution is dual-licensed under MIT or Apache-2.0, like the rest of the code.
Card-script fixtures you add under `crates/mtg-engine/tests/` are GPL-3.0-or-later, see [NOTICE](NOTICE).
