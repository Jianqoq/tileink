# Tileink

High-quality offline rendering and real-time game rendering are equally important goals for Tileink's 3D renderer. See [the project roadmap](ROADMAP.md).

Deliver the requested behavior against the project's contracts. Choose the implementation and refactoring scope that make the result correct and maintainable. Preserve unrelated work. Fix the underlying cause and distinguish any remaining workaround from a verified fix.

## Acceptance criteria

- Cover a bug with a regression test that detects the original symptom. Cover a feature's semantics and edge cases. Never special-case fixtures.
- Run only tests that exercise behavior affected by the current change. Never run unrelated regression tests. Select the smallest set of cases, examples and backends that covers the changed behavior and its concrete risks. A shared dependency alone does not justify a full suite. Expand only for a demonstrated impact or an explicit user request.
- Run affected tests in release mode, one test thread at a time. For Rust use `cargo test --release <filter> -- --test-threads=1`. Run `cargo fmt` and `cargo clippy --release` for Rust changes. Check the final diff.
- For rendering changes, inspect the affected output. Skip 2D and SVG checks for 3D-only work and skip 3D checks for 2D-only work. Do not run the full SVG corpus or build all examples by default. Investigate relevant image differences and provide before/after evidence for unresolved visual judgments.
- For performance work, start with the smallest representative before/after comparison under matching conditions. Expand the benchmark matrix only when required to resolve a decision, investigate a regression or meet an explicit request. Report timings, memory and quality as relevant. Remove temporary instrumentation.
- Update affected documentation, including the website when public behavior changes. For documentation or tooling alone, validate the changed artifacts directly.

## Local tools

`ra-lsp` (see `API.md`) can resolve Rust symbols. The renderer's `render_with_options` can capture diagnostics. Use other tools when they answer the question more directly or a service is unavailable.
