//! Typing symbols by abbreviation: `\alpha` becomes `α` as it is typed, the way Lean's editors do.
//!
//! A leader (`\` unless configured) typed in a configured language starts an abbreviation, which
//! is underlined while it is typed. It goes in for its symbol:
//! - at once, when eager and it names one key that begins no other (`\alpha`);
//! - when the next char typed begins no key, which stays after the symbol (`\sigma ` is `σ `);
//! - when the cursor leaves it, or the editor leaves the mode it was typed in.
//!
//! Text that begins several keys turns into the shortest (`\to` is `→`, though `\top` is a key);
//! text that begins none turns its longest prefix that does and keeps the rest (`\alp7` is
//! `α7`). A symbol holding `$CURSOR` puts a cursor at the end of the abbreviation there.
//!
//! Each replacement is its own undo step, so undoing it gives back what was typed.

mod decoration;
mod table;
mod tracker;

use keydo_core::buffer::BufferId;
use keydo_core::buffer::core::Buffer;
use keydo_core::buffer::events::BufferEdit;
use keydo_core::buffer::events::BufferEdited;
use keydo_core::buffer::events::BufferUnfocused;
use keydo_core::context::Ctx;
use keydo_core::context::CtxMut;
use keydo_core::context::Global;
use keydo_core::context::InWindow;
use keydo_core::extensions::Extensible;
use keydo_core::plugin::Plugin;
use keydo_core::plugin::registrar::PluginRegistrar;
use keydo_core::tui::widget::editor::Editor;
use keydo_core::tui::widget::editor::events::SelectionChange;
use keydo_core::tui::widget::editor::events::SelectionChanged;
use keydo_core::tui::widget::editor::movement::PreparedEdit;
use keydo_core::window::ModeChange;
use keydo_core::window::ModeChanged;
use keydo_core::window::WindowClosed;
use keydo_core::window::WindowId;
use keydo_core::window::handle::Handle;

use crate::decoration::PendingUnderline;
use crate::table::Table;
use crate::tracker::Origin;
use crate::tracker::Pending;
use crate::tracker::Tracked;

pub struct UnicodeInputPlugin {
    /// Names of the languages whose buffers it applies to.
    languages: Vec<String>,
    leader: char,
    table: Table,
    eager: bool,
}

impl UnicodeInputPlugin {
    /// Lean's abbreviations after `\`, in Lean buffers, going in as soon as they are unambiguous.
    pub fn new() -> Self {
        Self { table: Table::lean(), ..Self::empty() }
    }

    /// No abbreviations; [`Self::abbreviations`] gives them.
    pub fn empty() -> Self {
        Self { languages: vec!["lean".into()], leader: '\\', table: Table::default(), eager: true }
    }

    /// Applies in buffers of these languages, by name, in place of those given before.
    pub fn languages<S: Into<String>>(mut self, languages: impl IntoIterator<Item = S>) -> Self {
        self.languages = languages.into_iter().map(Into::into).collect();
        self
    }

    /// Starts abbreviations with `leader`.
    pub fn leader(mut self, leader: char) -> Self {
        self.leader = leader;
        self
    }

    /// Adds `abbreviation` for `symbol`, or gives an existing one `symbol`. `$CURSOR` in `symbol`
    /// is where the cursor goes.
    pub fn abbreviation(self, abbreviation: impl Into<String>, symbol: impl Into<String>) -> Self {
        self.abbreviations([(abbreviation, symbol)])
    }

    /// [`Self::abbreviation`] for each pair; among keys of one length, earlier ones win ties.
    pub fn abbreviations<A: Into<String>, S: Into<String>>(
        mut self,
        abbreviations: impl IntoIterator<Item = (A, S)>,
    ) -> Self {
        let entries = abbreviations.into_iter().map(|(key, symbol)| (key.into(), symbol.into()));
        self.table.extend(entries);
        self
    }

    /// Whether an abbreviation goes in once it names one key that begins no other.
    pub fn eager(mut self, eager: bool) -> Self {
        self.eager = eager;
        self
    }

    fn applies_to(&self, buffer: &Buffer) -> bool {
        let Some(language) = buffer.language() else { return false };
        self.languages.iter().any(|name| name == language.config.name())
    }

    fn on_buffer_edited(
        &mut self,
        edit: &BufferEdit,
        ctx: &mut CtxMut<'_, Global>,
    ) -> anyhow::Result<()> {
        let Some(shared) = ctx.buffers().get(edit.buffer_id) else { return Ok(()) };
        let mut due = {
            let mut buffer = shared.write();
            let typed = match (edit.window, edit.typed_in) {
                (Some(window), Some(mode)) if self.applies_to(&buffer) => {
                    Some((Origin { window, mode }, self.leader))
                }
                _ => None,
            };
            let epoch = buffer.history().mutation_epoch();
            let extensions = buffer.extensions_mut();
            if typed.is_none() && extensions.get::<Pending>().is_none_or(Pending::is_empty) {
                return Ok(());
            }
            let pending = extensions.get_or_default::<Pending>();
            pending.follow(&edit.changes, edit.version, typed, &self.table);
            if pending.version != epoch {
                return Ok(());
            }
            pending.take_due(&self.table, self.eager)
        };
        while let Some(window) = due.first().map(|tracked| tracked.origin.window) {
            let here;
            (here, due) = due.into_iter().partition(|tracked| tracked.origin.window == window);
            if let Some(mut ctx) = ctx.window_by_id_mut(window) {
                let editor = editor_showing(ctx.read_only(), edit.buffer_id);
                self.put_in(editor, edit.buffer_id, edit.version, &here, &mut ctx);
            }
        }
        Ok(())
    }

    /// Puts in those whose window's cursors have all left them.
    fn on_selection_changed(
        &mut self,
        change: &SelectionChange,
        ctx: &mut CtxMut<'_, InWindow>,
    ) -> anyhow::Result<()> {
        let left = self.take_current(change.buffer_id, change.version, ctx.read_only(), |it| {
            it.origin.window == change.window
                && !change.selection.iter().any(|range| it.holds(range.head))
        });
        let editor = editor_showing(ctx.read_only(), change.buffer_id);
        self.put_in(editor, change.buffer_id, change.version, &left, ctx);
        Ok(())
    }

    /// Puts in those typed in the mode an editor left.
    fn on_mode_changed(
        &mut self,
        change: &ModeChange,
        ctx: &mut CtxMut<'_, InWindow>,
    ) -> anyhow::Result<()> {
        let Some((editor, buffer_id, version)) = ctx
            .read_only()
            .read_all::<Editor>()
            .find(|(handle, _)| handle.id() == change.widget)
            .map(|(handle, editor)| {
                let buffer = editor.document().buffer().read();
                (handle, buffer.id(), buffer.history().mutation_epoch())
            })
        else {
            return Ok(());
        };
        let left = self.take_current(buffer_id, version, ctx.read_only(), |it| {
            it.origin.window == change.window && it.origin.mode == change.from
        });
        self.put_in(Some(editor), buffer_id, version, &left, ctx);
        Ok(())
    }

    /// Drops those typed in a window that closed: its editor is gone with it.
    fn on_window_closed(
        &mut self,
        window: &WindowId,
        ctx: &mut CtxMut<'_, Global>,
    ) -> anyhow::Result<()> {
        for shared in ctx.buffers().values() {
            if let Some(pending) = shared.write().extensions_mut().get_mut::<Pending>() {
                pending.take(|tracked| tracked.origin.window == *window);
            }
        }
        Ok(())
    }

    /// Drops those typed in this window in a buffer it no longer shows: their editor is gone.
    fn on_buffer_unfocused(
        &mut self,
        buffer_id: &BufferId,
        ctx: &mut CtxMut<'_, InWindow>,
    ) -> anyhow::Result<()> {
        let window = ctx.window_id();
        if let Some(shared) = ctx.buffers().get(*buffer_id)
            && let Some(pending) = shared.write().extensions_mut().get_mut::<Pending>()
        {
            pending.take(|tracked| tracked.origin.window == window);
        }
        Ok(())
    }

    /// Takes those `taken` picks out of `buffer_id`, if its edits up to `version` are followed.
    fn take_current(
        &self,
        buffer_id: BufferId,
        version: u64,
        ctx: Ctx<'_, InWindow>,
        taken: impl FnMut(&Tracked) -> bool,
    ) -> Vec<Tracked> {
        let Some(shared) = ctx.buffers().get(buffer_id) else { return Vec::new() };
        let mut buffer = shared.write();
        if buffer.history().mutation_epoch() != version {
            return Vec::new();
        }
        match buffer.extensions_mut().get_mut::<Pending>() {
            Some(pending) if pending.version == version => pending.take(taken),
            _ => Vec::new(),
        }
    }

    /// Has `editor` put in `tracked`, measured at `version`; refused if the buffer moved on first.
    fn put_in(
        &self,
        editor: Option<Handle<Editor>>,
        buffer_id: BufferId,
        version: u64,
        tracked: &[Tracked],
        ctx: &mut CtxMut<'_, InWindow>,
    ) {
        let replacements = tracker::replacements(tracked, &self.table);
        let Some(editor) = editor.filter(|_| !replacements.is_empty()) else { return };
        let runtime = ctx.runtime().clone();
        ctx.reach(editor, move |editor: &mut Editor| {
            let transaction = {
                let buffer = editor.document().buffer().read();
                if buffer.id() != buffer_id {
                    return;
                }
                tracker::transaction(buffer.rope(), editor.document().selection(), &replacements)
            };
            let Some(transaction) = transaction else { return };
            if !editor.apply_prepared_edit(&PreparedEdit::new(transaction, version), &runtime) {
                tracing::debug!("the buffer moved on before its abbreviations went in");
            }
        });
    }
}

impl Default for UnicodeInputPlugin {
    fn default() -> Self {
        Self::new()
    }
}

impl Plugin for UnicodeInputPlugin {
    type Requires = ();

    fn setup(&mut self, registrar: &mut PluginRegistrar<'_, Self>) -> anyhow::Result<()> {
        registrar.on::<BufferEdited>().call(Self::on_buffer_edited);
        registrar.on::<SelectionChanged>().call(Self::on_selection_changed);
        registrar.on::<ModeChanged>().call(Self::on_mode_changed);
        registrar.on::<WindowClosed>().call(Self::on_window_closed);
        registrar.on::<BufferUnfocused>().call(Self::on_buffer_unfocused);
        registrar.register_decoration("unicode_input.pending", PendingUnderline);
        Ok(())
    }
}

/// The editor in this window showing `buffer_id`, the focused one first.
fn editor_showing(ctx: Ctx<'_, InWindow>, buffer_id: BufferId) -> Option<Handle<Editor>> {
    let shows = |editor: &Editor| editor.document().buffer().read().id() == buffer_id;
    let focused = ctx.focused_widget().typed::<Editor>().map(|focused| focused.handle());
    focused
        .filter(|&handle| ctx.read(handle).is_some_and(shows))
        .or_else(|| ctx.read_all::<Editor>().find(|(_, editor)| shows(editor)).map(|(it, _)| it))
}

#[cfg(test)]
mod tests;
