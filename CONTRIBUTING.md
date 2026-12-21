# Contributing to Cut

Cut is a clean-room implementation. The one hard rule: **no ByteDance
proprietary code, assets, or copied implementation details** — the
reverse-engineering archive informs architecture only.

## Running

```bash
cargo run --bin studio -- examples/demo/demo.project.json
```

## Before submitting

- `cargo test --all-targets` must pass. The core suite includes
  pixel-parity regression tests of preview vs export — if you change the
  render pipeline, bump `CACHE_SCHEMA_VERSION` in `src/render/ffmpeg.rs`
  or the segment cache silently masks your fix
- `cargo clippy --all-targets -- -D warnings` must stay clean
- Comment style: explain why, not what. The codebase favors contract
  documentation on non-obvious mechanics over line narration.

## Verification culture

Features land with empirical proof, not just compiling code: numeric
checks against ffmpeg output, end-to-end drives of the studio through
its control channel, regression tests for every bug fixed. If you fix a
bug, the test that would have caught it comes with the fix.

For a broader randomized export smoke run use:

```bash
python3 scripts/fuzz-export.py examples/showcase/showcase.project.json 10
```

The script is deterministic per seed, writes temporary projects/exports under
`/tmp`, and reports duration mismatches as well as hard export failures.

Manual catalog smoke harnesses live as Cargo examples and are useful when
changing the render pipeline:

```bash
cargo run --example blendsweep
cargo run --example effsweep
cargo run --example masksweep
cargo run --example transweep
cargo run --example timepreview
```

They print aggregate pass/fail lines rather than integrating into the normal
test suite because the full catalogs are comparatively slow.

## Architecture docs

`docs/architecture.md` is the orientation map — read it before touching
the render pipeline, the preview streaming path, or the command engine.
