//! What a plugin needs loaded alongside it, checked by the compiler.
//!
//! A plugin whose keymap binds another plugin's actions does not work on its own. Naming the
//! requirement in [`Plugin::Requires`](crate::plugin::Plugin::Requires) moves that failure to
//! `cargo build`: the builder carries the plugins added so far in its own type, and `build`
//! does not resolve unless every requirement is among them.
//!
//! This is a declaration, and a declaration can drift — nothing makes `Requires` agree with
//! what the keymap actually binds. The check that cannot go stale is the one derived from the
//! bindings, in `KeydoBuilder::build`. This one fails earlier and says something clearer.

use std::marker::PhantomData;

use crate::plugin::Plugin;

/// An empty list of plugins.
pub struct Nothing;

/// `First`, then `Rest`. A list of plugins, spelled as a type.
pub struct And<First, Rest>(PhantomData<(First, Rest)>);

/// Where in a list a plugin was found. Never written by hand: the compiler infers it, and it
/// is only here because the two [`Holds`] implementations would otherwise overlap — overlap is
/// judged on implementation headers alone, and recording the position makes them differ.
pub struct Here;

/// Further down the list than [`Here`].
pub struct After<I>(PhantomData<I>);

/// A list of loaded plugins containing `P`. Proved by walking it; [`Nothing`] has no
/// implementation, so running off the end is the failure.
#[diagnostic::on_unimplemented(
    message = "plugin `{P}` is required by another plugin you are loading, but was not added",
    label = "add `.add_plugin({P}::new())?` before this",
    note = "a plugin's `Requires` lists what it cannot work without, usually because its keymap binds that plugin's actions"
)]
pub trait Holds<P, I> {}

impl<P, Rest> Holds<P, Here> for And<P, Rest> {}
impl<P, First, Rest, I> Holds<P, After<I>> for And<First, Rest> where Rest: Holds<P, I> {}

/// One plugin's requirements (`Self`), all present in the loaded set (`L`).
pub trait AllHeldBy<L, I> {}

impl<L> AllHeldBy<L, Nothing> for Nothing {}
impl<First, Rest, L, I, Is> AllHeldBy<L, And<I, Is>> for And<First, Rest>
where
    L: Holds<First, I>,
    Rest: AllHeldBy<L, Is>,
{
}

/// Every plugin in `Self` has what it requires present in `L`.
///
/// `L` stays whole while the walk consumes the head, so a plugin is checked against the entire
/// set rather than against what happened to be added before it — which is why order does not
/// matter.
pub trait Satisfied<L, I> {}

impl<L> Satisfied<L, Nothing> for Nothing {}
impl<First, Rest, L, I, Is> Satisfied<L, And<I, Is>> for And<First, Rest>
where
    First: Plugin,
    First::Requires: AllHeldBy<L, I>,
    Rest: Satisfied<L, Is>,
{
}

/// Writes a [`Plugin::Requires`](crate::plugin::Plugin::Requires): `requires![]`, or
/// `requires![Other, Another]`.
#[macro_export]
macro_rules! requires {
    () => { $crate::plugin::requires::Nothing };
    ($first:ty $(, $rest:ty)* $(,)?) => {
        $crate::plugin::requires::And<$first, $crate::requires![$($rest),*]>
    };
}
