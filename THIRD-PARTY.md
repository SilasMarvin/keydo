# Third-party notices

Keydo’s code and the portions adapted from [Helix](https://github.com/helix-editor/helix)
are covered by the [Mozilla Public License 2.0](LICENSE). The notices below apply to
the corresponding upstream material.

We do our best to keep these notices up to date, but we may have missed something.
If you spot a missing or outdated credit, please open an issue or a pull request.

| Material in Keydo | Source | Notice |
| --- | --- | --- |
| Grapheme traversal in `keydo_core` | Nathan Vegdahl’s [Led](https://github.com/cessen/led/blob/c4fa72405f510b7fd16052f90a598c429b3104a6/src/graphemes.rs) | [MIT](crates/keydo_core/licenses/led.LICENSE) |
| Python queries adapted via Helix | [tree-sitter-python](https://github.com/tree-sitter/tree-sitter-python/tree/26855eabccb19c6abf499fbc5b8dc7cc9ab8bc64/queries) | [MIT](crates/keydo_core/queries/python/LICENSE) |
| Rust queries adapted via Helix | [tree-sitter-rust](https://github.com/tree-sitter/tree-sitter-rust/tree/261b20226c04ef601adbdf185a800512a5f66291/queries) | [MIT](crates/keydo_core/queries/rust/LICENSE) |
| Markdown inline highlights | [tree-sitter-markdown](https://github.com/tree-sitter-grammars/tree-sitter-markdown/tree/f969cd3ae3f9fbd4e43205431d0ae286014c05b5) | [MIT](crates/keydo_core/queries/licenses/tree-sitter-markdown.license) |
| Markdown injections and inline highlights and YAML injections adapted via [Helix](https://github.com/helix-editor/helix/commit/ea04220874a262c2a2d64f8eb9e9cb3124eb0886) | [nvim-treesitter](https://github.com/nvim-treesitter/nvim-treesitter/tree/002084b1bea4311fdac184f080206bf890937d80/queries) | [Apache 2.0](crates/keydo_core/queries/licenses/nvim-treesitter.license) |
| Elixir, GN and Pkl queries via Helix | The Elixir Team, Will Cassella, and Apple and the Pkl authors | Apache 2.0, in [Elixir](crates/keydo_core/queries/elixir/highlights.scm), [GN](crates/keydo_core/queries/gn/highlights.scm) and [Pkl](crates/keydo_core/queries/pkl/highlights.scm) |
| D queries via Helix | Garrett D’Amore’s [tree-sitter-d](https://github.com/gdamore/tree-sitter-d) | [MIT](crates/keydo_core/queries/d/LICENSE) |
| Standard ML queries via Helix | Matthew Fluet | MIT, in [the file](crates/keydo_core/queries/sml/highlights.scm) |
| Snakemake queries via Helix | [tree-sitter-snakemake](https://github.com/osthomas/tree-sitter-snakemake) | [MIT](crates/keydo_core/queries/snakemake/LICENSE) |
| Elvish queries via Helix | Tobias Frilling | 0BSD, in [the file](crates/keydo_core/queries/elvish/highlights.scm) |
| Lean highlights, injections and locals | [tree-sitter-lean](https://github.com/Julian/tree-sitter-lean/tree/0d28e5d6e8c4755f5df7ef9bde3b6ec6f59fae94) | [MIT](crates/keydo_core/queries/lean/LICENSE) |
| Catppuccin Mocha, Macchiato, Frappé and Latte | [Catppuccin](https://github.com/catppuccin/catppuccin) | [MIT](crates/keydo_core/licenses/catppuccin.LICENSE) |
| Noctis Bordo and Noctis Lux | Liviu Schera’s [Noctis](https://github.com/liviuschera/noctis) | [MIT](crates/keydo_core/licenses/noctis.LICENSE) |
| Unicode input abbreviations | [vscode-lean4](plugins/keydo_unicode_input/data/README.md) | [Apache 2.0](plugins/keydo_unicode_input/data/LICENSE) |

The other languages, their [queries](crates/keydo_core/queries/) and the language server
definitions come from [Helix](https://github.com/helix-editor/helix/tree/ffcec2edeb996a0169ca50e5d3e707cf1a1fb4b4), under the MPL. Every indent query except Lean's, and the Rust and Python indent test corpora,
also come from Helix. The [rope diff](crates/keydo_core/src/diff.rs) adapts Helix's
`compare_ropes`.

The [Terminal](crates/keydo_core/src/theme/terminal.rs) and
[Tokyo Night](crates/keydo_core/src/theme/tokyo_night.rs) themes adapt
NNB’s Base16 and Paul Graydon’s Tokyo Night themes for Helix respectively.
