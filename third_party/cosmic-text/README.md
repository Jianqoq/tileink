# Tileink's COSMIC Text snapshot

This crate packages the [COSMIC Text upstream source](https://github.com/pop-os/cosmic-text/tree/f9a7e68750a19b0128723791143f7851954b8fa8)
for Tileink. The chosen revision contains the last-line ellipsis fix used by
Tileink and the explicit base direction API used by native UI consumers.

The Rust sources are copied verbatim from the linked commit. The Cargo
manifest changes the package name and distribution metadata. The library
retains the Rust name `cosmic_text`, upstream feature definitions, and
runtime dependencies. Fonts, examples, benchmarks, and development
dependencies are omitted from this snapshot.

COSMIC Text is copyright System76 and its contributors. It is available under
[MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE). Both upstream license
files are included. This snapshot is distributed by the Tileink project.
