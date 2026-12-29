# Tileink

High-quality offline rendering and real-time game rendering are equally important goals for Tileink's 3D renderer. See [the project roadmap](ROADMAP.md).

Deliver the requested behavior against the project's contracts. Choose the implementation and refactoring scope that make the result correct and maintainable. Preserve unrelated work. Fix the underlying cause and distinguish any remaining workaround from a verified fix.

## Research and credit

- Before choosing a technical fix or starting an experiment, consult primary sources online and check the project's earlier findings. Establish what the sources support and what the local evidence shows before deciding on an approach. Do not guess at changes or sweep parameters to find a result.
- Credit every work consulted for the decision, including background reading and approaches not adopted. Cite it where the reasoning or implementation is described. Record the authors or maintaining team, title, year or version when available, original link, and the specific idea or limitation used. Identify independent implementations, adaptations and direct reuse. Keep measurements and inferences separate from the authors' findings.
- Apply this workflow to **both 2D and 3D**, including shared code, shaders, tests, examples and documentation. Keep [CREDITS.md](CREDITS.md) and its linked subject lists in sync with the relevant design or experiment report. Cite the source near non-obvious implementations. Credit does not replace third-party license obligations.

## Third-party code and SDKs

- Reuse open-source code directly when its license permits the intended use and distribution. Check the terms for the exact files and version, record their origin, and preserve required notices, attribution and licenses.
- For restricted source, use only the principles you are permitted to study and implement them independently. Do not copy, translate or repackage restricted code in Tileink, including shaders embedded in binaries or shipped as source.
- Keep proprietary SDKs optional. The core renderer must build and run without them. Isolate SDK integrations, document how to enable them and check redistribution rights separately before bundling any SDK files.

## Acceptance criteria

- Cover a bug with a regression test that detects the original symptom. Cover a feature's semantics and edge cases. Never special-case fixtures.
- Register every new 3D reproduction or validation scene in the grouped [transport snapshot list](tests/transport_quality/scenes.rs), including scenes first built for diagnosis. Use the single snapshot loop, bake a fixed 1080p denoised Cycles 8192 SPP reference once and track the affected render PNGs. Keep numeric assertions in the separate low-level tests. See [the scene workflow](tests/transport_quality/README.md).
- Run only tests that exercise behavior affected by the current change. Never run unrelated regression tests. Select the smallest set of cases, examples and backends that covers the changed behavior and its concrete risks. A shared dependency alone does not justify a full suite. Expand only for a demonstrated impact or an explicit user request.
- Run affected tests in release mode, one test thread at a time. For Rust use `cargo test --release <filter> -- --test-threads=1`. Run `cargo fmt` and `cargo clippy --release` for Rust changes. Check the final diff.
- For rendering changes, inspect the affected output. Skip 2D and SVG checks for 3D-only work and skip 3D checks for 2D-only work. Do not run the full SVG corpus or build all examples by default. Investigate relevant image differences and provide before/after evidence for unresolved visual judgments.
- After each 3D rendering fix, rerun the reproducer and the neighboring cases at risk before committing. Inspect changed images against both the previous outputs and the fixed references. Record any regressions explicitly.
- For performance work, start with the smallest representative before/after comparison under matching conditions. Expand the benchmark matrix only when required to resolve a decision, investigate a regression or meet an explicit request. Report timings, memory and quality as relevant. Remove temporary instrumentation.
- For Windows DX12 performance runs, use [automatic Agility and DXC selection](docs/native/toolchain-discovery.md#windows-dx12-performance-runs) in the Demo and shared test host. Verify the actual loaded SDK and continuation compiler before comparing results. Label fallback runs separately. Keep the same startup checks in temporary replay programs and give separate worktrees separate Cargo target directories.
- Before a 3D optimization trial, search [the experiment log](docs/native/experiments/README.md) by algorithm, workload and settings. Reuse matching evidence. Repeat a trial only to answer an open question, validate a change, check reproducibility or honor a user request. Record why the repeat is needed.
- Log every 3D optimization trial in that directory before removing scratch data. Include rejected, inconclusive and failed variants. Record the algorithm, parameters, baseline commit, scene and camera, hardware and backend, sampling and geometry modes, quality reference, measurements, decision and conditions for another test. Separate stage timing from full frames and count extra visibility and shadow queries separately from complete paths.
- For every newly uncovered 3D light path or visual bug, add a minimal procedural case to the [3D snapshots](tests/transport_quality/README.md). Use the single Rust test and its case list. Select hybrid or path tracing through Cargo features. Bake one denoised Cycles 8192 SPP PNG at native 1920 × 1080 per case once. Reuse it across runs, modes and backends. Give a different scene or pose its own case. Track PNGs individually in `tests/transport_quality` for 3D and `src/svg/tests` for 2D. Review per-image changes in the gallery. Keep scoring and quality thresholds out of snapshot tests. Retain independent low-level correctness checks.
- Update affected documentation, including the website when public behavior changes. For documentation or tooling alone, validate the changed artifacts directly.

## Local tools

`ra-lsp` (see `API.md`) can resolve Rust symbols. The renderer's `render_with_options` can capture diagnostics. Use other tools when they answer the question more directly or a service is unavailable.
