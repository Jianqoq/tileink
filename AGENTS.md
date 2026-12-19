# Tileink

High-quality offline rendering and real-time game rendering are equally important goals for Tileink's 3D renderer. See [the project roadmap](ROADMAP.md).

Deliver the requested behavior against the project's contracts. Choose the implementation and refactoring scope that make the result correct and maintainable. Preserve unrelated work. Fix the underlying cause and distinguish any remaining workaround from a verified fix.

## Acceptance criteria

- Cover a bug with a regression test that detects the original symptom. Cover a feature's semantics and edge cases. Never special-case fixtures.
- Run affected tests in release mode, one test thread at a time. For Rust use `cargo test --release <filter> -- --test-threads=1` and expand to relevant suites and backends. Run `cargo fmt` and `cargo clippy --release` for Rust changes. Check the final diff.
- For rendering changes, run the full SVG corpus and examples. On Windows use `scripts/ps1/run_svg_tests.ps1` and `scripts/ps1/run_examples.ps1`. The examples script builds them. Exercise affected examples and inspect their output. Investigate image differences against intended behavior, including possible inaccuracies in resvg references. Provide before/after evidence for unresolved visual judgments.
- For performance work, compare the affected application workload before and after under matching conditions. Report timings, memory and quality as relevant. Investigate regressions and remove temporary instrumentation.
- Update affected documentation, including the website when public behavior changes. For documentation or tooling alone, validate the changed artifacts directly.

## Local tools

`ra-lsp` (see `API.md`) can resolve Rust symbols. The renderer's `render_with_options` can capture diagnostics. Use other tools when they answer the question more directly or a service is unavailable.
