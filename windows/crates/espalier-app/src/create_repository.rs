// The Create a New Repository sheet (CreateRepositorySheet.swift).

use crate::motion::Washed;
use std::path::PathBuf;

use espalier_git::{check_destination, existing_files, fill_repository, git_ignore_names, init_repository, licenses, new_repository_path, CreateRequest, Destination, ExecOptions, ExistingFiles};
use espalier_theme::text_style;
use gpui::{div, prelude::*, px, AnyElement, Context, Entity, Focusable, Window};

use crate::branches::{Sheet, SHEET_STANDARD_WIDTH};
use crate::changes::{checkbox, Check};
use crate::formatting::count;
use crate::icons::Icon;
use crate::menu::{MenuAction, MenuEntry};
use crate::protection::{Go, Run};
use crate::repository_settings::RepositoryChoice;
use crate::store::default_location;
use crate::style::{sans, ThemeExt};
use crate::text_field::TextField;
use crate::views::MainWindow;

const SUBMODULES: &str = "https://git-scm.com/book/en/v2/Git-Tools-Submodules";

#[derive(Clone)]
pub struct CreateSheet {
    name: Entity<TextField>,
    description: Entity<TextField>,
    path: Entity<TextField>,
    readme: bool,
    git_ignore: Option<String>,
    license: Option<String>,
    account: Option<String>,
    /// Opened for a folder, whose parent isn't where the next goes.
    is_for_folder: bool,
    /// The folder looked at last, and what's there once it's known.
    looked_at: Option<PathBuf>,
    destination: Destination,
    /// The folder and .gitignore its files were counted with.
    counted: Option<(PathBuf, Option<String>)>,
    existing: Option<ExistingFiles>,
    problem: Option<String>,
    pub(crate) is_creating: bool,
}

impl CreateSheet {
    pub(crate) fn path_field(&self) -> &Entity<TextField> {
        &self.path
    }

    fn full_path(&self, cx: &gpui::App) -> Option<PathBuf> {
        new_repository_path(self.path.read(cx).text(), self.name.read(cx).text())
    }

    pub(crate) fn can_create(&self, cx: &gpui::App) -> bool {
        self.full_path(cx).is_some() && !self.is_creating && !self.destination.is_repository
    }

    fn request(&self, cx: &gpui::App) -> CreateRequest {
        CreateRequest {
            name: self.name.read(cx).text().trim().into(),
            description: self.description.read(cx).text().trim().into(),
            readme: self.readme,
            git_ignore: self.git_ignore.clone(),
            license: self.license.clone(),
        }
    }

    /// The folder's looked at again, which may have changed.
    pub(crate) fn check_again(&mut self) {
        self.looked_at = None;
        self.counted = None;
    }
}

impl MainWindow {
    pub(crate) fn open_create_sheet(&mut self, folder: Option<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        self.popover = None;
        let (name, base) = match &folder {
            Some(folder) => (crate::home::repository_name(folder), folder.parent().map(PathBuf::from).unwrap_or_default()),
            None => (String::new(), self.store.last_clone_location.clone().unwrap_or_else(default_location)),
        };
        let name = self.plain_field("repository name", &name, cx);
        window.focus(&name.focus_handle(cx), cx);
        self.repo.sheet = Some(Sheet::CreateRepository(Box::new(CreateSheet {
            name,
            description: self.plain_field("", "", cx),
            path: self.plain_field("", &base.to_string_lossy(), cx),
            readme: false,
            git_ignore: None,
            license: None,
            account: None,
            is_for_folder: folder.is_some(),
            looked_at: None,
            destination: Destination::default(),
            counted: None,
            existing: None,
            problem: None,
            is_creating: false,
        })));
        cx.notify();
    }

    fn create_sheet(&mut self) -> Option<&mut CreateSheet> {
        match &mut self.repo.sheet {
            Some(Sheet::CreateRepository(sheet)) => Some(sheet),
            _ => None,
        }
    }

    pub(crate) fn choose_in_create(&mut self, choice: RepositoryChoice) {
        let Some(sheet) = self.create_sheet().filter(|s| !s.is_creating) else { return };
        match choice {
            RepositoryChoice::GitIgnore(name) => sheet.git_ignore = name,
            RepositoryChoice::License(name) => sheet.license = name,
            RepositoryChoice::CreateAccount(key) => sheet.account = key,
            _ => {}
        }
    }

    /// Looks at the folder named, whenever it's another.
    pub(crate) fn follow_create(&mut self, cx: &mut Context<Self>) {
        let Some(runtime) = self.runtime.clone() else { return };
        let Some(Sheet::CreateRepository(sheet)) = &mut self.repo.sheet else { return };
        if sheet.is_creating {
            return;
        }
        let path = sheet.full_path(cx);
        if sheet.looked_at != path {
            sheet.looked_at.clone_from(&path);
            sheet.destination = Destination::default();
            if let Some(path) = path.clone() {
                let runtime = runtime.clone();
                let task = cx.background_executor().spawn(async move { (check_destination(&runtime, &path, &ExecOptions::default()), path) });
                cx.spawn(async move |this, cx| {
                    let (destination, path) = task.await;
                    let _ = this.update(cx, |this, cx| {
                        if let Some(sheet) = this.create_sheet().filter(|s| s.looked_at.as_ref() == Some(&path)) {
                            sheet.destination = destination;
                            cx.notify();
                        }
                    });
                })
                .detach();
            }
        }
        let key = path.map(|path| (path, sheet.git_ignore.clone()));
        if sheet.counted != key {
            sheet.counted.clone_from(&key);
            sheet.existing = None;
            if let Some(key) = key {
                let task = cx.background_executor().spawn(async move { (existing_files(&runtime, &key.0, key.1.as_deref(), &ExecOptions::default()), key) });
                cx.spawn(async move |this, cx| {
                    let (existing, key) = task.await;
                    let _ = this.update(cx, |this, cx| {
                        if let Some(sheet) = this.create_sheet().filter(|s| s.counted.as_ref() == Some(&key)) {
                            sheet.existing = Some(existing);
                            cx.notify();
                        }
                    });
                })
                .detach();
            }
        }
    }

    pub(crate) fn create_repository_now(&mut self, mut sheet: Box<CreateSheet>, cx: &mut Context<Self>) {
        let (Some(runtime), Some(path)) = (self.runtime.clone(), sheet.full_path(cx)) else {
            self.repo.sheet = Some(Sheet::CreateRepository(sheet));
            return;
        };
        let (request, account) = (sheet.request(cx), sheet.account.clone());
        if !sheet.is_for_folder {
            self.store.last_clone_location = Some(PathBuf::from(sheet.path.read(cx).text().trim()));
            self.store.save();
        }
        sheet.is_creating = true;
        sheet.problem = None;
        for field in [&sheet.name, &sheet.description, &sheet.path] {
            field.update(cx, |f, cx| f.set_read_only(true, cx));
        }
        self.repo.sheet = Some(Sheet::CreateRepository(sheet));
        let made = cx.background_executor().spawn({
            let (runtime, path) = (runtime.clone(), path.clone());
            async move { init_repository(&runtime, &path, &ExecOptions::default()) }
        });
        cx.spawn(async move |this, cx| {
            if let Err(error) = made.await {
                let _ = this.update(cx, |this, cx| {
                    if let Some(sheet) = this.create_sheet() {
                        sheet.is_creating = false;
                        sheet.problem = Some(espalier_git::describe_error(&error));
                        for field in [&sheet.name, &sheet.description, &sheet.path] {
                            field.update(cx, |f, cx| f.set_read_only(false, cx));
                        }
                    }
                    cx.notify();
                });
                return;
            }
            // In the list with its account first, so the commit has the
            // account's name and email.
            let _ = this.update(cx, |this, cx| {
                if this.store.record(&path).is_none() {
                    this.store.repositories.push(crate::store::RepositoryRecord { path: path.clone(), ..Default::default() });
                }
                if let Some(record) = this.store.record_mut(&path) {
                    record.account = account.or(record.account.take());
                }
                this.store.save();
                this.follow_identities(cx);
            });
            let year = jiff::Zoned::now().year() as i32;
            let filled = cx.background_executor().spawn({
                let path = path.clone();
                async move { fill_repository(&runtime, &path, &request, year, &ExecOptions::default()) }
            });
            let failures = filled.await.unwrap_or_else(|error| vec![espalier_git::describe_error(&error)]);
            let _ = this.update(cx, |this, cx| {
                this.repo.sheet = None;
                this.open_repository(&path, cx);
                for message in failures {
                    this.repo.waiting_sheets.push(Sheet::Report { title: "Couldn't Create Repository".into(), message });
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn add_instead(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.create_sheet().and_then(|s| s.looked_at.clone()) else { return };
        self.repo.sheet = None;
        self.add_paths(&[path], cx);
    }

    pub(crate) fn create_layer(&self, sheet: &CreateSheet, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = self.theme;
        let d = &t.definition;
        let full = sheet.full_path(cx).map(|p| p.display().to_string());
        let destination = sheet.destination;
        let warning = |text: &str| self.message_under(Icon::StatusWarning, d.modified, text);
        let overwrites = |chosen: bool, exists: bool, file: &str| (chosen && exists).then(|| warning(&format!("This folder already has a {file} file, which will be overwritten.")));

        let place = full.as_ref().filter(|_| destination.is_repository || destination.is_inside_repository).map(|full| {
            let (line, action) = if destination.is_repository {
                let add = sans(div(), &t, text_style::BODY, 500)
                    .id("add-instead")
                    .cursor_pointer().dims()
                    .text_color(t.col(d.link))
                    .on_click(cx.listener(|this, _, _, cx| this.add_instead(cx)))
                    .child("Add This Repository Instead");
                (self.message_under(Icon::Failed, d.delete, &format!("{full} is already a Git repository.")), add.into_any_element())
            } else {
                let learn = self.rich_line("learn-submodules", vec![Run::Link("Learn about submodules.".into(), Go::Page(SUBMODULES.into()))], 12., cx);
                (warning(&format!("{full} is inside another Git repository.")), learn.into_any_element())
            };
            div().flex().flex_col().gap(px(4.)).child(line).child(self.form_row("", div().flex().child(action)))
        });
        let request = sheet.request(cx);
        let waiting = sheet.existing.as_ref().filter(|_| !destination.is_repository).map(|e| (e.uncommitted(&request), e.uncommitted(&request) < e.count));
        let note = waiting.filter(|(n, _)| *n > 0).map(|(n, has_other)| {
            let other = if has_other { " other" } else { "" };
            let files = if n == 1 { format!("1{other} file") } else { format!("{}{other} files", count(n)) };
            self.message_under(Icon::Info, d.text2, &format!("This folder already has {files}, which you can commit from Changes."))
        });

        let readme = div()
            .id("readme-check")
            .flex()
            .items_center()
            .gap(px(8.))
            .cursor_pointer().dims()
            .on_click(cx.listener(|this, _, _, cx| {
                if let Some(sheet) = this.create_sheet().filter(|s| !s.is_creating) {
                    sheet.readme = !sheet.readme;
                }
                cx.notify();
            }))
            .child(checkbox(&t, if sheet.readme { Check::On } else { Check::Off }, true))
            .child(sans(div(), &t, text_style::BODY, 400).text_color(t.col(d.text)).child("Initialize this repository with a README"));

        let choice = |name: Option<&str>, chosen: &Option<String>, choose: fn(Option<String>) -> RepositoryChoice| {
            let action = MenuAction::ChooseInRepositorySheet(choose(name.map(String::from)));
            MenuEntry::choice(name.unwrap_or("None"), "", name == chosen.as_deref(), action)
        };
        let ignore = |name| choice(name, &sheet.git_ignore, RepositoryChoice::GitIgnore);
        let ignores = [ignore(None), MenuEntry::Separator].into_iter().chain(git_ignore_names().map(|name| ignore(Some(name)))).collect();
        let license = |name| choice(name, &sheet.license, RepositoryChoice::License);
        let (featured, others): (Vec<_>, Vec<_>) = licenses().iter().partition(|l| l.is_featured);
        let licenses = std::iter::once(license(None))
            .chain(featured.iter().map(|l| license(Some(&l.name))))
            .chain([MenuEntry::Separator])
            .chain(others.iter().map(|l| license(Some(&l.name))))
            .collect();
        let accounts = self.picker_accounts();
        let account = (!accounts.is_empty()).then(|| {
            let title = accounts.iter().find(|a| Some(a.key()) == sheet.account).map_or("None".into(), |a| format!("@{}", a.login));
            let entries = self.account_choices(&accounts, sheet.account.as_deref(), RepositoryChoice::CreateAccount);
            self.form_row("Account", self.sheet_pop_up("create-account", title, entries, cx))
        });

        let form = div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(self.form_row("Name", self.capsule_field(&sheet.name)))
            .child(self.form_row("Description", self.capsule_field(&sheet.description)))
            .child(self.folder_row(&sheet.path, cx))
            .children(place)
            .children(note)
            .child(self.form_row("", readme))
            .children(overwrites(sheet.readme, destination.has_readme, "README.md"))
            .child(self.form_row("Git Ignore", self.sheet_pop_up("create-ignore", sheet.git_ignore.clone().unwrap_or("None".into()), ignores, cx)))
            .children(overwrites(sheet.git_ignore.is_some(), destination.has_git_ignore, ".gitignore"))
            .child(self.form_row("License", self.sheet_pop_up("create-license", sheet.license.clone().unwrap_or("None".into()), licenses, cx)))
            .children(overwrites(sheet.license.is_some(), destination.has_license, "LICENSE"))
            .children(account);
        let place = full.filter(|_| !destination.is_repository).map(|full| {
            let line = crate::style::with_mono("The repository will be created at ", &full, ".", &t);
            sans(div(), &t, 12., 400).text_color(t.col(d.text3)).child(line)
        });
        let content = div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .when(sheet.is_creating, |c| c.opacity(0.6))
            .child(form)
            .children(sheet.problem.as_ref().map(|p| self.icon_line(Icon::Failed, d.delete, d.delete, p.clone())))
            .children(place);
        let confirm = cx.listener(|this, _, _, cx| this.confirm_sheet(cx));
        self.modal_card(
            "Create a New Repository".into(),
            None,
            SHEET_STANDARD_WIDTH,
            Some(content),
            Some("Cancel".into()),
            Some("Create Repository".into()),
            sheet.can_create(cx),
            confirm,
            cx,
        )
    }
}
