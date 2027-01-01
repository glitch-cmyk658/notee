use std::env;
use std::fs;
use std::io::IsTerminal;
use std::path::{Path, PathBuf};

use crossterm::event::KeyEvent;
use notee_core::{NoteeError, Vault};
use ratatui::Frame;

use crate::ui::{shorten_home, EditorFailure, TerminalAction};
use crate::workspace::{self, Registry};

use super::{Action, Active, App, MessageKind, PickerAction, PickerState, Session};

fn initial_tui_root(explicit: Option<&Path>) -> Result<Option<PathBuf>, NoteeError> {
    if explicit.is_some() || env::var_os("NOTEE_ROOT").is_some() {
        return workspace::resolve_vault_root(explicit).map(Some);
    }
    let cwd = env::current_dir().map_err(|source| NoteeError::io(".".to_string(), source))?;
    Ok(workspace::vault_ancestor(&cwd))
}

impl Session {
    pub(super) fn new(
        prefs: super::Preferences,
        mut registry: Registry,
        initial_root: Option<PathBuf>,
    ) -> Result<Self, NoteeError> {
        if let Some(root) = initial_root {
            registry.add_workspace(&root);
            let mut app = App::new(prefs.clone(), root.clone(), Vault::load(&root)?);
            app.restore_collection(registry.last_collection(&root).as_deref());
            registry.touch_open(
                &root,
                app.notes_count(),
                app.collections_count(),
                &app.current_collection_key(),
            );
            if let Err(error) = registry.save() {
                app.set_status(
                    localized!(
                        prefs.language,
                        "保存工作区状态失败：{error}",
                        "Failed to save workspace state: {error}"
                    ),
                    MessageKind::Warn,
                );
            }
            return Ok(Self {
                prefs,
                registry,
                vault: Some(app),
                picker: None,
                active: Active::Vault,
            });
        }
        let mut initial_status = None;
        registry.fill_missing_metadata();
        if let Err(error) = registry.save() {
            initial_status = Some((
                localized!(
                    prefs.language,
                    "保存工作区状态失败：{error}",
                    "Failed to save workspace state: {error}"
                ),
                MessageKind::Warn,
            ));
        }
        let mut picker = PickerState::new(prefs.clone(), registry.entries(), false);
        if let Some((message, kind)) = initial_status {
            picker.set_status(message, kind);
        }
        Ok(Self {
            prefs,
            registry,
            vault: None,
            picker: Some(picker),
            active: Active::Picker,
        })
    }

    fn render(&mut self, frame: &mut Frame) {
        match (self.active, self.vault.as_mut(), self.picker.as_mut()) {
            (Active::Vault, Some(app), _) => app.render(frame),
            (Active::Picker, _, Some(picker)) => picker.render(frame),
            _ => {}
        }
    }

    fn set_status(&mut self, message: impl Into<String>, kind: MessageKind) {
        let message = message.into();
        match self.active {
            Active::Vault => {
                if let Some(app) = self.vault.as_mut() {
                    app.set_status(message, kind);
                }
            }
            Active::Picker => {
                if let Some(picker) = self.picker.as_mut() {
                    picker.set_status(message, kind);
                }
            }
        }
    }

    fn save_warn(&mut self) {
        if let Err(error) = self.registry.save() {
            self.set_status(
                localized!(
                    self.prefs.language,
                    "保存工作区状态失败：{error}",
                    "Failed to save workspace state: {error}"
                ),
                MessageKind::Warn,
            );
        }
    }

    fn sync_current_vault_state(&mut self) {
        if let Some(app) = &self.vault {
            self.registry.record_progress(
                &app.root,
                app.notes_count(),
                app.collections_count(),
                &app.current_collection_key(),
            );
        }
    }

    pub(super) fn open_picker_from_vault(&mut self) {
        if self.vault.is_none() {
            return;
        }
        self.sync_current_vault_state();
        let save_error = self.registry.save().err();
        self.picker = Some(PickerState::new(
            self.prefs.clone(),
            self.registry.entries(),
            true,
        ));
        self.active = Active::Picker;
        if let Some(error) = save_error {
            self.set_status(
                localized!(
                    self.prefs.language,
                    "保存工作区状态失败：{error}",
                    "Failed to save workspace state: {error}"
                ),
                MessageKind::Warn,
            );
        }
    }

    pub(super) fn picker_back(&mut self) {
        if self.vault.is_some() {
            self.picker = None;
            self.active = Active::Vault;
        }
    }

    pub(super) fn picker_open(&mut self, entry_index: usize) -> Result<(), NoteeError> {
        let Some(entry) = self
            .picker
            .as_ref()
            .and_then(|picker| picker.entries.get(entry_index))
            .cloned()
        else {
            return Ok(());
        };
        if !entry.valid {
            return Err(NoteeError::Invalid(localized!(
                self.prefs.language,
                "工作区目录不存在：{}",
                "Workspace directory missing: {}",
                entry.path.display()
            )));
        }
        self.open_workspace(entry.path)
    }

    fn picker_add_workspace(&mut self, raw: &str) -> Result<(), NoteeError> {
        let (root, created_dir, created_marker) =
            workspace::prepare_workspace(Path::new(raw), true)?;
        self.open_workspace(root.clone())?;
        if self
            .vault
            .as_ref()
            .is_some_and(|app| app.status.is_empty() && app.root == root)
        {
            let label = shorten_home(&root);
            let message = if created_dir {
                localized!(
                    self.prefs.language,
                    "已创建工作区（新建目录 + .notee）：{label}",
                    "Created workspace (new directory and .notee): {label}"
                )
            } else if created_marker {
                localized!(
                    self.prefs.language,
                    "已添加工作区（创建 .notee）：{label}",
                    "Added workspace (created .notee): {label}"
                )
            } else {
                localized!(
                    self.prefs.language,
                    "已添加并打开工作区：{label}",
                    "Added and opened workspace: {label}"
                )
            };
            self.set_status(message, MessageKind::Info);
        }
        Ok(())
    }

    fn open_workspace(&mut self, root: PathBuf) -> Result<(), NoteeError> {
        if self.vault.as_ref().is_some_and(|app| app.root == root) {
            self.picker = None;
            self.active = Active::Vault;
            return Ok(());
        }
        let vault = Vault::load(&root)?;
        let mut app = App::new(self.prefs.clone(), root.clone(), vault);
        app.restore_collection(self.registry.last_collection(&root).as_deref());
        self.registry.add_workspace(&root);
        self.registry.touch_open(
            &root,
            app.notes_count(),
            app.collections_count(),
            &app.current_collection_key(),
        );
        self.vault = Some(app);
        self.picker = None;
        self.active = Active::Vault;
        self.save_warn();
        Ok(())
    }

    pub(super) fn finish(&mut self) {
        self.sync_current_vault_state();
    }

    pub(super) fn handle_key(&mut self, key: KeyEvent) -> TerminalAction {
        match self.active {
            Active::Vault => {
                let Some(app) = self.vault.as_mut() else {
                    return TerminalAction::Continue;
                };
                match app.handle_key(key) {
                    Action::None => TerminalAction::Continue,
                    Action::Quit => TerminalAction::Quit,
                    Action::SwitchWorkspace => {
                        self.open_picker_from_vault();
                        TerminalAction::Continue
                    }
                    Action::Edit(path) => TerminalAction::Edit(path),
                }
            }
            Active::Picker => {
                let Some(picker) = self.picker.as_mut() else {
                    return TerminalAction::Continue;
                };
                let action = picker.handle_key(key);
                match action {
                    PickerAction::None => TerminalAction::Continue,
                    PickerAction::Quit => TerminalAction::Quit,
                    PickerAction::Back => {
                        self.picker_back();
                        TerminalAction::Continue
                    }
                    PickerAction::Open(index) => {
                        if let Err(error) = self.picker_open(index) {
                            self.set_status(
                                localized!(
                                    self.prefs.language,
                                    "打开失败：{error}",
                                    "Open failed: {error}"
                                ),
                                MessageKind::Error,
                            );
                        }
                        TerminalAction::Continue
                    }
                    PickerAction::AddWorkspace(path) => {
                        if let Err(error) = self.picker_add_workspace(&path) {
                            if let Some(picker) = self.picker.as_mut() {
                                picker.set_add_error(localized!(
                                    self.prefs.language,
                                    "打开工作区失败：{error}",
                                    "Could not open workspace: {error}"
                                ));
                            }
                        }
                        TerminalAction::Continue
                    }
                }
            }
        }
    }

    fn paste_target(&mut self) -> Option<&mut String> {
        match self.active {
            Active::Picker => {
                let input = self.picker.as_mut()?.adding.as_mut()?;
                input.message.clear();
                Some(&mut input.path)
            }
            Active::Vault => self.vault.as_mut()?.paste_target(),
        }
    }

    pub(super) fn after_edit(&mut self, result: Result<(), EditorFailure>) {
        let Some(app) = self.vault.as_mut() else {
            return;
        };
        match result {
            Ok(()) => app.reload_after_edit(),
            Err(error) => app.set_status(
                match error {
                    EditorFailure::ExitCode(code) => localized!(
                        self.prefs.language,
                        "编辑器异常退出（退出码 {code}）",
                        "Editor exited with code {code}"
                    ),
                    EditorFailure::Signal(signal) => localized!(
                        self.prefs.language,
                        "编辑器被信号 {signal} 终止",
                        "Editor was terminated by signal {signal}"
                    ),
                    EditorFailure::Other(error) => localized!(
                        self.prefs.language,
                        "编辑器失败：{error}",
                        "Editor failed: {error}"
                    ),
                },
                MessageKind::Error,
            ),
        }
    }
}

pub(super) fn write_cwd_file(path: &Path, root: &Path) -> Result<(), NoteeError> {
    fs::write(path, format!("{}\n", root.display()))
        .map_err(|source| NoteeError::io(path.display().to_string(), source))
}

pub fn run(
    root: Option<&Path>,
    cwd_file: Option<&Path>,
    python: &str,
    timeout: Option<f64>,
    preference: Option<crate::language::Preference>,
) -> Result<(), NoteeError> {
    let mut settings = crate::settings::global()?;
    let lang = preference.unwrap_or(settings.language).resolve();
    if !std::io::stdin().is_terminal() || !std::io::stdout().is_terminal() {
        return Err(NoteeError::Invalid(
            lang.text(
                "tui 需要在交互式终端里运行",
                "The TUI requires an interactive terminal",
            )
            .to_string(),
        ));
    }
    settings.tui.language = lang;
    settings.tui.python = Some(python.to_owned());
    settings.tui.timeout = timeout;
    let initial_root = initial_tui_root(root)?;
    let registry = Registry::load_default()?;
    let prefs = std::rc::Rc::new(settings.tui);
    let mut session = Session::new(prefs.clone(), registry, initial_root)?;
    let result = crate::ui::run_terminal(
        &mut session,
        prefs.editor.as_deref(),
        |session, frame| session.render(frame),
        |session| {
            matches!(session.active, Active::Vault)
                && session.vault.as_ref().is_some_and(|app| {
                    app.reader
                        .as_ref()
                        .is_some_and(|reader| reader.preview.pending())
                        || app.reports.as_ref().is_some_and(|center| center.pending())
                })
        },
        |session, key| {
            let action = session.handle_key(key);
            // Also discard queued keystrokes on terminals without bracketed paste.
            if session.vault.as_ref().is_some_and(App::awaiting_run_prompt) {
                crate::ui::drain_pending_input();
            }
            action
        },
        Session::paste_target,
        |session, result| session.after_edit(result),
    );
    session.finish();
    let save = session.registry.save();
    result?;
    if let (Some(file), Some(root)) = (cwd_file, session.vault.as_ref().map(|app| app.root.clone()))
    {
        write_cwd_file(file, &root)?;
    }
    save
}
