use crate::i18n::{tr, trf};
use super::*;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::sync::Mutex;
use windows::Win32::Foundation::HANDLE;
use windows::Win32::Storage::FileSystem::{GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum RexAiScopeMode {
    Selected,
    #[default]
    Folder,
    Recursive,
}

impl RexAiScopeMode {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Selected => tr("ai.workflow.selected_items"),
            Self::Folder => tr("ai.workflow.current_folder"),
            Self::Recursive => tr("ai.workflow.folder_and_subfolders"),
        }
    }
}

#[derive(Clone, Default)]
pub(super) struct RexAiScope {
    pub(super) mode: RexAiScopeMode,
    pub(super) selected: Vec<PathBuf>,
}

fn scope_key(path: &Path) -> Vec<String> {
    path.components()
        .map(|part| part.as_os_str().to_string_lossy().to_lowercase())
        .collect()
}

// Open paths through the filesystem before testing containment. Build a future path
// from the nearest existing ancestor so a planned mkdir followed by a write works.
fn scope_resolve(path: &Path, future: bool) -> Result<PathBuf, String> {
    if !path.is_absolute() {
        return Err(tr("ai.workflow.a_full_path_within_the_selected_scope").into());
    }
    let mut ancestor = path;
    let mut tail = Vec::new();
    loop {
        match fs::symlink_metadata(ancestor) {
            Ok(meta) => {
                if meta.file_attributes() & 0x400 != 0 {
                    return Err(tr("ai.workflow.links_and_mount_points_are_unavailable_in").into());
                }
                let mut resolved = ancestor.canonicalize().map_err(|e| e.to_string())?;
                for name in tail.into_iter().rev() {
                    resolved.push(name);
                }
                return Ok(resolved);
            }
            Err(error) if future && error.kind() == io::ErrorKind::NotFound => {
                let name = ancestor.file_name().ok_or(tr("ai.workflow.destination_path_is_unavailable"))?;
                if !rex_ai_valid_file_name(&name.to_string_lossy()) {
                    return Err(tr("ai.workflow.invalid_file_or_folder_name").into());
                }
                tail.push(name);
                ancestor = ancestor.parent().ok_or(tr("ai.workflow.destination_folder_is_unavailable"))?;
            }
            Err(error) => return Err(trf("ai.workflow.path_is_unavailable_error", &[&error])),
        }
    }
}

fn scope_contains(
    path: &Path,
    root: &Path,
    max_depth: usize,
    future: bool,
) -> Result<bool, String> {
    let root = scope_resolve(root, false)?;
    let actual = scope_resolve(path, future)?;
    Ok(actual
        .strip_prefix(root)
        .is_ok_and(|suffix| suffix.components().count() <= max_depth))
}

impl RexAiScope {
    pub(super) fn check(
        &self,
        root: &Path,
        action: &RexAiFsAction,
        attachments: &[PathBuf],
    ) -> Result<(), String> {
        let kind = action.kind.as_str();
        let source = (!action.source.trim().is_empty())
            .then(|| rex_ai_agent_path(root, &action.source))
            .transpose()?;
        let explicitly_attached = kind == "analyze"
            && source
                .as_ref()
                .is_some_and(|path| attachments.contains(path));
        if explicitly_attached {
            return Ok(());
        }
        if root.as_os_str().is_empty() {
            return Err(tr("ai.workflow.open_a_regular_folder_to_use_file").into());
        }
        let fail = || trf("ai.workflow.the_action_falls_outside_the_scope", &[&self.mode.label()]);
        let is_scan = matches!(kind, "find" | "vision_find" | "duplicates" | "large");
        if is_scan {
            let folder = source.as_deref().unwrap_or(root);
            let depth = if self.mode == RexAiScopeMode::Recursive {
                usize::MAX
            } else {
                0
            };
            return if scope_contains(folder, root, depth, false)? {
                Ok(())
            } else {
                Err(fail())
            };
        }
        let depth = if self.mode == RexAiScopeMode::Recursive {
            usize::MAX
        } else {
            1
        };
        if let Some(path) = &source {
            if !scope_contains(path, root, depth, false)? {
                return Err(fail());
            }
            let key = scope_resolve(path, false)?;
            if self.mode == RexAiScopeMode::Selected
                && !self
                    .selected
                    .iter()
                    .any(|item| scope_resolve(item, false).is_ok_and(|selected| selected == key))
            {
                return Err(fail());
            }
            if kind != "open" && key == scope_resolve(root, false)? {
                return Err(tr("ai.workflow.the_root_folder_of_the_selected_scope").into());
            }
            if matches!(kind, "copy" | "delete")
                && path.is_dir()
                && self.mode != RexAiScopeMode::Recursive
            {
                return Err(
                    tr("ai.workflow.to_copy_or_delete_a_folder_select")
                        .into(),
                );
            }
        } else if !matches!(kind, "mkdir" | "write") {
            return Err(tr("ai.workflow.specify_the_source_item").into());
        }
        if matches!(kind, "rename" | "move" | "copy" | "mkdir" | "write") {
            let target = rex_ai_agent_destination(action, root).ok_or(tr("ai.workflow.invalid_destination"))?;
            if !target
                .file_name()
                .is_some_and(|name| rex_ai_valid_file_name(&name.to_string_lossy()))
            {
                return Err(tr("ai.workflow.invalid_destination_name").into());
            }
            if self.mode == RexAiScopeMode::Selected && source.is_none() {
                return Err(fail());
            }
            if !scope_contains(&target, root, depth, true)? {
                return Err(fail());
            }
            if scope_resolve(&target, true)? == scope_resolve(root, false)? {
                return Err(tr("ai.workflow.the_root_folder_of_the_selected_scope").into());
            }
        }
        Ok(())
    }

    pub(super) fn walk(
        &self,
        folder: &Path,
        limit: usize,
        mut visit: impl FnMut(&Path, &fs::Metadata) -> bool,
    ) -> (usize, bool) {
        let mut count = 0;
        if self.mode == RexAiScopeMode::Selected {
            for path in &self.selected {
                if count == limit {
                    return (count, true);
                }
                let Ok(meta) = fs::symlink_metadata(path) else {
                    continue;
                };
                if meta.file_attributes() & 0x400 != 0
                    || !scope_contains(path, folder, 1, false).unwrap_or(false)
                {
                    continue;
                }
                count += 1;
                if !visit(path, &meta) {
                    return (count, true);
                }
            }
            return (count, false);
        }
        let Ok(root) = scope_resolve(folder, false) else {
            return (0, false);
        };
        let mut folders = vec![(folder.to_path_buf(), 0)];
        let mut limited = false;
        while let Some((dir, depth)) = folders.pop() {
            // A folder may have been replaced with a link since it entered the queue.
            if !scope_resolve(&dir, false).is_ok_and(|path| path.starts_with(&root)) {
                continue;
            }
            let Ok(entries) = fs::read_dir(dir) else {
                continue;
            };
            for entry in entries.flatten() {
                if count >= limit {
                    return (count, true);
                }
                let path = entry.path();
                let Ok(meta) = fs::symlink_metadata(&path) else {
                    continue;
                };
                if meta.file_attributes() & 0x400 != 0 {
                    continue;
                }
                count += 1;
                if !visit(&path, &meta) {
                    return (count, true);
                }
                if self.mode == RexAiScopeMode::Recursive && meta.is_dir() {
                    if depth < 14 {
                        folders.push((path, depth + 1));
                    } else {
                        limited = true;
                    }
                }
            }
        }
        (count, limited)
    }
}

pub(super) fn rex_ai_valid_file_name(name: &str) -> bool {
    if name.is_empty()
        || name.encode_utf16().count() > 255
        || name.ends_with([' ', '.'])
        || name
            .chars()
            .any(|c| c.is_control() || r#"\/:*?"<>|"#.contains(c))
    {
        return false;
    }
    let stem = name
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end()
        .to_ascii_uppercase();
    !matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) && !["COM", "LPT"].iter().any(|prefix| {
        stem.strip_prefix(prefix).is_some_and(|digit| {
            matches!(
                digit,
                "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        })
    })
}

pub(super) fn rex_ai_set_destination(
    action: &mut RexAiFsAction,
    root: &Path,
    name: &str,
) -> Result<(), String> {
    if !rex_ai_valid_file_name(name) {
        return Err(tr("ai.workflow.enter_a_valid_name_without_a_path").into());
    }
    let existing =
        rex_ai_agent_destination(action, root).ok_or(tr("ai.workflow.could_not_determine_the_destination"))?;
    action.target = existing.with_file_name(name).to_string_lossy().into_owned();
    Ok(())
}

pub(super) fn rex_ai_number_destination(batch: &RexAiPendingBatch, index: usize) -> Option<String> {
    let action = &batch.actions[index];
    let path = rex_ai_agent_destination(action, &batch.root)?;
    let directory = action.kind == "mkdir"
        || rex_ai_agent_path(&batch.root, &action.source).is_ok_and(|path| path.is_dir());
    let full_name = path.file_name()?.to_string_lossy();
    let stem = if directory {
        full_name.as_ref()
    } else {
        path.file_stem()?.to_str()?
    };
    let extension = if directory {
        None
    } else {
        path.extension().and_then(|ext| ext.to_str())
    };
    let reserved: HashSet<_> = batch
        .actions
        .iter()
        .enumerate()
        .filter(|(n, _)| *n != index && batch.selected[*n])
        .filter_map(|(_, action)| rex_ai_agent_destination(action, &batch.root))
        .map(|path| scope_key(&path))
        .collect();
    (2..=999).find_map(|n| {
        let mut name = format!("{stem} ({n})");
        if let Some(extension) = extension {
            name.push('.');
            name.push_str(extension);
        }
        let candidate = path.with_file_name(&name);
        let vacant = fs::symlink_metadata(&candidate)
            .is_err_and(|error| error.kind() == io::ErrorKind::NotFound);
        (vacant && !reserved.contains(&scope_key(&candidate)) && rex_ai_valid_file_name(&name))
            .then_some(name)
    })
}

pub(super) fn rex_ai_stamp() -> u128 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos()
}

fn read_private(name: &str) -> Result<Option<String>, String> {
    match fs::read(rex_ai_dir()?.join(name)) {
        Ok(bytes) => rex_ai_unprotect_key(&bytes).map(Some),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.to_string()),
    }
}

fn write_private(name: &str, contents: &str) -> Result<(), String> {
    let path = rex_ai_dir()?.join(name);
    let encoded = rex_ai_protect_key(contents)?;
    let staging = path.with_extension(format!("{}.{}.tmp", std::process::id(), rex_ai_stamp()));
    if let Err(error) = fs::write(&staging, encoded).and_then(|()| fs::rename(&staging, &path)) {
        let _ = fs::remove_file(staging);
        return Err(error.to_string());
    }
    Ok(())
}

#[derive(Default)]
pub(super) struct RexAiChats {
    pub(super) active: u128,
    pub(super) items: Vec<RexAiChat>,
}

pub(super) struct RexAiChat {
    pub(super) id: u128,
    pub(super) folder: Option<PathBuf>,
    pub(super) messages: Vec<RexAiMessage>,
    pub(super) draft: String,
    pub(super) attachments: Vec<PathBuf>,
    pub(super) missing: Vec<String>,
}

impl RexAiChats {
    pub(super) fn add(&mut self, folder: Option<PathBuf>) -> u128 {
        let id = rex_ai_stamp().max(
            self.items
                .iter()
                .map(|chat| chat.id.saturating_add(1))
                .max()
                .unwrap_or(1),
        );
        self.items.push(RexAiChat {
            id,
            folder,
            messages: Vec::new(),
            draft: String::new(),
            attachments: Vec::new(),
            missing: Vec::new(),
        });
        id
    }
}

impl RexAiChat {
    pub(super) fn title(&self, messages: &[RexAiMessage]) -> String {
        messages
            .iter()
            .find(|message| message.user)
            .map(|message| message.text.chars().take(75).collect())
            .unwrap_or_else(|| tr("ai.workflow.new_chat").into())
    }
}

pub(super) fn rex_ai_load_chats() -> (RexAiChats, Vec<RexAiMessage>) {
    if let Ok(Some(text)) = read_private("ai_chats.bin") {
        let mut data = RexAiChats::default();
        for line in text.lines() {
            if let Some(id) = line.strip_prefix("active|").and_then(|id| id.parse().ok()) {
                data.active = id;
            } else if let Some((id, folder)) = line
                .strip_prefix("chat|")
                .and_then(|rest| rest.split_once('|'))
            {
                let (Ok(id), Some(folder)) = (id.parse(), rex_tabs_hex_decode(folder)) else {
                    continue;
                };
                data.items.push(RexAiChat {
                    id,
                    folder: (!folder.is_empty()).then(|| PathBuf::from(folder)),
                    messages: Vec::new(),
                    draft: String::new(),
                    attachments: Vec::new(),
                    missing: Vec::new(),
                });
            } else if let Some(chat) = data.items.last_mut() {
                if chat.messages.len() < 80 {
                    if let Some(message) = rex_ai_read_history_line(line) {
                        chat.messages.push(message);
                    }
                }
            }
        }
        if !data.items.is_empty() {
            let active = data
                .items
                .iter()
                .position(|chat| chat.id == data.active)
                .unwrap_or(0);
            data.active = data.items[active].id;
            let messages = std::mem::take(&mut data.items[active].messages);
            return (data, messages);
        }
    }
    let mut data = RexAiChats::default();
    data.active = data.add(None);
    (data, rex_ai_load_history())
}

pub(super) fn rex_ai_save_chats(chats: &RexAiChats, active: &[RexAiMessage]) -> Result<(), String> {
    let mut text = format!("active|{}\n", chats.active);
    for chat in &chats.items {
        let folder = chat
            .folder
            .as_deref()
            .map(|path| path.to_string_lossy())
            .unwrap_or_default();
        text.push_str(&format!(
            "chat|{}|{}\n",
            chat.id,
            rex_tabs_hex_encode(&folder)
        ));
        let messages = if chat.id == chats.active {
            active
        } else {
            &chat.messages
        };
        for message in &messages[messages.len().saturating_sub(80)..] {
            text.push_str(&rex_ai_history_line(message));
        }
    }
    write_private("ai_chats.bin", &text)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct FileIdentity(u32, u64);

fn file_identity(path: &Path) -> Option<FileIdentity> {
    let metadata = fs::symlink_metadata(path).ok()?;
    if metadata.file_attributes() & (0x400 | 0x4) != 0 {
        return None;
    }
    let handle = OpenOptions::new()
        .access_mode(0x80)
        .share_mode(7)
        .custom_flags(0x02000000 | 0x00200000)
        .open(path)
        .ok()?;
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    unsafe { GetFileInformationByHandle(HANDLE(handle.as_raw_handle()), &mut info) }.ok()?;
    if info.dwFileAttributes & (0x400 | 0x4) != 0 {
        return None;
    }
    let index = (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow);
    (index != 0).then_some(FileIdentity(info.dwVolumeSerialNumber, index))
}

#[derive(Clone)]
pub(super) struct RexAiUndoIdentity {
    object: FileIdentity,
    origin: FileIdentity,
    destination: FileIdentity,
}

impl RexAiUndoIdentity {
    pub(super) fn capture(source: &Path, target: &Path) -> Option<Self> {
        Some(Self {
            object: file_identity(source)?,
            origin: file_identity(source.parent()?)?,
            destination: file_identity(target.parent()?)?,
        })
    }

    pub(super) fn matches_target(&self, path: &Path) -> bool {
        file_identity(path) == Some(self.object)
    }

    fn verify(&self, source: &Path, target: &Path) -> Result<(), String> {
        if !self.matches_target(target)
            || source.parent().and_then(file_identity) != Some(self.origin)
            || target.parent().and_then(file_identity) != Some(self.destination)
        {
            return Err(tr("ai.workflow.the_file_folder_or_its_location_changed").into());
        }
        if !fs::symlink_metadata(source).is_err_and(|error| error.kind() == io::ErrorKind::NotFound)
            || rex_ai_is_protected_path(source)
            || rex_ai_is_protected_path(target)
        {
            return Err(tr("ai.workflow.the_original_name_is_taken_or_the").into());
        }
        Ok(())
    }

    fn encode(&self) -> String {
        format!(
            "{}:{}:{}:{}:{}:{}",
            self.object.0,
            self.object.1,
            self.origin.0,
            self.origin.1,
            self.destination.0,
            self.destination.1
        )
    }

    fn decode(value: &str) -> Option<Self> {
        let mut values = value.split(':');
        let mut next = || {
            Some(FileIdentity(
                values.next()?.parse().ok()?,
                values.next()?.parse().ok()?,
            ))
        };
        Some(Self {
            object: next()?,
            origin: next()?,
            destination: next()?,
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum RexAiJournalState {
    Skipped,
    Waiting,
    Running,
    Done,
    Failed,
    Undone,
}

impl RexAiJournalState {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Skipped => tr("ai.workflow.skipped"),
            Self::Waiting => tr("ai.workflow.not_started"),
            Self::Running => tr("ai.workflow.outcome_not_recorded"),
            Self::Done => tr("ai.workflow.completed"),
            Self::Failed => tr("ai.workflow.error"),
            Self::Undone => tr("ai.workflow.undone"),
        }
    }
}

#[derive(Clone)]
pub(super) struct RexAiJournalRow {
    pub(super) kind: String,
    pub(super) source: Option<PathBuf>,
    pub(super) target: Option<PathBuf>,
    pub(super) state: RexAiJournalState,
    pub(super) detail: String,
    pub(super) undo: Option<RexAiUndoIdentity>,
}

#[derive(Clone)]
pub(super) struct RexAiJournalBatch {
    pub(super) id: u128,
    pub(super) date: String,
    pub(super) rows: Vec<RexAiJournalRow>,
}

impl RexAiJournalBatch {
    pub(super) fn from_plan(batch: &RexAiPendingBatch) -> Option<Self> {
        let mut has_mutation = false;
        let rows = batch
            .actions
            .iter()
            .zip(&batch.selected)
            .map(|(action, &selected)| {
                has_mutation |= matches!(
                    action.kind.as_str(),
                    "rename" | "move" | "copy" | "mkdir" | "write" | "delete"
                );
                RexAiJournalRow {
                    kind: action.kind.clone(),
                    source: rex_ai_agent_path(&batch.root, &action.source).ok(),
                    target: rex_ai_agent_destination(action, &batch.root),
                    state: if selected {
                        RexAiJournalState::Waiting
                    } else {
                        RexAiJournalState::Skipped
                    },
                    detail: String::new(),
                    undo: None,
                }
            })
            .collect();
        has_mutation.then(|| Self {
            id: rex_ai_stamp(),
            date: Local::now().format("%d.%m.%Y %H:%M:%S").to_string(),
            rows,
        })
    }

    pub(super) fn undo_count(&self) -> usize {
        self.rows
            .iter()
            .filter(|row| row.state == RexAiJournalState::Done && row.undo.is_some())
            .count()
    }
}

fn journal_rows(text: &str) -> Vec<RexAiJournalBatch> {
    let mut batches = Vec::<RexAiJournalBatch>::new();
    for line in text.lines() {
        let parts: Vec<_> = line.split('|').collect();
        match parts.as_slice() {
            ["b", id, time] => {
                if let (Ok(id), Some(date)) = (id.parse(), rex_tabs_hex_decode(time)) {
                    batches.push(RexAiJournalBatch {
                        id,
                        date,
                        rows: Vec::new(),
                    });
                }
            }
            ["r", kind, source, target, status, detail, undo] => {
                let Some(batch) = batches.last_mut() else {
                    continue;
                };
                let state = match *status {
                    "s" => RexAiJournalState::Skipped,
                    "w" => RexAiJournalState::Waiting,
                    "r" => RexAiJournalState::Running,
                    "d" => RexAiJournalState::Done,
                    "f" => RexAiJournalState::Failed,
                    "u" => RexAiJournalState::Undone,
                    _ => continue,
                };
                let path = |value| {
                    rex_tabs_hex_decode(value)
                        .map(PathBuf::from)
                        .filter(|path| path.is_absolute())
                };
                batch.rows.push(RexAiJournalRow {
                    kind: kind.to_string(),
                    source: path(source),
                    target: path(target),
                    state,
                    detail: rex_tabs_hex_decode(detail).unwrap_or_default(),
                    undo: RexAiUndoIdentity::decode(undo),
                });
            }
            _ => {}
        }
    }
    batches
}

const JOURNAL: &str = "ai_journal.bin";
static JOURNAL_LOCK: Mutex<()> = Mutex::new(());

pub(super) fn rex_ai_read_journal() -> Result<Vec<RexAiJournalBatch>, String> {
    Ok(read_private(JOURNAL)?.map_or_else(Vec::new, |contents| journal_rows(&contents)))
}

pub(super) fn rex_ai_record_journal(batch: &RexAiJournalBatch) -> Result<(), String> {
    let _guard = JOURNAL_LOCK.lock().map_err(|_| tr("ai.workflow.the_journal_is_busy"))?;
    let mut all = rex_ai_read_journal()?;
    if let Some(old) = all.iter_mut().find(|old| old.id == batch.id) {
        *old = batch.clone();
    } else {
        all.push(batch.clone());
    }
    let mut text = String::new();
    for batch in &all[all.len().saturating_sub(100)..] {
        text.push_str(&format!(
            "b|{}|{}\n",
            batch.id,
            rex_tabs_hex_encode(&batch.date)
        ));
        for row in &batch.rows {
            let path = |path: &Option<PathBuf>| {
                path.as_ref().map_or_else(String::new, |path| {
                    rex_tabs_hex_encode(&path.to_string_lossy())
                })
            };
            let state = match row.state {
                RexAiJournalState::Skipped => "s",
                RexAiJournalState::Waiting => "w",
                RexAiJournalState::Running => "r",
                RexAiJournalState::Done => "d",
                RexAiJournalState::Failed => "f",
                RexAiJournalState::Undone => "u",
            };
            text.push_str(&format!(
                "r|{}|{}|{}|{}|{}|{}\n",
                row.kind,
                path(&row.source),
                path(&row.target),
                state,
                rex_tabs_hex_encode(&row.detail),
                row.undo
                    .as_ref()
                    .map_or_else(String::new, RexAiUndoIdentity::encode)
            ));
        }
    }
    write_private(JOURNAL, &text)
}

pub(super) fn rex_ai_revert_journal(
    batch: RexAiJournalBatch,
    canceled: &AtomicBool,
) -> RexAiOutcome {
    rex_ai_revert_logged(batch, Some(canceled), rex_ai_record_journal)
}

fn rex_ai_revert_logged(
    mut batch: RexAiJournalBatch,
    canceled: Option<&AtomicBool>,
    record: impl Fn(&RexAiJournalBatch) -> Result<(), String>,
) -> RexAiOutcome {
    let mut changed = 0;
    let mut failure = None;
    for index in (0..batch.rows.len()).rev() {
        if rex_ai_stopped(canceled) {
            break;
        }
        let row = &batch.rows[index];
        let (Some(source), Some(target), Some(identity)) = (&row.source, &row.target, &row.undo)
        else {
            continue;
        };
        if row.state != RexAiJournalState::Done {
            continue;
        }
        let paths = (source.clone(), target.clone());
        if let Err(error) = identity.verify(&paths.0, &paths.1) {
            batch.rows[index].detail = error.clone();
            let _ = record(&batch);
            failure = Some(error);
            break;
        }
        batch.rows[index].state = RexAiJournalState::Running;
        if let Err(error) = record(&batch) {
            batch.rows[index].state = RexAiJournalState::Done;
            failure = Some(error);
            break;
        }
        match rex_ai_move_without_replacement(&paths.1, &paths.0) {
            Ok(()) => {
                changed += 1;
                batch.rows[index].state = RexAiJournalState::Undone;
                batch.rows[index].detail.clear();
            }
            Err(error) => {
                batch.rows[index].state = RexAiJournalState::Done;
                batch.rows[index].detail = error.to_string();
                failure = Some(error.to_string());
            }
        }
        if let Err(error) = record(&batch) {
            failure = Some(error);
        }
        if failure.is_some() {
            break;
        }
    }
    let mut outcome = RexAiOutcome::text(match failure {
        Some(error) => trf("ai.workflow.items_restored_changed_undo_stopped_error", &[&changed, &error]),
        None => trf("ai.workflow.items_restored_changed", &[&changed]),
    });
    outcome.changed_files = changed > 0;
    outcome.journal = Some(batch);
    outcome
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbered_names_and_reserved_windows_names() {
        for value in [
            "",
            ".",
            "file.",
            "file ",
            "CON.txt",
            "COM¹.txt",
            "a\\b",
            "x:stream",
        ] {
            assert!(!rex_ai_valid_file_name(value), "{value}");
        }
        assert!(rex_ai_valid_file_name("отчёт (2).txt"));
    }

    #[test]
    fn scope_separates_selected_direct_and_recursive_reads() {
        let root = std::env::temp_dir().join(format!("rex-scope-{}", rex_ai_stamp()));
        let child = root.join("child");
        fs::create_dir_all(&child).unwrap();
        let direct = root.join("one.txt");
        fs::write(&direct, b"1").unwrap();
        fs::write(child.join("two.txt"), b"2").unwrap();
        let count_files = |mode| {
            let mut files = 0;
            RexAiScope {
                mode,
                selected: vec![direct.clone()],
            }
            .walk(&root, 100, |_, meta| {
                if meta.is_file() {
                    files += 1;
                }
                true
            });
            files
        };
        assert_eq!(count_files(RexAiScopeMode::Selected), 1);
        assert_eq!(count_files(RexAiScopeMode::Folder), 1);
        assert_eq!(count_files(RexAiScopeMode::Recursive), 2);
        let action = rex_ai_parse_action_line(
            r#"{"kind":"rename","source":"child/two.txt","target":"other.txt"}"#,
        )
        .unwrap();
        assert!(RexAiScope::default().check(&root, &action, &[]).is_err());
        assert!(RexAiScope {
            mode: RexAiScopeMode::Recursive,
            selected: vec![]
        }
        .check(&root, &action, &[])
        .is_ok());
        fs::remove_file(child.join("two.txt")).unwrap();
        fs::remove_file(direct).unwrap();
        fs::remove_dir(child).unwrap();
        fs::remove_dir(root).unwrap();
    }

    #[test]
    fn undo_identity_accepts_folder_move_and_rejects_an_occupied_origin() {
        let dir = std::env::temp_dir().join(format!("rex-undo-{}", rex_ai_stamp()));
        fs::create_dir(&dir).unwrap();
        let from = dir.join("before");
        let to = dir.join("after");
        fs::create_dir(&from).unwrap();
        let identity = RexAiUndoIdentity::capture(&from, &to).unwrap();
        rex_ai_move_without_replacement(&from, &to).unwrap();
        assert!(identity.verify(&from, &to).is_ok());
        fs::create_dir(&from).unwrap();
        assert!(identity.verify(&from, &to).is_err());
        fs::remove_dir(&from).unwrap();
        let batch = RexAiJournalBatch {
            id: rex_ai_stamp(),
            date: String::new(),
            rows: vec![RexAiJournalRow {
                kind: "move".into(),
                source: Some(from.clone()),
                target: Some(to.clone()),
                state: RexAiJournalState::Done,
                detail: String::new(),
                undo: Some(identity),
            }],
        };
        let result = rex_ai_revert_logged(batch, None, |_| Ok(()));
        assert!(result.changed_files, "{}", result.message);
        assert!(result.journal.unwrap().rows[0].state == RexAiJournalState::Undone);
        assert!(from.is_dir());
        assert!(!to.exists());
        fs::remove_dir(from).unwrap();
        fs::remove_dir(dir).unwrap();
    }
}
