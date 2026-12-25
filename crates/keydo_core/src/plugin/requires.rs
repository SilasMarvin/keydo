//! What a plugin requires: the plugin types its [`Plugin::Requires`](super::Plugin::Requires)
//! names, which the [`EditorBuilder`](crate::editor::EditorBuilder) checks were added.

use crate::editor::typestate::Listed;

/// What a plugin requires: a tuple of up to twenty plugin types, `()` for none.
#[diagnostic::on_unimplemented(
    message = "`{Self}` is not a set of plugins",
    label = "write the required plugins as a tuple of at most twenty, such as `(LspPlugin,)` or `()`"
)]
pub trait PluginSet: Listed + 'static {}
