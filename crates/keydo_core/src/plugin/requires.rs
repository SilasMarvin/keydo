//! What a plugin needs loaded alongside it, checked by the compiler.
//!
//! [`Plugin::Requires`](crate::plugin::Plugin::Requires) is a declaration; nothing checks it
//! against what the keymap actually binds. The check derived from the bindings is in
//! `KeydoBuilder::build`.

use std::marker::PhantomData;

use crate::plugin::Plugin;

/// An empty list of plugins.
pub struct Nothing;

/// `First`, then `Rest`. A list of plugins, spelled as a type.
pub struct And<First, Rest>(PhantomData<(First, Rest)>);

/// Where in a list a plugin was found. Inferred by the compiler; never written by hand.
pub struct Here;

/// Further down the list than [`Here`].
pub struct After<I>(PhantomData<I>);

/// A list of loaded plugins containing `P`.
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
/// Order does not matter: each plugin is checked against the whole of `L`.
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
