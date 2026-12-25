//! The type-level lists `KeydoBuilder` keeps of the plugins added and the plugins they require, so
//! a missing requirement fails to compile at `build`.

use std::any::TypeId;
use std::any::type_name;
use std::marker::PhantomData;

use super::Plugin;
use crate::action::PluginTarget;
use crate::action::WidgetTarget;
use crate::attachment::Attachment;
use crate::attachment::AttachmentTarget;
use crate::tui::widget::Focusable;

/// What a plugin requires: a tuple of up to twenty plugin types, `()` for none.
#[diagnostic::on_unimplemented(
    message = "`{Self}` is not a set of plugins",
    label = "write the required plugins as a tuple of at most twenty, such as `(LspPlugin,)` or `()`"
)]
pub trait PluginSet: 'static {
    /// The set as a list, to look a plugin up in.
    #[doc(hidden)]
    type List;

    #[doc(hidden)]
    fn requirements<By: Plugin>() -> Vec<PluginRequirement>;
}

/// One plugin requiring another, as `KeydoBuilder::build` checks it at runtime.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct PluginRequirement {
    /// The plugin that requires `required`.
    pub plugin: &'static str,
    pub required: TypeId,
    pub required_name: &'static str,
}

/// A builder that tracks the plugins added in its type, so `build` checks requirements at compile
/// time.
#[doc(hidden)]
pub struct Typed<Has, Needs>(PhantomData<fn() -> (Has, Needs)>);

/// A builder that checks plugin requirements when it builds, so plugins can be added conditionally.
#[derive(Debug)]
pub struct Unchecked;

/// How a builder tracks the plugins added to it.
#[doc(hidden)]
pub trait Tracking {
    type Add<P: Plugin>: Tracking;
}

impl<Has, Needs> Tracking for Typed<Has, Needs> {
    type Add<P: Plugin> = Typed<Cons<P, Has>, Cons<(P, P::Requires), Needs>>;
}

impl Tracking for Unchecked {
    type Add<P: Plugin> = Unchecked;
}

/// `P` was added to the builder; always true of [`Unchecked`].
#[doc(hidden)]
pub trait HasPlugin<P, I> {}

impl<P> HasPlugin<P, ()> for Unchecked {}

impl<Has, Needs, P, I> HasPlugin<P, I> for Typed<Has, Needs> where Has: Contains<P, I> {}

/// An action with this target has what runs it, given the plugins `T` tracks.
///
/// A widget's or an attachment's action needs no plugin.
#[doc(hidden)]
pub trait RunsWith<T, I> {}

impl<T, P: Plugin, I> RunsWith<T, I> for PluginTarget<P> where T: HasPlugin<P, I> {}

impl<T, W: Focusable> RunsWith<T, ()> for WidgetTarget<W> {}

impl<T, A: Attachment> RunsWith<T, ()> for AttachmentTarget<A> {}

/// The plugins sure to be there with `P`: itself and those it requires.
#[doc(hidden)]
pub type Around<P> = Typed<Cons<P, <<P as Plugin>::Requires as PluginSet>::List>, Nil>;

/// Every requirement the builder tracks in its type is met; always true of [`Unchecked`].
#[doc(hidden)]
pub trait Complete<Indices> {}

impl Complete<()> for Unchecked {}

impl<Has, Needs, Indices> Complete<Indices> for Typed<Has, Needs> where
    Needs: Satisfied<Has, Indices>
{
}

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

/// `P` is in this list at position `I`.
#[doc(hidden)]
#[diagnostic::on_unimplemented(
    message = "`{P}` was never added",
    label = "add `{P}` with `add_plugin` before this, or in a plugin, to its `Requires`"
)]
pub trait Contains<P, I> {}

impl<P, T> Contains<P, Here> for Cons<P, T> {}

impl<P, H, T, I> Contains<P, There<I>> for Cons<H, T> where T: Contains<P, I> {}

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

macro_rules! plugin_list {
    () => { Nil };
    ($first:ident $(, $plugin:ident)*) => { Cons<$first, plugin_list!($($plugin),*)> };
}

// Implements every tuple from the full list down to `()`, peeling the first plugin each time.
macro_rules! plugin_set {
    () => {
        plugin_set!(@impl);
    };
    (($first:ident, $first_index:ident) $(, ($plugin:ident, $index:ident))*) => {
        plugin_set!(@impl ($first, $first_index) $(, ($plugin, $index))*);
        plugin_set!($(($plugin, $index)),*);
    };
    (@impl $(($plugin:ident, $index:ident)),*) => {
        impl<$($plugin: Plugin),*> PluginSet for ($($plugin,)*) {
            type List = plugin_list!($($plugin),*);

            fn requirements<By: Plugin>() -> Vec<PluginRequirement> {
                vec![$(PluginRequirement {
                    plugin: type_name::<By>(),
                    required: TypeId::of::<$plugin>(),
                    required_name: type_name::<$plugin>(),
                }),*]
            }
        }

        impl<Has, By, $($plugin, $index),*> MetBy<Has, By, ($($index,)*)> for ($($plugin,)*)
        where
            $(Has: Added<$plugin, By, $index>,)*
        {
        }
    };
}

plugin_set!(
    (A, IA),
    (B, IB),
    (C, IC),
    (D, ID),
    (E, IE),
    (F, IF),
    (G, IG),
    (H, IH),
    (I, II),
    (J, IJ),
    (K, IK),
    (L, IL),
    (M, IM),
    (N, IN),
    (O, IO),
    (P, IP),
    (Q, IQ),
    (R, IR),
    (S, IS),
    (T, IT)
);
