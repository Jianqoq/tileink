# Contributing to Tileink

Thank you for helping improve Tileink. The project is early-stage, so changes should favor clear,
correct semantics and long-term maintainability over compatibility shims or fixture-specific fixes.

## Sources and credit

For 2D, 3D and shared work, consult original papers, specifications or upstream documentation online before choosing a solution. Check existing project results first. Cite every work consulted for the decision, including alternatives that were rejected. Update [CREDITS.md](CREDITS.md) or the relevant linked list with the authors or maintaining team, title, year or version, source and contribution. Cite the work where the decision is explained. Keep project measurements distinct from published results and preserve any required third-party notices.

## Development workflow

1. Fork the repository and create a focused branch from `main`.
2. Add semantic tests and edge cases for new behavior. Add a regression test before fixing a bug.
3. Document why a behavior or invariant changed and whether a fix addresses the root cause.
4. Keep commits focused and open a pull request with the motivation, user impact, and validation.

Run the required checks locally before opening a pull request:

```powershell
cargo test --release -- --test-threads=1
cargo fmt --all --check
cargo clippy --release --all-targets -- -D warnings
```

Rendering changes must also run the release examples and complete SVG matrix documented in
[`AGENTS.md`](AGENTS.md). Measure performance changes in the affected application workload
and remove temporary measurement code after collecting evidence.

## Pull requests

- Keep unrelated work in separate pull requests.
- Resolve all review conversations and keep required checks green.
- Do not commit generated build output, credentials, private keys, or local configuration.
- Contributions are licensed under the repository's `MIT OR Apache-2.0` terms unless explicitly
  stated otherwise.

Security vulnerabilities must follow [`SECURITY.md`](SECURITY.md) instead of a public issue.

## Releases

1. Move the completed release notes from `Unreleased` into a dated entry in
   [`CHANGELOG.md`](CHANGELOG.md).
2. Update the package version in `Cargo.toml` and `Cargo.lock`.
3. Run the complete release checks, SVG matrix, examples, Clippy, formatting, and
   `cargo package` verification.
4. Merge and push the exact release commit to `main` before publishing. Never publish from a
   commit that is not reachable from the remote default branch.
5. Tag that commit as `v<version>` and push the immutable release tag.
6. Run `cargo publish` from a clean checkout, then confirm that crates.io resolves the new version.

crates.io versions cannot be overwritten. If a published artifact is incomplete, yank it and
publish a corrected patch version instead of attempting to reuse the version number.
