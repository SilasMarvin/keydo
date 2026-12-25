# Changing Languages and Themes

Languages, themes and language servers are Rust values in your editor. It starts with the ones
Keydo bundles. Add to them or edit them in `src/main.rs`, on the builder:

```rust
fn build_editor() -> Result<Editor, keydo::Error> {
    let mut config = GlobalConfig::new(Arc::new(HelixMovementFactory), keydo_multiplexer::detect());
    config.theme = ThemeConfig::from_env();

    // And the other plugins, as the starter adds them.
    let mut builder = EditorBuilder::new(config).add_plugin(CoreActionsPlugin::new())?;

    let noctis = builder.catalog_mut::<Theme>().get_mut(NOCTIS_BORDO)?;
    noctis.set_syntax("keyword", Color::from_u32(0xf7ab72));

    Ok(builder.build()?)
}
```

The builder is a `keydo_core::editor::EditorBuilder`. A catalog edit fails with a `CatalogError`,
which `keydo::Error` converts from, as it does from the builder's errors.

`catalog_mut::<T>()` gives the catalog of one kind of definition:

| Kind | From |
| --- | --- |
| `Theme` | `keydo_core::theme` |
| `LanguageConfig` | `keydo_core::syntax::config` |
| `ServerConfig` | `keydo_lsp::config`, see [Configuring a language server](language-servers.md) |

Every catalog has:

- `get_mut(name)` edits an entry in place.
- `add(entry)` adds one under a new name.
- `set(entry)` replaces any of the same name.
- `remove(name)` drops one.

A name that is missing, or already taken for `add`, is an error.

Edits apply in the order they are written, so make them after adding your plugins. `build()`
checks the result, which `keydo::run` then serves. The starter's test calls it, so `cargo test`
reports a mistake before you install. Afterwards run `kdc --install --config .` and restart the
workspace server.

## Themes

The starter uses `config.theme = ThemeConfig::from_env()`, so you can change theme without
rebuilding. Try themes with the theme picker, then set `KEYDO_THEME` to the name of the one to keep:

```sh
export KEYDO_THEME=tokyo_night # in fish: set -Ux KEYDO_THEME tokyo_night
```

Each workspace server reads it once, from the terminal that starts it, so a running one keeps its
theme until it restarts. If the editor has no theme by that name, it logs a warning and starts in
the default.

Set `config.theme = ThemeConfig::new("name")` to fix the theme in your editor instead. The bundled
ones are:

| Family | Names |
| --- | --- |
| Ayu | `ayu_dark`, `ayu_mirage`, `ayu_light` |
| Catppuccin | `catppuccin_mocha`, `catppuccin_macchiato`, `catppuccin_frappe`, `catppuccin_latte` |
| Everforest | `everforest_dark`, `everforest_light` |
| Flexoki | `flexoki_dark`, `flexoki_light` |
| GitHub | `github_dark`, `github_dark_dimmed`, `github_dark_high_contrast`, `github_light`, `github_light_high_contrast` |
| Gruvbox | `gruvbox_dark`, `gruvbox_dark_hard`, `gruvbox_light`, `gruvbox_material_dark` |
| Iceberg | `iceberg_dark`, `iceberg_light` |
| Kanagawa | `kanagawa_wave`, `kanagawa_dragon`, `kanagawa_lotus` |
| Nightfox | `nightfox`, `carbonfox` |
| Noctis | `noctis_bordo`, `noctis_lux` |
| One | `one_dark`, `one_light` |
| Rosé Pine | `rose_pine`, `rose_pine_moon`, `rose_pine_dawn` |
| Solarized | `solarized_dark`, `solarized_light` |
| Tokyo Night | `tokyo_night`, `tokyo_night_storm`, `tokyo_night_moon`, `tokyo_night_day` |
| Others | `dark_plus`, `dracula`, `material_palenight`, `monokai`, `night_owl`, `nord`, `poimandres`, `sonokai`, `terminal`, `vesper` |

To change one color wherever a bundled theme uses it, change it in the theme's palette and
replace the theme. `Noctis` (`bordo()` and `lux()`) and `TokyoNight` (`default()`, `storm()`,
`moon()` and `day()`) have palettes. Edit the others style by style.

```rust
let mut colors = Noctis::bordo();
colors.keyword = Color::from_u32(0xf7ab72);
builder.catalog_mut().set(colors.theme(NOCTIS_BORDO));
```

This starts again from the bundled theme, so make edits to single styles after it.

To make a theme from another, clone it:

```rust
let themes = builder.catalog_mut::<Theme>();
let mut dusk = themes.get(NOCTIS_BORDO)?.clone().renamed("dusk");
dusk.set(ui::BACKGROUND, Style::new().bg(Color::from_u32(0x1b1720)));
themes.add(dusk)?;
```

A theme styles three things:

```rust
theme.set(ui::BORDER, Style::new().fg(gray)); // the editor itself
theme.set_mode("insert", Style::new().fg(black).bg(green)); // one mode's block in the status line
theme.set_syntax("keyword.control", pink); // code
```

The editor's own styles are constants in
[`keydo_core::theme::ui`](../../crates/keydo_core/src/theme/ui.rs), which says what each one draws
and how it looks when a theme leaves it out. Modes and syntax scopes are names, since plugins add
modes and highlight queries name scopes. A mode without a style takes `ui::STATUSLINE_MODE`, and
`keyword.control` without one takes that of `keyword`.

`Theme::new("name").with([...]).with_modes([...]).with_syntax([...])` starts from nothing. `Color`
and `Style` come from `keydo_core::plugin::deps::ratatui::style`.

The cursor's line and the gutter beside it are tinted in the themes that color them. To turn that
off in every theme, set `config.editor.cursorline = false`.

The status line takes `ui::STATUSLINE_INACTIVE` while the terminal does not have focus. A segment
styled with `bar_style`, `mode_style`, `accent_style` or `accent_text_style` from
`keydo_status_line` follows it. This needs a terminal that
[reports focus](multiplexers.md#focus).

### Styles in a plugin

Draw in the styles in `ui` where one fits, so the plugin follows every theme. For anything else,
declare a constant with the style to fall back to:

```rust
/// The marker beside a breakpoint.
pub const BREAKPOINT: StyleKey = StyleKey::like("my_debugger.breakpoint", &ui::ERROR);
```

Draw it with `theme.get(BREAKPOINT)`. A user changes it with `theme.set(my_debugger::BREAKPOINT, ..)`.
Begin the name with the plugin's, since two keys with one name share a style.

The window fills a floating widget with `ui::POPUP`. One that is a list beside the text, as
completion is, fills itself with `theme.surface(ui::MENU)` instead.

## Languages

Keydo bundles [definitions](../../crates/keydo_core/src/syntax/config/bundled/mod.rs) for about 340
languages, ported from Helix. Add one it lacks:

```rust
let mut roc = LanguageConfig::new("roc");
roc.file_types = vec!["roc".into(), FileType::Glob("roc/config".into())];
roc.grammar = Some(Grammar::git(
    "roc",
    "https://github.com/faldor20/tree-sitter-roc",
    "<commit>",
));
roc.comment_tokens = vec!["#".into()];
roc.queries.highlights = include_str!("../queries/roc/highlights.scm").into();
builder.catalog_mut().add(roc)?;
```

A language with block comments names what opens and closes them:
`c.block_comment_tokens = vec![BlockComment::new("/*", "*/")];`

A glob matches the end of the path, or all of it when it starts with `/`. It beats an extension.

Install the editor, then fetch and build the grammars you use:

```sh
kdc --grammar --fetch roc rust markdown
kdc --grammar --build roc rust markdown
```

Languages embedded in the ones you name come with them, such as HTML in Markdown. With no names
these take every grammar, which needs about 2 GB. Both run in the installed editor, which is what
knows its languages. `kdc --health` shows which grammars are built and whether each language's
queries compile.

A language's `editor` settings, such as its indentation, override the ones in your `EditorConfig`.
Edit them on the language.

If two languages claim one extension or shebang, the one added or set last gets it.

To leave out a language, remove it. To keep its settings without a grammar, and so without
highlighting, set `grammar` to `None`.

```rust
builder.catalog_mut::<LanguageConfig>().remove("lean")?;
```

## Queries

`append` adds patterns to a query. A later highlight pattern wins over an earlier one for the
same text, so that is also how to change what a bundled pattern does. Assign to replace a query.

```rust
let rust = builder.catalog_mut::<LanguageConfig>().get_mut("rust")?;
rust.queries.highlights.append("(macro_invocation) @function.macro");
rust.queries.injections = include_str!("../queries/rust/injections.scm").into();
```

A language's `indents` query computes new lines' indentation; see [Indentation](indentation.md).

Its `textobjects` query marks the functions, types, arguments and so on that `m i f` selects and `] f`
goes to in Helix movement. Capture the whole of one as `around` and its body as `inside`:

```scheme
(function_definition
  body: (_) @function.inside) @function.around
```

The names and their Helix keys:

- `function`: `f`
- `class`: `t`
- `parameter`: `a`
- `comment`: `c`
- `test`: `T`
- `entry`: `e`
- `xml-element`: `x`

`inside` is what `m i` selects and `around` what `m a` does, and a key says so
when the query lacks its part. Jumps stop at `movement` if the query has it, then `around`, then
`inside`. Nodes captured by one name in one match are one object.

While working on a query, read it when the editor starts instead of building it in. Then a
restart of the workspace server is enough to see a change.

```rust
rust.queries.highlights = std::fs::read_to_string("/path/to/highlights.scm").unwrap().into();
```

## Shipping definitions in a plugin

A plugin edits the same catalogs in `setup`:

```rust
fn roc() -> LanguageConfig {
    let mut roc = LanguageConfig::new("roc");
    roc.file_types = vec!["roc".into()];
    roc.language_servers = vec!["roc-ls".into()];
    roc
}

fn roc_ls() -> ServerConfig {
    ServerConfig::new("roc-ls", "roc_language_server")
}

impl Plugin for RocPlugin {
    type Requires = ();

    fn setup(&mut self, registrar: &mut PluginRegistrar<'_, Self>) -> anyhow::Result<()> {
        registrar.catalog_mut::<LanguageConfig>().set(roc());
        registrar.catalog_mut::<ServerConfig>().set(roc_ls());
        Ok(())
    }
}
```

Use `set` for what the plugin ships, so it keeps working if Keydo later bundles the language.
Later plugins and the user can still edit it, so read the outcome from
`ctx.runtime().catalog::<T>()` once running, not in `setup`.

A plugin can define a kind of its own by implementing `keydo_core::catalog::Entry`.
