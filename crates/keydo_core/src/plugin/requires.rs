//! The type-level lists `KeydoBuilder` keeps of the plugins added and the plugins they require, so
//! a missing requirement fails to compile at `build`.

use std::marker::PhantomData;

use super::Plugin;

/// What a plugin requires: a tuple of plugin types, `()` for none.
#[diagnostic::on_unimplemented(
    message = "`{Self}` is not a set of plugins",
    label = "write the required plugins as a tuple, such as `(LspPlugin,)` or `()`"
)]
pub trait PluginSet: 'static {}

#[doc(hidden)]
pub struct Nil;

#[doc(hidden)]
pub struct Cons<H, T>(PhantomData<fn() -> (H, T)>);

#[doc(hidden)]
pub struct Here;

#[doc(hidden)]
pub struct There<I>(PhantomData<I>);

/// `R` is in this list at position `I`; `By` is the plugin that requires it, for the error.
#[doc(hidden)]
#[diagnostic::on_unimplemented(
    message = "`{By}` requires `{R}`, which was never added",
    label = "add `{R}` with `add_plugin` before this",
    note = "plugins may be added in any order"
)]
pub trait Added<R, By, I> {}

impl<R, By, T> Added<R, By, Here> for Cons<R, T> {}

impl<R, By, H, T, I> Added<R, By, There<I>> for Cons<H, T> where T: Added<R, By, I> {}

/// Every plugin in this set is in `Has`.
#[doc(hidden)]
pub trait MetBy<Has, By, Is> {}

/// Every `(plugin, requirements)` pair in this list is met by `Has`.
#[doc(hidden)]
pub trait Satisfied<Has, Is> {}

impl<Has> Satisfied<Has, Nil> for Nil {}

impl<P, S, Rest, Has, I, Is> Satisfied<Has, Cons<I, Is>> for Cons<(P, S), Rest>
where
    S: MetBy<Has, P, I>,
    Rest: Satisfied<Has, Is>,
{
}

macro_rules! plugin_set {
    ($(($plugin:ident, $index:ident)),*) => {
        impl<$($plugin: Plugin),*> PluginSet for ($($plugin,)*) {}

        impl<Has, By, $($plugin, $index),*> MetBy<Has, By, ($($index,)*)> for ($($plugin,)*)
        where
            $(Has: Added<$plugin, By, $index>,)*
        {
        }
    };
}

plugin_set!();
plugin_set!((A, IA));
plugin_set!((A, IA), (B, IB));
plugin_set!((A, IA), (B, IB), (C, IC));
plugin_set!((A, IA), (B, IB), (C, IC), (D, ID));
plugin_set!((A, IA), (B, IB), (C, IC), (D, ID), (E, IE));
plugin_set!((A, IA), (B, IB), (C, IC), (D, ID), (E, IE), (F, IF));
