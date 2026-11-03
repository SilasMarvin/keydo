//! A picker over a window's jumps, newest first, that sends the window to the one picked.

use std::any::Any;
use std::path::Path;
use std::sync::Arc;

use clap::Parser;
use keydo_core::action::ActionRequest;
use keydo_core::action::KeydoAction;
use keydo_core::action::ParsedActionParams;
use keydo_core::action::PluginActionOutcome;
use keydo_core::action::PluginActionResult;
use keydo_core::action::PluginTarget;
use keydo_core::action::WidgetActionOutcome;
use keydo_core::action::WidgetActionResult;
use keydo_core::action::WidgetTarget;
use keydo_core::buffer::core::Buffer;
use keydo_core::buffer::core::BufferSource;
use keydo_core::buffer::store::BufferStore;
use keydo_core::command::CommandExt;
use keydo_core::command::LaunchMode;
use keydo_core::context::ExecutionContext;
use keydo_core::plugin::deps::anyhow::Context as _;
use keydo_core::plugin::deps::ratatui::layout::Constraint;
use keydo_core::register_action;
use keydo_core::register_mode;
use keydo_core::register_widget_action_in;
use keydo_core::tui::widget::WidgetId;
use keydo_core::tui::widget::document::ViewAlign;
use keydo_core::tui::widget::editor::Editor;
use keydo_picker::ColumnSpec;
use keydo_picker::NucleoMatcher;
use keydo_picker::PickerConfig;
use keydo_picker::PickerItem;
use keydo_picker::PickerRefresh;
use keydo_picker::PickerRow;
use keydo_picker::PickerWidget;
use keydo_picker::preview::buffer::BufferPreviewWidget;
use keydo_picker::preview::buffer::BufferTarget;
use serde::Deserialize;
use serde::Serialize;

use crate::JumpListPlugin;
use crate::Location;
use crate::list::Jump;
use crate::list::JumpId;
use crate::list::JumpList;

pub type JumpListPicker = PickerWidget<NucleoMatcher<JumpListItem>, JumpListItem>;

pub struct JumpListMode;

register_mode! {
    JumpListMode {
        const ID: &'static str = "keydo_jump_list.jump_list";
        const TITLE: &'static str = "Jump List";
        const DESCRIPTION: &'static str = "Jump list picker modal context.";
        type Widget = JumpListPicker;
    }
}

/// A jump as the picker lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JumpListItem {
    pub id: JumpId,
    pub location: Location,
    /// Whether the window is at this jump.
    pub current: bool,
    pub name: String,
    /// 1-based, as is `column`, at the primary selection's cursor.
    pub line: usize,
    pub column: usize,
    /// The cursor's line, trimmed.
    pub text: String,
}

impl PickerItem for JumpListItem {
    fn filter_text(&self) -> String {
        format!("{} {}", self.name, self.text)
    }

    fn render_row(&self) -> PickerRow {
        PickerRow::new()
            .cell(if self.current { "•" } else { "" })
            .cell(&self.name)
            .cell(format!("{}:{}", self.line, self.column))
            .cell(&self.text)
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// The `jumps` whose buffers are still open, newest first; the window is at the one at `current`.
pub(crate) fn items(
    jumps: &[Jump],
    current: usize,
    buffers: &BufferStore,
    root: &Path,
) -> Vec<JumpListItem> {
    let item = |(index, jump): (usize, &Jump)| {
        let location = jump.resolve(buffers)?;
        let buffer = buffers.get(location.buffer)?;
        let guard = buffer.read();
        let text = guard.rope.slice(..);
        let cursor = location.selection.primary().cursor(text);
        let line = text.char_to_line(cursor);
        Some(JumpListItem {
            id: jump.id(),
            current: index == current,
            name: name(&guard, root),
            line: line + 1,
            column: cursor - text.line_to_char(line) + 1,
            text: text.line(line).to_string().trim().to_string(),
            location,
        })
    };
    jumps.iter().enumerate().rev().filter_map(item).collect()
}

/// A file's path relative to `root` when it is inside it, or a memory buffer's name.
fn name(buffer: &Buffer, root: &Path) -> String {
    match &buffer.source {
        BufferSource::File { path, .. } => {
            path.strip_prefix(root).unwrap_or(path).to_string_lossy().into_owned()
        }
        BufferSource::Memory { name } => name.clone(),
    }
}

#[derive(Debug, Parser, Serialize, Deserialize)]
pub struct GoToJumpArgs {
    #[arg(long)]
    pub jump: JumpId,
}

impl JumpListPlugin {
    pub fn open(&mut self, _payload: &(), ctx: &mut dyn ExecutionContext) -> PluginActionResult {
        let mut command = std::process::Command::new("kdc");
        command.arg("--action");
        command.arg(ShowJumpList::ID);
        command.add_server_arg(ctx);
        command.add_origin_window_arg(ctx);
        command.run_in_pane(ctx, LaunchMode::Float)?;
        Ok(PluginActionOutcome::Done)
    }

    /// Lists the jumps of the window this one was opened from.
    pub fn show(&mut self, _payload: &(), ctx: &mut dyn ExecutionContext) -> PluginActionResult {
        let buffers = Arc::clone(ctx.buffers());
        let root = ctx.workspace().active_root().clone();
        let Some(origin) = ctx.current_window().map(|window| window.origin().window_id) else {
            return Ok(PluginActionOutcome::Done);
        };
        let (jumps, current) = ctx
            .window(origin)
            .and_then(|window| {
                let extensions = window.read_extensions()?;
                let list = extensions.get::<JumpList>()?;
                Some((list.jumps().cloned().collect::<Vec<_>>(), list.current()))
            })
            .unwrap_or_default();

        let preview = BufferPreviewWidget::new(Box::new(|item: &JumpListItem| {
            BufferTarget::new(item.location.buffer, Some(item.location.selection.clone()))
        }));
        let config = PickerConfig {
            title: "Jumps".into(),
            placeholder: "Filter jumps…".into(),
            columns: vec![
                ColumnSpec::new("", Constraint::Length(2)),
                ColumnSpec::new("Buffer", Constraint::Fill(1)).truncate_start(),
                ColumnSpec::new("Line", Constraint::Length(9)),
                ColumnSpec::new("Text", Constraint::Fill(2)),
            ],
            preview: Some(Box::new(preview)),
            debounce_ms: 0,
            recreate_injector_on_query_change: false,
        };
        let (mut widget, _injector): (JumpListPicker, _) =
            PickerWidget::new(config, None, None, ctx.dispatch().clone());
        widget.replace_items(items(&jumps, current, &buffers, &root), |item| item.id);

        let Some(mut window) = ctx.current_window() else { return Ok(PluginActionOutcome::Done) };
        let handle = window.set_main_focus::<JumpListMode>(widget);
        window.set_focus(handle)?;
        window.on::<PickerRefresh>().target_focus(handle).call(JumpListPicker::on_refresh);
        Ok(PluginActionOutcome::Done)
    }

    pub fn go_to_jump(
        &mut self,
        payload: &ParsedActionParams<GoToJumpArgs>,
        ctx: &mut dyn ExecutionContext,
    ) -> PluginActionResult {
        let Some(here) = ctx.current_window().and_then(|window| Location::main(&window)) else {
            return Ok(PluginActionOutcome::Done);
        };
        let shown = here.buffer;
        let Some(to) = crate::go_to(ctx, here, payload.params.jump) else {
            return Ok(PluginActionOutcome::Done);
        };
        let other = if to.buffer == shown {
            None
        } else {
            let lease = ctx.buffers().lease(to.buffer);
            Some(lease.with_context(|| format!("Buffer {} is not open", to.buffer))?)
        };
        let mut window = ctx.current_window().context("No window to jump in")?;
        match other {
            Some(handle) => window.set_active_buffer_with_selection(handle, to.selection),
            None => {
                let Some(editor) = window.main_widget().typed::<Editor>() else {
                    return Ok(PluginActionOutcome::Done);
                };
                window.with_focus(editor.handle, move |editor| {
                    editor.set_selection(to.selection);
                    editor.align_view(ViewAlign::Center);
                });
            }
        }
        Ok(PluginActionOutcome::Done)
    }
}

/// Sends the window the picker was opened from to the picked jump, and closes the picker.
fn pick(
    picker: &mut JumpListPicker,
    widget_id: WidgetId,
    _payload: &(),
    ctx: &mut dyn ExecutionContext,
) -> WidgetActionResult<JumpListPicker> {
    let Some(origin) = ctx.current_window().map(|window| window.origin().window_id) else {
        return Ok(WidgetActionOutcome::Done);
    };
    if let Some(item) = picker.selected_item() {
        let request = ActionRequest::typed_plugin::<GoToJump, _>(GoToJumpArgs { jump: item.id })?;
        if let Some(invocation) = request.resolve(ctx.action_registry())? {
            ctx.dispatch().dispatch_action_to(origin, invocation);
        }
    }
    picker.close();
    if let Some(mut window) = ctx.current_window() {
        window.remove_widget(widget_id);
    }
    Ok(WidgetActionOutcome::Done)
}

pub struct OpenJumpList;

impl KeydoAction for OpenJumpList {
    const ID: &'static str = "keydo_jump_list.open";
    const TITLE: &'static str = "Open Jump List";
    const DESCRIPTION: &'static str = "Open the window's jump list in a floating client.";
    const CATEGORY: &'static str = "Jump List";
    type Params = ();
    type Target = PluginTarget<JumpListPlugin>;
}

register_action!(OpenJumpList, JumpListPlugin::open);

pub struct ShowJumpList;

impl KeydoAction for ShowJumpList {
    const ID: &'static str = "keydo_jump_list.show";
    const TITLE: &'static str = "Show Jump List";
    const DESCRIPTION: &'static str = "Show the jump list of the window this one was opened from.";
    const CATEGORY: &'static str = "Jump List";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = PluginTarget<JumpListPlugin>;
}

register_action!(ShowJumpList, JumpListPlugin::show);

pub struct GoToJump;

impl KeydoAction for GoToJump {
    const ID: &'static str = "keydo_jump_list.go_to";
    const TITLE: &'static str = "Go to Jump";
    const DESCRIPTION: &'static str = "Go to a jump in the window's jump list.";
    const CATEGORY: &'static str = "Jump List";
    const SEARCHABLE: bool = false;
    type Params = ParsedActionParams<GoToJumpArgs>;
    type Target = PluginTarget<JumpListPlugin>;
}

register_action!(GoToJump, JumpListPlugin::go_to_jump);

pub struct PickJump;

impl KeydoAction for PickJump {
    const ID: &'static str = "keydo_jump_list.pick";
    const TITLE: &'static str = "Pick Jump";
    const DESCRIPTION: &'static str = "Go to the selected jump.";
    const CATEGORY: &'static str = "Jump List";
    type Params = ();
    type Target = WidgetTarget<JumpListPicker>;
}

register_widget_action_in!(PickJump, JumpListMode, pick);

pub struct NextJumpListMatch;

impl KeydoAction for NextJumpListMatch {
    const ID: &'static str = "keydo_jump_list.next_match";
    const TITLE: &'static str = "Next Jump List Match";
    const DESCRIPTION: &'static str = "Move selection to the next jump.";
    const CATEGORY: &'static str = "Jump List";
    type Params = ();
    type Target = WidgetTarget<JumpListPicker>;
}

register_widget_action_in!(NextJumpListMatch, JumpListMode, JumpListPicker::select_next);

pub struct PrevJumpListMatch;

impl KeydoAction for PrevJumpListMatch {
    const ID: &'static str = "keydo_jump_list.prev_match";
    const TITLE: &'static str = "Previous Jump List Match";
    const DESCRIPTION: &'static str = "Move selection to the previous jump.";
    const CATEGORY: &'static str = "Jump List";
    type Params = ();
    type Target = WidgetTarget<JumpListPicker>;
}

register_widget_action_in!(PrevJumpListMatch, JumpListMode, JumpListPicker::select_prev);

pub struct CancelJumpList;

impl KeydoAction for CancelJumpList {
    const ID: &'static str = "keydo_jump_list.cancel";
    const TITLE: &'static str = "Cancel Jump List";
    const DESCRIPTION: &'static str = "Close the jump list.";
    const CATEGORY: &'static str = "Jump List";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = WidgetTarget<JumpListPicker>;
}

register_widget_action_in!(CancelJumpList, JumpListMode, JumpListPicker::cancel);
