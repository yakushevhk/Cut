# Contributing to Cut

Cut is a clean-room implementation. The one hard rule: **no ByteDance
proprietary code, assets, or copied implementation details** — the
reverse-engineering archive informs architecture only.

## Running

```bash
cargo run --bin studio -- examples/demo/demo.project.json
```

## Before submitting

- `cargo test` must pass (135 tests; the core suite includes pixel-parity
  regression tests of preview vs export — if you change the render
  pipeline, bump `CACHE_SCHEMA_VERSION` in `src/render/ffmpeg.rs` or the
  segment cache silently masks your fix)
- `cargo clippy` with zero warnings
- Comment style: explain why, not what. The codebase favors contract
  documentation on non-obvious mechanics over line narration.

## Verification culture

Features land with empirical proof, not just compiling code: numeric
checks against ffmpeg output, end-to-end drives of the studio through
its control channel, regression tests for every bug fixed. If you fix a
bug, the test that would have caught it comes with the fix.

## Architecture docs

`docs/architecture.md` is the orientation map — read it before touching
the render pipeline, the preview streaming path, or the command engine.
