// A custom editor or shell (CustomIntegrationForm.swift), and Open With…
// (OpenWithSheet.swift): a program and its arguments, checked as they're
// typed.

use std::path::PathBuf;

use gpui::{div, prelude::*, px, AnyElement, Context, Div, Entity, Focusable, PathPromptOptions};

use crate::branches::{Sheet, SHEET_STANDARD_WIDTH};
use crate::icons::Icon;
use crate::integrations::{self, CustomTool, Tool, TARGET_PATH};
use crate::menu::{MenuAction, MenuEntry};
use crate::text_field::TextField;
use crate::views::MainWindow;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolKind {
    Editor,
    Shell,
}

/// What an editor or shell pop-up in a sheet chooses.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ToolChoice {
    Named(String),
    Configure,
}

/// The path and arguments fields.
#[derive(Clone)]
pub struct ToolFields {
    path: Entity<TextField>,
    arguments: Entity<TextField>,
}

impl ToolFields {
    fn value(&self, cx: &gpui::App) -> CustomTool {
        CustomTool { path: self.path.read(cx).text().to_string(), arguments: self.arguments.read(cx).text().to_string() }
    }
}

/// "Custom Editor" or "Custom Shell".
#[derive(Clone)]
pub struct CustomToolSheet {
    kind: ToolKind,
    fields: ToolFields,
}

impl CustomToolSheet {
    pub fn can_save(&self, cx: &gpui::App) -> bool {
        self.fields.value(cx).is_valid()
    }
}

/// "Open With": an editor for this once.
#[derive(Clone)]
pub struct OpenWithSheet {
    path: PathBuf,
    choice: ToolChoice,
    fields: ToolFields,
}

impl OpenWithSheet {
    pub fn can_open(&self, cx: &gpui::App) -> bool {
        matches!(self.choice, ToolChoice::Named(_)) || self.fields.value(cx).is_valid()
    }
}

impl MainWindow {
    fn tool_fields(&self, saved: Option<&CustomTool>, cx: &mut Context<Self>) -> ToolFields {
        ToolFields {
            path: self.plain_field("Path to executable", saved.map_or("", |s| &s.path), cx),
            arguments: self.plain_field("Command line arguments", saved.map_or(TARGET_PATH, |s| &s.arguments), cx),
        }
    }

    pub(crate) fn open_custom_tool(&mut self, kind: ToolKind, cx: &mut Context<Self>) {
        let p = &self.store.preferences;
        let saved = if kind == ToolKind::Editor { p.custom_editor.clone() } else { p.custom_shell.clone() };
        let fields = self.tool_fields(saved.as_ref(), cx);
        self.pending_focus = Some(fields.path.focus_handle(cx));
        self.repo.sheet = Some(Sheet::CustomTool(Box::new(CustomToolSheet { kind, fields })));
        cx.notify();
    }

    /// Saves the custom editor or shell, and uses it from now on.
    pub(crate) fn save_custom_tool(&mut self, sheet: Box<CustomToolSheet>, cx: &mut Context<Self>) {
        let tool = sheet.fields.value(cx);
        if !tool.is_valid() {
            self.repo.sheet = Some(Sheet::CustomTool(sheet));
            return;
        }
        let p = &mut self.store.preferences;
        match sheet.kind {
            ToolKind::Editor => (p.custom_editor, p.uses_custom_editor) = (Some(tool), true),
            ToolKind::Shell => (p.custom_shell, p.uses_custom_shell) = (Some(tool), true),
        }
        self.store.save();
        cx.notify();
    }

    pub(crate) fn open_with_sheet(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let p = &self.store.preferences;
        let custom = p.custom_editor.clone().filter(|_| p.uses_custom_editor);
        let choice = match self.editor() {
            Some(editor) if custom.is_none() => ToolChoice::Named(editor.name),
            _ => ToolChoice::Configure,
        };
        let fields = self.tool_fields(custom.as_ref(), cx);
        self.repo.sheet = Some(Sheet::OpenWith(Box::new(OpenWithSheet { path, choice, fields })));
        cx.notify();
    }

    pub(crate) fn choose_tool(&mut self, choice: ToolChoice, cx: &mut Context<Self>) {
        if let Some(Sheet::OpenWith(sheet)) = &mut self.repo.sheet {
            if choice == ToolChoice::Configure {
                self.pending_focus = Some(sheet.fields.path.focus_handle(cx));
            }
            sheet.choice = choice;
        }
        cx.notify();
    }

    /// Opens once; the editor chosen in Settings stays.
    pub(crate) fn open_with_now(&mut self, sheet: Box<OpenWithSheet>, cx: &mut Context<Self>) {
        let tool = match &sheet.choice {
            ToolChoice::Named(name) => integrations::editors().into_iter().find(|t| &t.name == name),
            ToolChoice::Configure => Some(sheet.fields.value(cx)).filter(CustomTool::is_valid).map(|t| Tool::custom(&t)),
        };
        let Some(tool) = tool else {
            self.repo.sheet = Some(Sheet::OpenWith(sheet));
            return;
        };
        self.report_opening(Some(integrations::open_in_editor(&tool, &sheet.path)));
    }

    /// Picks the program for the open sheet's path field.
    fn choose_program(&mut self, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: false, prompt: Some("Choose".into()) });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else { return };
            let Some(chosen) = paths.into_iter().next() else { return };
            this.update(cx, |this, cx| {
                let field = match &this.repo.sheet {
                    Some(Sheet::CustomTool(s)) => s.fields.path.clone(),
                    Some(Sheet::OpenWith(s)) => s.fields.path.clone(),
                    _ => return,
                };
                field.update(cx, |f, cx| f.set_text(&chosen.to_string_lossy(), cx));
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    // MARK: - Drawing

    fn tool_rows(&self, fields: &ToolFields, cx: &mut Context<Self>) -> Div {
        let d = &self.theme.definition;
        let tool = fields.value(cx);
        let error = |text: String| self.form_row("", self.icon_line(Icon::StatusInvalid, d.delete, d.delete, text));
        let path = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(div().flex_1().min_w_0().child(self.capsule_field(&fields.path)))
            .child(self.small_button("choose-program", "Choose…").on_click(cx.listener(|this, _, _, cx| this.choose_program(cx))));
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(self.form_row("Path", path))
            .children((!tool.path.is_empty() && !tool.is_path_valid()).then(|| error("This path isn't an app or an executable.".into())))
            .child(self.form_row("Arguments", self.capsule_field(&fields.arguments)))
            .children((!tool.has_target()).then(|| error(format!("Arguments must include the target path placeholder ({TARGET_PATH})."))))
    }

    pub(crate) fn custom_tool_layer(&self, sheet: &CustomToolSheet, cx: &mut Context<Self>) -> Option<AnyElement> {
        let title = if sheet.kind == ToolKind::Editor { "Custom Editor" } else { "Custom Shell" };
        let message = format!("Espalier replaces {TARGET_PATH} with the path to open.");
        let content = self.tool_rows(&sheet.fields, cx);
        let save = cx.listener(|this, _: &gpui::ClickEvent, _, cx| this.confirm_sheet(cx));
        self.modal_card(title.into(), Some(message), SHEET_STANDARD_WIDTH, Some(content), Some("Cancel".into()), Some("Save".into()), sheet.can_save(cx), save, cx)
    }

    pub(crate) fn open_with_layer(&self, sheet: &OpenWithSheet, cx: &mut Context<Self>) -> Option<AnyElement> {
        const CONFIGURE: &str = "Configure Custom Editor…";
        let title = match &sheet.choice {
            ToolChoice::Named(name) => name.clone(),
            ToolChoice::Configure => CONFIGURE.into(),
        };
        let mut entries: Vec<MenuEntry> = integrations::editors()
            .into_iter()
            .map(|t| MenuEntry::choice(&t.name, "", sheet.choice == ToolChoice::Named(t.name.clone()), MenuAction::ChooseTool(ToolChoice::Named(t.name.clone()))))
            .collect();
        if !entries.is_empty() {
            entries.push(MenuEntry::Separator);
        }
        entries.push(MenuEntry::choice(CONFIGURE, "", sheet.choice == ToolChoice::Configure, MenuAction::ChooseTool(ToolChoice::Configure)));
        let content = div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(self.form_row("Editor", self.sheet_pop_up("open-with-editor", title, entries, cx)))
            .children((sheet.choice == ToolChoice::Configure).then(|| self.tool_rows(&sheet.fields, cx)));
        let open = cx.listener(|this, _: &gpui::ClickEvent, _, cx| this.confirm_sheet(cx));
        self.modal_card("Open With".into(), None, SHEET_STANDARD_WIDTH, Some(content), Some("Cancel".into()), Some("Open".into()), sheet.can_open(cx), open, cx)
    }
}
