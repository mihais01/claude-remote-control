//! Windows UI Automation helper for Claude Remote Control (`crc-uia`).
//!
//! Safety model:
//! - Resolve the target session title from Claude's transcript metadata
//!   (`<session-id>/custom-title.json` or transcript `custom-title` rows),
//!   falling back to the backend-provided title when metadata is unavailable.
//! - Match the active Desktop session by title and project folder; for
//!   non-active sessions, select exactly one matching sidebar entry under the
//!   matching project (expanding a collapsed project when necessary) and
//!   revalidate the active header before doing anything else.
//! - Refuse when the workstation is locked, the window is minimized/not
//!   visible, the session cannot be identified unambiguously, or a local draft
//!   exists. Never overwrite a draft and never auto-approve as a fallback.
//! - Serialize mutating operations (`submit-prompt`, `select-session`) with a
//!   named Windows mutex so concurrent backend requests cannot race the UI.
//!
//! Protocol: backend invokes `crc-uia submit-prompt --session-id ... --project
//! ... --session-title ... [--transcript-path ...] [--select]` with the prompt
//! on stdin. The helper prints a single JSON object:
//! {"status":"submitted"|"uncertain"|"failed","detail":"..."}.

use serde_json::{json, Value};
use std::ffi::c_void;
use std::fs;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};
use windows::core::{BSTR, PCWSTR, PWSTR};
use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_ABANDONED, WAIT_OBJECT_0};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
};
use windows::Win32::System::StationsAndDesktops::{
    CloseDesktop, GetUserObjectInformationW, OpenInputDesktop, DESKTOP_CONTROL_FLAGS,
    DESKTOP_SWITCHDESKTOP, UOI_NAME,
};
use windows::Win32::System::Threading::{
    CreateMutexW, OpenProcess, QueryFullProcessImageNameW, ReleaseMutex, WaitForSingleObject,
    PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::{
    CUIAutomation, ExpandCollapseState_Collapsed, IUIAutomation, IUIAutomationCondition,
    IUIAutomationElement, IUIAutomationExpandCollapsePattern, IUIAutomationInvokePattern,
    IUIAutomationTreeWalker, IUIAutomationValuePattern, TreeScope_Children, TreeScope_Descendants,
    UIA_ButtonControlTypeId, UIA_ControlTypePropertyId, UIA_DocumentControlTypeId,
    UIA_EditControlTypeId, UIA_ExpandCollapsePatternId, UIA_GroupControlTypeId,
    UIA_HyperlinkControlTypeId, UIA_InvokePatternId, UIA_MenuItemControlTypeId, UIA_NamePropertyId,
    UIA_TextControlTypeId, UIA_ValuePatternId, UIA_WindowControlTypeId,
};
use windows::Win32::UI::WindowsAndMessaging::IsIconic;

const COMPOSER_NAME: &str = "Prompt";
const SEND_BUTTON_NAME: &str = "Send";
const TITLE_SUFFIX: &str = ", rename session";
const NEW_SESSION_DOCUMENT_NAME: &str = "Claude";
fn folder_label(name: &str) -> Option<&str> {
    if let Some(value) = name
        .strip_prefix("Folder: ")
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        return Some(value);
    }
    name.strip_prefix("Environment: ")
        .map(str::trim)
        .filter(|value| !value.is_empty() && !value.eq_ignore_ascii_case("Local"))
}
const NEW_SESSION_PREFIX: &str = "New session in ";
const SETTLE_TIMEOUT: Duration = Duration::from_secs(5);
const SELECTION_TIMEOUT: Duration = Duration::from_secs(5);
const LOCK_NAME: &str = "Local\\ClaudeRemoteControl.UiaAutomation";
const DEFAULT_LOCK_TIMEOUT_MS: u32 = 15_000;
const MAX_TITLE_CHARS: usize = 500;
const MAIN_DOCUMENT_SUFFIX: &str = " - Claude Code";
const SUPPORTED_DESKTOP_VERSIONS: &[&str] = &["19.28495.1.0", "19.39161.4.0"];
const STATUS_SUFFIXES: &[&str] = &[
    "Running",
    "Needs attention",
    "Waiting",
    "Waiting for permission",
    "Waiting for input",
    "Waiting for plan approval",
    "Completed",
    "Failed",
    "Stopped",
    "Idle",
    "Unread",
    "New",
];

fn bstr_to_string(value: BSTR) -> String {
    String::try_from(value).unwrap_or_default()
}

fn bool_value(value: windows::core::BOOL) -> bool {
    value.as_bool()
}

fn normalize_text(value: &str) -> String {
    value.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn normalize_prompt_newlines(value: &str) -> String {
    value.replace("\r\n", "\n").replace('\r', "\n")
}

/// Compares the prompt written to the composer with UIA's readback. Rich-text
/// editors can normalize CRLF/LF, blank lines, or whitespace while preserving
/// every non-whitespace character; exact match and token-equivalent match are
/// both accepted so a truncation or corrupted character still fails closed.
fn prompt_text_matches(expected: &str, actual: &str) -> bool {
    let expected = normalize_prompt_newlines(expected);
    let actual = normalize_prompt_newlines(actual);
    actual == expected
        || actual.trim_end() == expected.trim_end()
        || actual.split_whitespace().eq(expected.split_whitespace())
}

fn folder_matches(folder: Option<&str>, project: &str) -> bool {
    folder.is_some_and(|value| value.trim().eq_ignore_ascii_case(project.trim()))
}

fn project_matches(name: &str, projects: &[String]) -> bool {
    projects
        .iter()
        .any(|project| folder_matches(Some(name), project))
}

fn folder_matches_any(folder: Option<&str>, projects: &[String]) -> bool {
    folder.is_some_and(|value| project_matches(value, projects))
}

fn add_project_candidate(candidates: &mut Vec<String>, name: &str) {
    let name = name.trim();
    if !name.is_empty()
        && !candidates
            .iter()
            .any(|existing| existing.eq_ignore_ascii_case(name))
    {
        candidates.push(name.to_string());
    }
}

fn cwd_from_transcript(transcript_path: &str, session_id: &str) -> Option<String> {
    let path = Path::new(transcript_path.trim());
    if transcript_path.trim().is_empty() {
        return None;
    }
    let file = fs::File::open(path).ok()?;
    let reader = BufReader::new(file);
    for (index, line) in reader.lines().map_while(Result::ok).enumerate() {
        if index > 400 {
            break;
        }
        if !line.contains("\"cwd\"") {
            continue;
        }
        let Ok(value) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        if let Some(row_session) = value.get("sessionId").and_then(Value::as_str) {
            if !session_id.trim().is_empty() && row_session != session_id.trim() {
                continue;
            }
        }
        if let Some(cwd) = value
            .get("cwd")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|cwd| !cwd.is_empty())
        {
            return Some(cwd.to_string());
        }
    }
    None
}

fn remote_origin_url(config_path: &Path) -> Option<String> {
    let text = fs::read_to_string(config_path).ok()?;
    let mut in_origin = false;
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            let normalized: String = trimmed
                .chars()
                .filter(|c| !c.is_whitespace())
                .flat_map(char::to_lowercase)
                .collect();
            in_origin = normalized == "[remote\"origin\"]";
            continue;
        }
        if !in_origin {
            continue;
        }
        let Some((key, value)) = trimmed.split_once('=') else {
            continue;
        };
        if key.trim().eq_ignore_ascii_case("url") {
            let value = value.trim().trim_matches('"');
            if !value.is_empty() {
                return Some(value.to_string());
            }
        }
    }
    None
}

fn repo_name_from_url(url: &str) -> Option<String> {
    let trimmed = url.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return None;
    }
    let path = if let Some((_, rest)) = trimmed.split_once("://") {
        rest.split_once('/')?.1
    } else if let Some((_, rest)) = trimmed.split_once(':') {
        rest
    } else {
        trimmed
    };
    let last = path.rsplit(['/', '\\']).next()?.trim();
    let name = last.strip_suffix(".git").unwrap_or(last);
    if name.is_empty()
        || !name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
    {
        return None;
    }
    Some(name.to_string())
}

/// Resolves the project label Claude Desktop uses for a session cwd. Claude
/// Desktop groups git worktree sessions under the main repository's project
/// name (derived from the main repo's origin remote name, falling back to the
/// main repo directory name) rather than the worktree directory basename.
fn git_desktop_project_name(cwd: &Path) -> Option<String> {
    let mut current: Option<&Path> = Some(cwd);
    let mut git_dir: Option<PathBuf> = None;
    while let Some(dir) = current {
        let dotgit = dir.join(".git");
        if dotgit.is_file() {
            let text = fs::read_to_string(&dotgit).ok()?;
            let line = text
                .lines()
                .find_map(|line| line.trim().strip_prefix("gitdir:").map(str::trim))?;
            let linked = PathBuf::from(line);
            if linked
                .parent()
                .and_then(|parent| parent.file_name())
                .is_some_and(|name| name.eq_ignore_ascii_case("worktrees"))
            {
                git_dir = linked
                    .parent()
                    .and_then(|parent| parent.parent())
                    .map(Path::to_path_buf);
            } else {
                git_dir = Some(linked);
            }
            break;
        }
        if dotgit.is_dir() {
            git_dir = Some(dotgit);
            break;
        }
        current = dir.parent();
    }
    let git_dir = git_dir?;
    if let Some(url) = remote_origin_url(&git_dir.join("config")) {
        if let Some(name) = repo_name_from_url(&url) {
            return Some(name);
        }
    }
    if git_dir
        .file_name()
        .is_some_and(|name| name.eq_ignore_ascii_case(".git"))
    {
        return git_dir
            .parent()
            .and_then(|parent| parent.file_name())
            .map(|name| name.to_string_lossy().to_string());
    }
    None
}

fn project_candidates(project: &str, cwd: &str, transcript_path: &str) -> Vec<String> {
    let mut candidates = Vec::new();
    add_project_candidate(&mut candidates, project);
    let mut effective_cwd = cwd.trim().to_string();
    if effective_cwd.is_empty() {
        if let Some(from_transcript) = cwd_from_transcript(transcript_path, "") {
            effective_cwd = from_transcript;
        }
    }
    if !effective_cwd.is_empty() {
        let cwd_path = Path::new(&effective_cwd);
        if let Some(name) = cwd_path.file_name().and_then(|name| name.to_str()) {
            add_project_candidate(&mut candidates, name);
        }
        if let Some(name) = git_desktop_project_name(cwd_path) {
            add_project_candidate(&mut candidates, &name);
        }
    }
    candidates
}

fn is_status_suffix(suffix: &str) -> bool {
    STATUS_SUFFIXES.contains(&suffix)
}

fn hyperlink_name_matches(name: &str, expected_title: &str) -> bool {
    let expected = normalize_text(expected_title);
    if expected.is_empty() {
        return false;
    }
    let name = normalize_text(name);
    if name == expected {
        return true;
    }
    name.strip_prefix(&expected)
        .map(str::trim)
        .is_some_and(|suffix| !suffix.is_empty() && is_status_suffix(suffix))
}

/// Extracts the installed Claude Desktop version from an MSIX executable path
/// such as `...\Claude_19.28495.1.0_x64__...\app\Claude.exe`.
fn parse_desktop_version(path: &str) -> Option<String> {
    let index = path.find("Claude_")?;
    let rest = &path[index + "Claude_".len()..];
    let version: String = rest
        .chars()
        .take_while(|ch| ch.is_ascii_digit() || *ch == '.')
        .collect();
    let trimmed = version.trim_end_matches('.');
    if trimmed.is_empty() || !trimmed.contains('.') {
        None
    } else {
        Some(trimmed.to_string())
    }
}

fn compatibility_for(version: Option<&str>, selectors_ok: bool) -> &'static str {
    if !selectors_ok {
        return "incompatible";
    }
    match version {
        Some(version) if SUPPORTED_DESKTOP_VERSIONS.contains(&version) => "supported",
        Some(_) => "unsupported_version",
        None => "unknown_version",
    }
}

fn is_claude_desktop_path(path: &str) -> bool {
    let lower = path.replace('/', "\\").to_ascii_lowercase();
    lower.ends_with("\\claude.exe")
        && (lower.contains("\\windowsapps\\claude_")
            || lower.contains("\\windowsapps\\anthropicpbc.claude_")
            || lower.contains("\\claude-3p\\claude-code\\"))
}

fn window_state_reason(locked: bool, minimized: bool, offscreen: bool) -> Option<&'static str> {
    if locked {
        Some("Windows workstation is locked; refusing UI automation")
    } else if minimized {
        Some("Claude Desktop window is minimized; refusing UI automation")
    } else if offscreen {
        Some("Claude Desktop window is not visible; refusing UI automation")
    } else {
        None
    }
}

fn custom_title_path(transcript_path: &str, session_id: &str) -> Option<PathBuf> {
    let path = Path::new(transcript_path.trim());
    if transcript_path.trim().is_empty() {
        return None;
    }
    let parent = path.parent()?;
    let stem = {
        let explicit = session_id.trim();
        if explicit.is_empty() {
            path.file_stem()?.to_string_lossy().to_string()
        } else {
            explicit.to_string()
        }
    };
    if stem.is_empty() {
        None
    } else {
        Some(parent.join(stem).join("custom-title.json"))
    }
}

fn title_from_custom_title_json(text: &str) -> Option<String> {
    let value: Value = serde_json::from_str(text).ok()?;
    let title = value.get("customTitle")?.as_str()?.trim();
    if title.is_empty() {
        None
    } else {
        Some(title.chars().take(MAX_TITLE_CHARS).collect())
    }
}

fn title_from_transcript(transcript_path: &Path, session_id: &str) -> Option<String> {
    let file = fs::File::open(transcript_path).ok()?;
    let reader = BufReader::new(file);
    let mut last: Option<String> = None;
    for line in reader.lines().map_while(Result::ok) {
        if !line.contains("custom-title") {
            continue;
        }
        let Ok(value) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        if value.get("type").and_then(Value::as_str) != Some("custom-title") {
            continue;
        }
        if let Some(row_session) = value.get("sessionId").and_then(Value::as_str) {
            if !session_id.trim().is_empty() && row_session != session_id.trim() {
                continue;
            }
        }
        if let Some(title) = value
            .get("customTitle")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|title| !title.is_empty())
        {
            last = Some(title.chars().take(MAX_TITLE_CHARS).collect());
        }
    }
    last
}

/// Resolves the UI title Claude Desktop uses for a hook session id.
/// Returns `(title, source)` with an empty title when unresolved.
fn resolve_session_title(
    transcript_path: &str,
    session_id: &str,
    fallback_title: &str,
) -> (String, &'static str) {
    if let Some(path) = custom_title_path(transcript_path, session_id) {
        if let Ok(text) = fs::read_to_string(&path) {
            if let Some(title) = title_from_custom_title_json(&text) {
                return (title, "custom-title");
            }
        }
    }
    if !transcript_path.trim().is_empty() {
        let path = Path::new(transcript_path.trim());
        if let Some(title) = title_from_transcript(path, session_id) {
            return (title, "transcript-custom-title");
        }
    }
    let fallback = fallback_title.trim();
    if fallback.is_empty() {
        (String::new(), "unresolved")
    } else {
        (
            fallback.chars().take(MAX_TITLE_CHARS).collect(),
            "session-title-fallback",
        )
    }
}

struct OperationLock {
    handle: HANDLE,
}

impl Drop for OperationLock {
    fn drop(&mut self) {
        // SAFETY: handle was returned by CreateMutexW and is owned by this guard.
        unsafe {
            let _ = ReleaseMutex(self.handle);
            let _ = CloseHandle(self.handle);
        }
    }
}

fn acquire_operation_lock(timeout_ms: u32) -> Result<OperationLock, String> {
    let name: Vec<u16> = LOCK_NAME.encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY: CreateMutexW creates or opens the named mutex; the name buffer
    // stays alive for the duration of the call.
    let handle = unsafe { CreateMutexW(None, false, PCWSTR(name.as_ptr())) }
        .map_err(|error| format!("failed to open UI automation lock: {error}"))?;
    // SAFETY: handle is a valid mutex handle.
    let wait = unsafe { WaitForSingleObject(handle, timeout_ms) };
    if wait == WAIT_OBJECT_0 || wait == WAIT_ABANDONED {
        Ok(OperationLock { handle })
    } else {
        // SAFETY: handle was created above and is not owned after a timeout.
        unsafe {
            let _ = CloseHandle(handle);
        }
        Err("another UI automation operation is in progress; refusing to overlap".to_string())
    }
}

fn is_workstation_locked() -> bool {
    // SAFETY: OpenInputDesktop probes the currently active input desktop. A
    // locked/secure desktop either fails to open or names a non-Default desktop
    // (e.g. Winlogon); both are treated as locked. Never switch desktops here.
    unsafe {
        let Ok(desktop) = OpenInputDesktop(DESKTOP_CONTROL_FLAGS(0), false, DESKTOP_SWITCHDESKTOP)
        else {
            return true;
        };
        let mut buffer = [0u16; 256];
        let mut needed = 0u32;
        let result = GetUserObjectInformationW(
            HANDLE(desktop.0),
            UOI_NAME,
            Some(buffer.as_mut_ptr() as *mut c_void),
            (buffer.len() * 2) as u32,
            Some(&mut needed),
        );
        let _ = CloseDesktop(desktop);
        match result {
            Ok(()) => {
                let length = (needed as usize / 2).saturating_sub(1).min(buffer.len());
                let name = String::from_utf16_lossy(&buffer[..length]);
                !name.trim().eq_ignore_ascii_case("Default")
            }
            Err(_) => true,
        }
    }
}

fn is_window_minimized(window: &IUIAutomationElement) -> bool {
    // SAFETY: reads the native window handle and queries its minimized state.
    unsafe {
        window
            .CurrentNativeWindowHandle()
            .map(|handle| IsIconic(handle).as_bool())
            .unwrap_or(false)
    }
}

fn process_image_path(window: &IUIAutomationElement) -> Option<String> {
    // SAFETY: reads the owning process id and queries its executable path.
    let pid = unsafe { window.CurrentProcessId().ok()? };
    if pid <= 0 {
        return None;
    }
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid as u32).ok()? };
    let mut buffer = [0u16; 1024];
    let mut size = buffer.len() as u32;
    let result = unsafe {
        QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            PWSTR(buffer.as_mut_ptr()),
            &mut size,
        )
    };
    // SAFETY: handle is owned and closed once.
    let _ = unsafe { CloseHandle(handle) };
    result.ok()?;
    Some(String::from_utf16_lossy(&buffer[..size as usize]))
}

fn desktop_version_for_window(window: &IUIAutomationElement) -> Option<String> {
    let path = process_image_path(window)?;
    if !is_claude_desktop_path(&path) {
        return None;
    }
    parse_desktop_version(&path)
}

fn ensure_supported_desktop_version(window: &IUIAutomationElement) -> Result<String, String> {
    match desktop_version_for_window(window) {
        Some(version) if SUPPORTED_DESKTOP_VERSIONS.contains(&version.as_str()) => Ok(version),
        Some(version) => Err(format!(
            "Claude Desktop version {version} is not in the tested selector set; refusing UI automation"
        )),
        None => Err(
            "could not determine a supported Claude Desktop version; refusing UI automation"
                .to_string(),
        ),
    }
}

#[derive(Default, Clone)]
struct SelectorCheck {
    session_header: bool,
    folder_button: bool,
    composer: bool,
    send_button: bool,
    sidebar_projects: bool,
    sidebar_sessions: bool,
}

impl SelectorCheck {
    fn all_present(&self) -> bool {
        self.session_header
            && self.folder_button
            && self.composer
            && self.send_button
            && self.sidebar_projects
            && self.sidebar_sessions
    }

    fn missing(&self) -> Vec<&'static str> {
        let mut missing = Vec::new();
        if !self.session_header {
            missing.push("session_header");
        }
        if !self.folder_button {
            missing.push("folder_button");
        }
        if !self.composer {
            missing.push("composer");
        }
        if !self.send_button {
            missing.push("send_button");
        }
        if !self.sidebar_projects {
            missing.push("sidebar_projects");
        }
        if !self.sidebar_sessions {
            missing.push("sidebar_sessions");
        }
        missing
    }
}

struct ActiveView {
    window: IUIAutomationElement,
    document: IUIAutomationElement,
    title: String,
    folder: Option<String>,
    composer_value: IUIAutomationValuePattern,
}

struct SidebarLookup {
    project_found: bool,
    collapsed: bool,
    matches: Vec<IUIAutomationElement>,
}

struct Ui {
    automation: IUIAutomation,
}

impl Ui {
    fn new() -> Result<Self, String> {
        // SAFETY: CoInitializeEx initializes COM for this single-threaded CLI
        // process; RPC_E_CHANGED_MODE means COM was already initialized and is
        // acceptable. CoCreateInstance creates the in-process UIAutomation
        // object; all calls happen on the same thread for this process lifetime.
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let automation: IUIAutomation =
                CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)
                    .map_err(|e| format!("failed to create UIAutomation object: {e}"))?;
            Ok(Self { automation })
        }
    }

    fn control_type_condition(
        &self,
        control_type: windows::Win32::UI::Accessibility::UIA_CONTROLTYPE_ID,
    ) -> Result<IUIAutomationCondition, String> {
        // SAFETY: Creates a property condition for the UIA control type property;
        // the VARIANT is owned for the duration of the call.
        unsafe {
            self.automation
                .CreatePropertyCondition(UIA_ControlTypePropertyId, &VARIANT::from(control_type.0))
                .map_err(|e| format!("failed to create control type condition: {e}"))
        }
    }

    fn prompt_edit_condition(&self) -> Result<IUIAutomationCondition, String> {
        let edit = self.control_type_condition(UIA_EditControlTypeId)?;
        // SAFETY: Creates a property condition for the exact accessible name
        // "Prompt"; the VARIANT lives until CreatePropertyCondition returns.
        let name = unsafe {
            self.automation
                .CreatePropertyCondition(UIA_NamePropertyId, &VARIANT::from(COMPOSER_NAME))
                .map_err(|e| format!("failed to create composer name condition: {e}"))?
        };
        // SAFETY: Combines two valid conditions; both interfaces stay alive for
        // the duration of the call.
        unsafe {
            self.automation
                .CreateAndCondition(&edit, &name)
                .map_err(|e| format!("failed to create composer condition: {e}"))
        }
    }

    fn desktop_windows(&self) -> Result<Vec<IUIAutomationElement>, String> {
        // SAFETY: GetRootElement returns the UIA desktop root element.
        let root = unsafe {
            self.automation
                .GetRootElement()
                .map_err(|e| format!("failed to get UIA root: {e}"))?
        };
        let window_cond = self.control_type_condition(UIA_WindowControlTypeId)?;
        // SAFETY: FindAll with a valid condition returns matching top-level windows.
        let windows = unsafe {
            root.FindAll(TreeScope_Children, &window_cond)
                .map_err(|e| format!("failed to enumerate top-level windows: {e}"))?
        };
        // SAFETY: Length/GetElement are valid on the returned element array.
        let count = unsafe {
            windows
                .Length()
                .map_err(|e| format!("window query failed: {e}"))?
        };
        let mut result = Vec::new();
        for index in 0..count {
            // SAFETY: index is within [0, count) from Length above.
            let Ok(window) = (unsafe { windows.GetElement(index) }) else {
                continue;
            };
            // SAFETY: CurrentName reads the cached current accessible name.
            let name = bstr_to_string(unsafe { window.CurrentName().unwrap_or_default() });
            if name == "Claude"
                && process_image_path(&window)
                    .as_deref()
                    .is_some_and(is_claude_desktop_path)
            {
                result.push(window);
            }
        }
        Ok(result)
    }

    fn find_window(&self) -> Result<IUIAutomationElement, String> {
        let mut windows = self.desktop_windows()?;
        match windows.len() {
            0 => Err("Claude Desktop window not found (is the Desktop app running?)".to_string()),
            1 => Ok(windows.remove(0)),
            _ => Err("multiple Claude Desktop windows found; refusing UI automation".to_string()),
        }
    }

    fn find_main_document(
        &self,
        window: &IUIAutomationElement,
    ) -> Result<IUIAutomationElement, String> {
        let doc_cond = self.control_type_condition(UIA_DocumentControlTypeId)?;
        let docs = unsafe { window.FindAll(TreeScope_Descendants, &doc_cond) }
            .map_err(|e| format!("failed to enumerate documents: {e}"))?;
        let count = unsafe { docs.Length() }.map_err(|e| format!("document query failed: {e}"))?;
        let mut matches = Vec::new();
        for index in 0..count {
            let Ok(doc) = (unsafe { docs.GetElement(index) }) else {
                continue;
            };
            let name = bstr_to_string(unsafe { doc.CurrentName().unwrap_or_default() });
            let aid = bstr_to_string(unsafe { doc.CurrentAutomationId().unwrap_or_default() });
            if aid == "RootWebArea"
                && name.ends_with(MAIN_DOCUMENT_SUFFIX)
                && name.len() > MAIN_DOCUMENT_SUFFIX.len()
            {
                matches.push(doc);
            }
        }
        match matches.len() {
            0 => Err(
                "Claude Desktop main app document not found; refusing UI automation".to_string(),
            ),
            1 => Ok(matches.remove(0)),
            _ => Err(
                "multiple Claude Desktop main app documents found; refusing UI automation"
                    .to_string(),
            ),
        }
    }

    fn find_new_session_document(
        &self,
        window: &IUIAutomationElement,
    ) -> Result<IUIAutomationElement, String> {
        let doc_cond = self.control_type_condition(UIA_DocumentControlTypeId)?;
        let docs = unsafe { window.FindAll(TreeScope_Descendants, &doc_cond) }
            .map_err(|e| format!("failed to enumerate documents: {e}"))?;
        let count = unsafe { docs.Length() }.map_err(|e| format!("document query failed: {e}"))?;
        let mut matches = Vec::new();
        for index in 0..count {
            let Ok(doc) = (unsafe { docs.GetElement(index) }) else {
                continue;
            };
            let name = bstr_to_string(unsafe { doc.CurrentName().unwrap_or_default() });
            let aid = bstr_to_string(unsafe { doc.CurrentAutomationId().unwrap_or_default() });
            if aid == "RootWebArea" && name == NEW_SESSION_DOCUMENT_NAME {
                matches.push(doc);
            }
        }
        match matches.len() {
            0 => Err(
                "Claude Desktop new session document not found; refusing UI automation".to_string(),
            ),
            1 => Ok(matches.remove(0)),
            _ => Err(
                "multiple Claude Desktop new session documents found; refusing UI automation"
                    .to_string(),
            ),
        }
    }

    fn inspect_new_session_view(&self, window: IUIAutomationElement) -> Result<ActiveView, String> {
        let offscreen = unsafe { window.CurrentIsOffscreen().map(bool_value).unwrap_or(true) };
        if let Some(reason) = window_state_reason(false, is_window_minimized(&window), offscreen) {
            return Err(reason.to_string());
        }
        let document = self.find_new_session_document(&window)?;
        let document_offscreen = unsafe {
            document
                .CurrentIsOffscreen()
                .map(bool_value)
                .unwrap_or(true)
        };
        if document_offscreen {
            return Err("Claude Desktop new session document is not visible".to_string());
        }
        let buttons = self.buttons_in(&document)?;
        let mut folders: Vec<String> = Vec::new();
        for button in &buttons {
            let name = bstr_to_string(unsafe { button.CurrentName().unwrap_or_default() });
            if let Some(folder) = folder_label(&name) {
                folders.push(folder.to_string());
            }
        }
        let folder =
            match folders.len() {
                0 => None,
                1 => folders.pop(),
                _ => return Err(
                    "multiple Claude Desktop project folder labels found; refusing UI automation"
                        .to_string(),
                ),
            };
        let edit_cond = self.prompt_edit_condition()?;
        let edits = unsafe { document.FindAll(TreeScope_Descendants, &edit_cond) }
            .map_err(|e| format!("failed to enumerate prompt composer: {e}"))?;
        let edit_count =
            unsafe { edits.Length() }.map_err(|e| format!("composer query failed: {e}"))?;
        if edit_count != 1 {
            return Err(match edit_count {
                0 => "prompt composer not found in the new session document".to_string(),
                _ => "multiple prompt composers found; refusing UI automation".to_string(),
            });
        }
        let edit = unsafe { edits.GetElement(0) }
            .map_err(|e| format!("prompt composer not found: {e}"))?;
        let (enabled, edit_offscreen) = unsafe {
            (
                edit.CurrentIsEnabled().map(bool_value).unwrap_or(false),
                edit.CurrentIsOffscreen().map(bool_value).unwrap_or(true),
            )
        };
        if !enabled || edit_offscreen {
            return Err(
                "prompt composer is not available in the foreground Claude Desktop window"
                    .to_string(),
            );
        }
        let composer_value: IUIAutomationValuePattern = unsafe {
            edit.GetCurrentPatternAs(UIA_ValuePatternId)
                .map_err(|e| format!("prompt composer does not support ValuePattern: {e}"))?
        };
        Ok(ActiveView {
            window,
            document,
            title: "New session".to_string(),
            folder,
            composer_value,
        })
    }

    fn find_active_view(&self) -> Result<ActiveView, String> {
        let window = self.find_window()?;
        self.inspect_window(window)
    }

    fn inspect_window(&self, window: IUIAutomationElement) -> Result<ActiveView, String> {
        // SAFETY: Reads current properties of an existing UIA element. Property
        // read errors fail closed (treated as not visible/offscreen).
        let offscreen = unsafe { window.CurrentIsOffscreen().map(bool_value).unwrap_or(true) };
        if let Some(reason) = window_state_reason(false, is_window_minimized(&window), offscreen) {
            return Err(reason.to_string());
        }
        let document = self.find_main_document(&window)?;
        let document_offscreen = unsafe {
            document
                .CurrentIsOffscreen()
                .map(bool_value)
                .unwrap_or(true)
        };
        if document_offscreen {
            return Err("Claude Desktop main app document is not visible".to_string());
        }
        let document_name = bstr_to_string(unsafe { document.CurrentName().unwrap_or_default() });
        let document_title = document_name
            .strip_suffix(MAIN_DOCUMENT_SUFFIX)
            .map(str::trim)
            .filter(|title| !title.is_empty())
            .ok_or_else(|| "Claude Desktop main app document title is unavailable".to_string())?
            .to_string();

        let buttons = self.buttons_in(&document)?;
        let mut titles: Vec<String> = Vec::new();
        let mut folders: Vec<String> = Vec::new();
        for button in &buttons {
            // SAFETY: CurrentName reads the element name.
            let name = bstr_to_string(unsafe { button.CurrentName().unwrap_or_default() });
            if let Some(value) = name.strip_suffix(TITLE_SUFFIX) {
                let title = value.trim();
                if !title.is_empty() {
                    titles.push(title.to_string());
                }
            }
            if let Some(folder) = folder_label(&name) {
                folders.push(folder.to_string());
            }
        }
        let title = match titles.len() {
            0 => return Err(
                "active Claude Desktop session header not found; a Code session may not be open"
                    .to_string(),
            ),
            1 => titles.remove(0),
            _ => {
                return Err(
                    "multiple Claude Desktop session headers found; refusing UI automation"
                        .to_string(),
                )
            }
        };
        if normalize_text(&title) != normalize_text(&document_title) {
            return Err(
                "Claude Desktop session header and document title disagree; refusing UI automation"
                    .to_string(),
            );
        }
        let folder =
            match folders.len() {
                0 => None,
                1 => folders.pop(),
                _ => return Err(
                    "multiple Claude Desktop project folder labels found; refusing UI automation"
                        .to_string(),
                ),
            };

        let edit_cond = self.prompt_edit_condition()?;
        // SAFETY: FindAll with a valid condition returns composer candidates.
        let edits = unsafe { document.FindAll(TreeScope_Descendants, &edit_cond) }
            .map_err(|e| format!("failed to enumerate prompt composer: {e}"))?;
        let edit_count =
            unsafe { edits.Length() }.map_err(|e| format!("composer query failed: {e}"))?;
        if edit_count != 1 {
            return Err(match edit_count {
                0 => "prompt composer not found in the main Claude Desktop document".to_string(),
                _ => "multiple prompt composers found; refusing UI automation".to_string(),
            });
        }
        // SAFETY: exactly one element was found above.
        let edit = unsafe { edits.GetElement(0) }
            .map_err(|e| format!("prompt composer not found: {e}"))?;
        // SAFETY: Reads current enabled/offscreen state of the composer.
        let (enabled, edit_offscreen) = unsafe {
            (
                edit.CurrentIsEnabled().map(bool_value).unwrap_or(false),
                edit.CurrentIsOffscreen().map(bool_value).unwrap_or(true),
            )
        };
        if !enabled || edit_offscreen {
            return Err(
                "prompt composer is not available in the foreground Claude Desktop window"
                    .to_string(),
            );
        }
        // SAFETY: GetCurrentPatternAs obtains the ValuePattern interface when supported.
        let composer_value: IUIAutomationValuePattern = unsafe {
            edit.GetCurrentPatternAs(UIA_ValuePatternId)
                .map_err(|e| format!("prompt composer does not support ValuePattern: {e}"))?
        };
        Ok(ActiveView {
            window,
            document,
            title,
            folder,
            composer_value,
        })
    }

    fn find_send_button(&self, view: &ActiveView) -> Result<IUIAutomationElement, String> {
        let buttons = self.buttons_in(&view.document)?;
        let mut matching: Vec<IUIAutomationElement> = Vec::new();
        for button in buttons {
            // SAFETY: Reads current accessible name and state.
            let name = bstr_to_string(unsafe { button.CurrentName().unwrap_or_default() });
            if name != SEND_BUTTON_NAME {
                continue;
            }
            let enabled = unsafe { button.CurrentIsEnabled().map(bool_value).unwrap_or(false) };
            let offscreen = unsafe { button.CurrentIsOffscreen().map(bool_value).unwrap_or(true) };
            if enabled && !offscreen {
                matching.push(button);
            }
        }
        match matching.len() {
            0 => Err("enabled Send button not found in the active session".to_string()),
            1 => Ok(matching.remove(0)),
            _ => Err("multiple Send buttons found; refusing to guess".to_string()),
        }
    }

    fn set_composer_value(&self, view: &ActiveView, value: &str) -> Result<(), String> {
        // SAFETY: ValuePattern.SetValue writes the accessible value of the composer.
        unsafe {
            view.composer_value
                .SetValue(&BSTR::from(value))
                .map_err(|e| format!("failed to set composer value: {e}"))
        }
    }

    fn composer_value(&self, view: &ActiveView) -> Result<String, String> {
        // SAFETY: CurrentValue reads the composer's current value. Any read
        // failure must fail closed instead of looking like an empty composer.
        unsafe {
            view.composer_value
                .CurrentValue()
                .map(bstr_to_string)
                .map_err(|e| format!("failed to read prompt composer value: {e}"))
        }
    }

    fn invoke_button(&self, button: &IUIAutomationElement) -> Result<(), String> {
        // SAFETY: GetCurrentPatternAs obtains InvokePattern; Invoke triggers the
        // button's accessible action on the UI element.
        unsafe {
            let invoke: IUIAutomationInvokePattern = button
                .GetCurrentPatternAs(UIA_InvokePatternId)
                .map_err(|e| format!("Send button does not support InvokePattern: {e}"))?;
            invoke
                .Invoke()
                .map_err(|e| format!("failed to invoke Send: {e}"))
        }
    }

    fn buttons_in(
        &self,
        element: &IUIAutomationElement,
    ) -> Result<Vec<IUIAutomationElement>, String> {
        let button_cond = self.control_type_condition(UIA_ButtonControlTypeId)?;
        let buttons = unsafe { element.FindAll(TreeScope_Descendants, &button_cond) }
            .map_err(|e| format!("failed to enumerate buttons: {e}"))?;
        let count = unsafe { buttons.Length() }.map_err(|e| format!("button query failed: {e}"))?;
        let mut result = Vec::new();
        for index in 0..count {
            if let Ok(button) = unsafe { buttons.GetElement(index) } {
                result.push(button);
            }
        }
        Ok(result)
    }

    fn sidebar_projects(&self, window: &IUIAutomationElement) -> Result<Vec<String>, String> {
        let document = self.find_main_document(window)?;
        let buttons = self.buttons_in(&document)?;
        let mut projects = Vec::new();
        for button in buttons {
            let name = bstr_to_string(unsafe { button.CurrentName().unwrap_or_default() });
            if let Some(rest) = name.strip_prefix(NEW_SESSION_PREFIX) {
                let project = rest.trim();
                if !project.is_empty()
                    && !projects
                        .iter()
                        .any(|existing: &String| existing.eq_ignore_ascii_case(project))
                {
                    projects.push(project.to_string());
                }
            }
        }
        projects.sort_by_key(|a| a.to_lowercase());
        Ok(projects)
    }

    fn find_new_session_button(
        &self,
        window: &IUIAutomationElement,
        project: &str,
    ) -> Result<IUIAutomationElement, String> {
        let document = self
            .find_main_document(window)
            .or_else(|_| self.find_new_session_document(window))?;
        let buttons = self.buttons_in(&document)?;
        let mut matches = Vec::new();
        for button in buttons {
            let name = bstr_to_string(unsafe { button.CurrentName().unwrap_or_default() });
            if let Some(rest) = name.strip_prefix(NEW_SESSION_PREFIX) {
                if folder_matches(Some(rest), project) {
                    let enabled =
                        unsafe { button.CurrentIsEnabled().map(bool_value).unwrap_or(false) };
                    let offscreen =
                        unsafe { button.CurrentIsOffscreen().map(bool_value).unwrap_or(true) };
                    if enabled && !offscreen {
                        matches.push(button);
                    }
                }
            }
        }
        match matches.len() {
            0 => Err(format!(
                "New session control for project {project:?} was not found in the Claude Desktop sidebar"
            )),
            1 => Ok(matches.remove(0)),
            _ => Err(format!(
                "multiple New session controls found for project {project:?}; refusing to guess"
            )),
        }
    }

    fn find_session_options_button(
        &self,
        document: &IUIAutomationElement,
        expected_title: &str,
    ) -> Result<IUIAutomationElement, String> {
        let Some(sidebar) = self.sidebar_root(document) else {
            return Err("Claude Desktop sidebar not found; refusing UI automation".to_string());
        };
        let buttons = self.buttons_in(&sidebar)?;
        let mut matches = Vec::new();
        for button in buttons {
            let name = bstr_to_string(unsafe { button.CurrentName().unwrap_or_default() });
            if let Some(rest) = name.strip_prefix("More options for ") {
                if title_matches(rest, expected_title) {
                    matches.push(button);
                }
            }
        }
        match matches.len() {
            0 => Err(
                "session options control was not found in the Claude Desktop sidebar".to_string(),
            ),
            1 => Ok(matches.remove(0)),
            _ => Err("multiple session options controls found; refusing to guess".to_string()),
        }
    }

    fn archive_session_in_window(
        &self,
        window: &IUIAutomationElement,
        projects: &[String],
        expected_title: &str,
    ) -> Result<String, String> {
        let (view, _) = match self.select_session_in_window(window, projects, expected_title) {
            Ok(value) => value,
            Err(error)
                if error
                    == "target session was not found in the Claude Desktop sidebar; refusing to select" =>
            {
                return Ok(
                    "session was not present in the Claude Desktop sidebar; marked archived".to_string(),
                )
            }
            Err(error) => return Err(error),
        };
        let options = self.find_session_options_button(&view.document, expected_title)?;
        let pattern: IUIAutomationExpandCollapsePattern = unsafe {
            options
                .GetCurrentPatternAs(UIA_ExpandCollapsePatternId)
                .map_err(|e| {
                    format!("session options control does not support ExpandCollapse: {e}")
                })?
        };
        unsafe { pattern.Expand() }
            .map_err(|e| format!("failed to open session options menu: {e}"))?;
        let mut archive_item = None;
        for _ in 0..20 {
            thread::sleep(Duration::from_millis(100));
            let menu_cond = self.control_type_condition(UIA_MenuItemControlTypeId)?;
            let root = unsafe {
                self.automation
                    .GetRootElement()
                    .map_err(|e| format!("failed to get UIA root: {e}"))?
            };
            let items = unsafe { root.FindAll(TreeScope_Descendants, &menu_cond) }
                .map_err(|e| format!("failed to enumerate menu items: {e}"))?;
            let count = unsafe { items.Length() }.map_err(|e| format!("menu query failed: {e}"))?;
            let mut matches = Vec::new();
            for index in 0..count {
                let Ok(item) = (unsafe { items.GetElement(index) }) else {
                    continue;
                };
                let name = bstr_to_string(unsafe { item.CurrentName().unwrap_or_default() });
                let offscreen =
                    unsafe { item.CurrentIsOffscreen().map(bool_value).unwrap_or(true) };
                if name == "Archive" && !offscreen {
                    matches.push(item);
                }
            }
            if matches.len() == 1 {
                archive_item = Some(matches.remove(0));
                break;
            }
            if matches.len() > 1 {
                let _ = unsafe { pattern.Collapse() };
                return Err("multiple Archive menu items found; refusing to guess".to_string());
            }
        }
        let Some(archive_item) = archive_item else {
            let _ = unsafe { pattern.Collapse() };
            return Err("Archive menu item was not found; archive unavailable".to_string());
        };
        let invoke: IUIAutomationInvokePattern = unsafe {
            archive_item
                .GetCurrentPatternAs(UIA_InvokePatternId)
                .map_err(|e| format!("Archive menu item does not support InvokePattern: {e}"))?
        };
        unsafe { invoke.Invoke() }.map_err(|e| format!("failed to invoke Archive: {e}"))?;
        let start = Instant::now();
        loop {
            thread::sleep(Duration::from_millis(150));
            let still_listed = self
                .find_session_options_button(&view.document, expected_title)
                .is_ok();
            if !still_listed {
                return Ok("session archived in Claude Desktop".to_string());
            }
            if start.elapsed() >= SELECTION_TIMEOUT {
                return Err(
                    "Archive was invoked but the session still appears in the sidebar".to_string(),
                );
            }
        }
    }

    fn hyperlinks_in(
        &self,
        element: &IUIAutomationElement,
    ) -> Result<Vec<IUIAutomationElement>, String> {
        let link_cond = self.control_type_condition(UIA_HyperlinkControlTypeId)?;
        let links = unsafe { element.FindAll(TreeScope_Descendants, &link_cond) }
            .map_err(|e| format!("failed to enumerate links: {e}"))?;
        let count = unsafe { links.Length() }.map_err(|e| format!("link query failed: {e}"))?;
        let mut result = Vec::new();
        for index in 0..count {
            if let Ok(link) = unsafe { links.GetElement(index) } {
                result.push(link);
            }
        }
        Ok(result)
    }

    fn selector_check(&self, window: &IUIAutomationElement) -> SelectorCheck {
        let mut selectors = SelectorCheck::default();
        let Ok(document) = self.find_main_document(window) else {
            return selectors;
        };
        if let Ok(buttons) = self.buttons_in(&document) {
            let mut title_buttons = 0usize;
            let mut folder_buttons = 0usize;
            for button in &buttons {
                let name = bstr_to_string(unsafe { button.CurrentName().unwrap_or_default() });
                if name.ends_with(TITLE_SUFFIX) {
                    title_buttons += 1;
                }
                if folder_label(&name).is_some() {
                    folder_buttons += 1;
                }
                if name == SEND_BUTTON_NAME {
                    selectors.send_button = true;
                }
                if name.starts_with(NEW_SESSION_PREFIX) {
                    selectors.sidebar_projects = true;
                }
            }
            selectors.session_header = title_buttons == 1;
            selectors.folder_button = folder_buttons <= 1;
        }
        if let Ok(links) = self.hyperlinks_in(&document) {
            if !links.is_empty() {
                selectors.sidebar_sessions = true;
            }
        }
        if let Ok(edit_cond) = self.prompt_edit_condition() {
            if let Ok(edits) = unsafe { document.FindAll(TreeScope_Descendants, &edit_cond) } {
                let count = unsafe { edits.Length() }.unwrap_or(0);
                selectors.composer = count == 1;
                if selectors.composer && !selectors.send_button {
                    // Claude Desktop only renders the Send control while the
                    // composer contains a draft. With an empty composer the
                    // selector is conditionally absent; find_send_button still
                    // requires exactly one enabled Send control at submit time.
                    if let Ok(edit) = unsafe { edits.GetElement(0) } {
                        if let Ok(value_pattern) = unsafe {
                            edit.GetCurrentPatternAs::<IUIAutomationValuePattern>(
                                UIA_ValuePatternId,
                            )
                        } {
                            let value = unsafe { value_pattern.CurrentValue() }
                                .map(bstr_to_string)
                                .unwrap_or_default();
                            if value.trim().is_empty() {
                                selectors.send_button = true;
                            }
                        }
                    }
                }
            }
        }
        selectors
    }

    fn sidebar_root(&self, document: &IUIAutomationElement) -> Option<IUIAutomationElement> {
        let group_cond = self.control_type_condition(UIA_GroupControlTypeId).ok()?;
        let groups = unsafe { document.FindAll(TreeScope_Descendants, &group_cond) }.ok()?;
        let count = unsafe { groups.Length() }.ok()?;
        for index in 0..count {
            let Ok(group) = (unsafe { groups.GetElement(index) }) else {
                continue;
            };
            let name = bstr_to_string(unsafe { group.CurrentName().unwrap_or_default() });
            if name != "Sidebar" {
                continue;
            }
            if let Ok(buttons) = self.buttons_in(&group) {
                if buttons.iter().any(|button| {
                    let name = bstr_to_string(unsafe { button.CurrentName().unwrap_or_default() });
                    name.starts_with(NEW_SESSION_PREFIX)
                }) {
                    return Some(group);
                }
            }
        }
        None
    }

    fn hyperlink_matches(&self, hyperlink: &IUIAutomationElement, expected_title: &str) -> bool {
        let name = bstr_to_string(unsafe { hyperlink.CurrentName().unwrap_or_default() });
        if hyperlink_name_matches(&name, expected_title) {
            return true;
        }
        if let Ok(text_cond) = self.control_type_condition(UIA_TextControlTypeId) {
            if let Ok(texts) = unsafe { hyperlink.FindAll(TreeScope_Descendants, &text_cond) } {
                let count = unsafe { texts.Length() }.unwrap_or(0);
                for index in 0..count {
                    if let Ok(text) = unsafe { texts.GetElement(index) } {
                        let text =
                            bstr_to_string(unsafe { text.CurrentName().unwrap_or_default() });
                        if normalize_text(&text) == normalize_text(expected_title) {
                            return true;
                        }
                    }
                }
            }
        }
        false
    }

    fn scan_sidebar(
        &self,
        window: &IUIAutomationElement,
        projects: &[String],
        expected_title: &str,
    ) -> SidebarLookup {
        let mut lookup = SidebarLookup {
            project_found: false,
            collapsed: false,
            matches: Vec::new(),
        };
        let Ok(document) = self.find_main_document(window) else {
            return lookup;
        };
        let Some(sidebar) = self.sidebar_root(&document) else {
            return lookup;
        };
        let Ok(walker) = (unsafe { self.automation.RawViewWalker() }) else {
            return lookup;
        };
        let mut current_project: Option<String> = None;
        self.walk_sidebar(
            &walker,
            &sidebar,
            0,
            &mut current_project,
            projects,
            expected_title,
            &mut lookup,
        );
        lookup
    }

    #[allow(clippy::too_many_arguments)]
    fn walk_sidebar(
        &self,
        walker: &IUIAutomationTreeWalker,
        element: &IUIAutomationElement,
        depth: u32,
        current_project: &mut Option<String>,
        projects: &[String],
        expected_title: &str,
        lookup: &mut SidebarLookup,
    ) {
        if depth > 20 {
            return;
        }
        let control_type = unsafe {
            element
                .CurrentControlType()
                .map(|value| value.0)
                .unwrap_or(0)
        };
        let name = bstr_to_string(unsafe { element.CurrentName().unwrap_or_default() });
        if control_type == UIA_ButtonControlTypeId.0 {
            if let Some(rest) = name.strip_prefix(NEW_SESSION_PREFIX) {
                *current_project = Some(rest.trim().to_string());
            }
            if project_matches(&name, projects) {
                lookup.project_found = true;
                if let Ok(pattern) = unsafe {
                    element.GetCurrentPatternAs::<IUIAutomationExpandCollapsePattern>(
                        UIA_ExpandCollapsePatternId,
                    )
                } {
                    if let Ok(state) = unsafe { pattern.CurrentExpandCollapseState() } {
                        if state == ExpandCollapseState_Collapsed {
                            lookup.collapsed = true;
                        }
                    }
                }
            }
        } else if control_type == UIA_HyperlinkControlTypeId.0 {
            if let Some(active_project) = current_project.as_deref() {
                if project_matches(active_project, projects)
                    && self.hyperlink_matches(element, expected_title)
                {
                    lookup.matches.push(element.clone());
                }
            }
        }
        let Ok(mut child) = (unsafe { walker.GetFirstChildElement(element) }) else {
            return;
        };
        loop {
            self.walk_sidebar(
                walker,
                &child,
                depth + 1,
                current_project,
                projects,
                expected_title,
                lookup,
            );
            match unsafe { walker.GetNextSiblingElement(&child) } {
                Ok(next) => child = next,
                Err(_) => break,
            }
        }
    }

    fn expand_project(
        &self,
        window: &IUIAutomationElement,
        projects: &[String],
    ) -> Result<(), String> {
        let document = self.find_main_document(window)?;
        let buttons = self.buttons_in(&document)?;
        for button in buttons {
            let name = bstr_to_string(unsafe { button.CurrentName().unwrap_or_default() });
            if !project_matches(&name, projects) {
                continue;
            }
            if let Ok(pattern) = unsafe {
                button.GetCurrentPatternAs::<IUIAutomationExpandCollapsePattern>(
                    UIA_ExpandCollapsePatternId,
                )
            } {
                let state = unsafe { pattern.CurrentExpandCollapseState() }
                    .map_err(|e| format!("failed to read project expansion state: {e}"))?;
                if state == ExpandCollapseState_Collapsed {
                    unsafe { pattern.Expand() }
                        .map_err(|e| format!("failed to expand project in sidebar: {e}"))?;
                    return Ok(());
                }
                return Ok(());
            }
        }
        Err("matching project was not found in the Claude Desktop sidebar".to_string())
    }

    fn select_session_in_window(
        &self,
        window: &IUIAutomationElement,
        projects: &[String],
        expected_title: &str,
    ) -> Result<(ActiveView, bool), String> {
        if let Ok(view) = self.inspect_window(window.clone()) {
            if normalize_text(&view.title) == normalize_text(expected_title)
                && folder_matches_any(view.folder.as_deref(), projects)
            {
                return Ok((view, false));
            }
        }
        let mut lookup = self.scan_sidebar(window, projects, expected_title);
        if lookup.matches.is_empty() && lookup.collapsed {
            self.expand_project(window, projects)?;
            thread::sleep(Duration::from_millis(300));
            lookup = self.scan_sidebar(window, projects, expected_title);
        }
        match lookup.matches.len() {
            0 => return Err(
                "target session was not found in the Claude Desktop sidebar; refusing to select"
                    .to_string(),
            ),
            1 => {}
            _ => return Err(
                "multiple matching sessions found in the Claude Desktop sidebar; refusing to guess"
                    .to_string(),
            ),
        }
        let hyperlink = &lookup.matches[0];
        // SAFETY: GetCurrentPatternAs obtains InvokePattern on the sidebar link.
        let invoke: IUIAutomationInvokePattern = unsafe {
            hyperlink
                .GetCurrentPatternAs(UIA_InvokePatternId)
                .map_err(|e| format!("sidebar session does not support InvokePattern: {e}"))?
        };
        // SAFETY: Invoke follows the sidebar link to select the session.
        unsafe { invoke.Invoke() }
            .map_err(|e| format!("failed to select session in Claude Desktop sidebar: {e}"))?;

        let start = Instant::now();
        loop {
            if let Ok(view) = self.inspect_window(window.clone()) {
                if normalize_text(&view.title) == normalize_text(expected_title) {
                    if folder_matches_any(view.folder.as_deref(), projects) {
                        return Ok((view, true));
                    }
                    return Err(
                        "selected Claude Desktop session folder does not match target project; refusing to submit"
                            .to_string(),
                    );
                }
            }
            if start.elapsed() >= SELECTION_TIMEOUT {
                return Err(
                    "selected Claude Desktop session did not become active within timeout; refusing to submit"
                        .to_string(),
                );
            }
            thread::sleep(Duration::from_millis(150));
        }
    }
}

fn print_result(status: &str, detail: &str) {
    println!("{}", json!({ "status": status, "detail": detail }));
}

fn run_self_check() -> (Value, i32) {
    let ui = match Ui::new() {
        Ok(ui) => ui,
        Err(error) => {
            return (
                json!({
                    "status": "failed",
                    "detail": error,
                    "compatibility": "incompatible",
                }),
                1,
            )
        }
    };
    let locked = is_workstation_locked();
    let window = ui.find_window().ok();
    let minimized = window.as_ref().map(is_window_minimized).unwrap_or(false);
    let desktop_version = window.as_ref().and_then(desktop_version_for_window);
    let selectors = window
        .as_ref()
        .map(|window| ui.selector_check(window))
        .unwrap_or_default();
    let selectors_ok = window.is_some() && selectors.all_present();
    let compatibility = compatibility_for(desktop_version.as_deref(), selectors_ok);
    let missing = selectors.missing();
    let version_supported = desktop_version
        .as_deref()
        .is_some_and(|version| SUPPORTED_DESKTOP_VERSIONS.contains(&version));
    let ok = window.is_some() && !locked && !minimized && selectors_ok && version_supported;
    let detail = if ok {
        "UI automation self-check passed".to_string()
    } else if window.is_none() {
        "Claude Desktop window not found".to_string()
    } else if locked {
        "Windows workstation is locked".to_string()
    } else if minimized {
        "Claude Desktop window is minimized".to_string()
    } else if !version_supported {
        format!(
            "Claude Desktop version {} is not in the tested selector set",
            desktop_version.as_deref().unwrap_or("unknown")
        )
    } else {
        format!("missing selectors: {}", missing.join(", "))
    };
    let payload = json!({
        "status": if ok { "ok" } else { "failed" },
        "detail": detail,
        "desktop_version": desktop_version,
        "compatibility": compatibility,
        "workstation_locked": locked,
        "window_minimized": minimized,
        "selectors": {
            "session_header": selectors.session_header,
            "folder_button": selectors.folder_button,
            "composer": selectors.composer,
            "send_button": selectors.send_button,
            "sidebar_projects": selectors.sidebar_projects,
            "sidebar_sessions": selectors.sidebar_sessions,
        },
        "missing_selectors": missing,
    });
    (payload, if ok { 0 } else { 1 })
}

fn run_inspect() -> (Value, i32) {
    let locked = is_workstation_locked();
    if locked {
        return (
            json!({
                "status": "failed",
                "detail": "Windows workstation is locked; refusing UI automation",
                "workstation_locked": true,
            }),
            1,
        );
    }
    let ui = match Ui::new() {
        Ok(ui) => ui,
        Err(error) => return (json!({"status": "failed", "detail": error}), 1),
    };
    match ui.find_active_view() {
        Ok(view) => {
            let value = match ui.composer_value(&view) {
                Ok(value) => value,
                Err(error) => return (json!({"status": "failed", "detail": error}), 1),
            };
            let desktop_version = desktop_version_for_window(&view.window);
            let selectors = ui.selector_check(&view.window);
            let selectors_ok = selectors.all_present();
            let payload = json!({
                "status": "ok",
                "active_title": view.title,
                "folder": view.folder,
                "composer_empty": value.trim().is_empty(),
                "composer_value_length": value.chars().count(),
                "workstation_locked": false,
                "window_minimized": is_window_minimized(&view.window),
                "desktop_version": desktop_version,
                "compatibility": compatibility_for(desktop_version.as_deref(), selectors_ok),
                "selectors_ok": selectors_ok,
                "missing_selectors": selectors.missing(),
            });
            (payload, 0)
        }
        Err(error) => (json!({"status": "failed", "detail": error}), 1),
    }
}

#[derive(Debug, Default)]
struct SessionArgs {
    session_id: String,
    project: String,
    cwd: String,
    session_title: String,
    transcript_path: String,
    select: bool,
    lock_timeout_ms: u32,
}

fn parse_session_args(args: &[String]) -> Result<SessionArgs, String> {
    let mut parsed = SessionArgs {
        lock_timeout_ms: DEFAULT_LOCK_TIMEOUT_MS,
        ..SessionArgs::default()
    };
    let mut index = 0;
    while index < args.len() {
        let flag = args[index].as_str();
        match flag {
            "--select" => {
                parsed.select = true;
                index += 1;
            }
            "--session-id" | "--project" | "--cwd" | "--session-title" | "--transcript-path"
            | "--lock-timeout-ms" => {
                let value = args
                    .get(index + 1)
                    .ok_or_else(|| format!("missing value for {flag}"))?
                    .clone();
                match flag {
                    "--session-id" => parsed.session_id = value,
                    "--project" => parsed.project = value,
                    "--cwd" => parsed.cwd = value,
                    "--session-title" => parsed.session_title = value,
                    "--transcript-path" => parsed.transcript_path = value,
                    "--lock-timeout-ms" => {
                        parsed.lock_timeout_ms = value
                            .parse::<u32>()
                            .map_err(|_| "invalid --lock-timeout-ms".to_string())?;
                    }
                    _ => unreachable!(),
                }
                index += 2;
            }
            _ => return Err(format!("unknown argument: {flag}")),
        }
    }
    if parsed.session_id.trim().is_empty() {
        return Err("missing --session-id".to_string());
    }
    if parsed.project.trim().is_empty() {
        return Err("missing --project".to_string());
    }
    Ok(parsed)
}

fn title_matches(actual: &str, expected: &str) -> bool {
    normalize_text(actual) == normalize_text(expected)
}

fn submit_prompt(args: SessionArgs, prompt: &str) -> (Value, i32) {
    if prompt.trim().is_empty() {
        return (json!({"status": "failed", "detail": "empty prompt"}), 1);
    }
    if is_workstation_locked() {
        return (
            json!({"status": "failed", "detail": "Windows workstation is locked; refusing UI automation"}),
            1,
        );
    }
    let ui = match Ui::new() {
        Ok(ui) => ui,
        Err(error) => return (json!({"status": "failed", "detail": error}), 1),
    };
    let (expected_title, title_source) =
        resolve_session_title(&args.transcript_path, &args.session_id, &args.session_title);
    if expected_title.is_empty() {
        return (
            json!({
                "status": "failed",
                "detail": "could not resolve target session title from metadata or arguments",
                "session_id": args.session_id,
            }),
            1,
        );
    }
    let project_candidates = project_candidates(&args.project, &args.cwd, &args.transcript_path);
    let window = match ui.find_window() {
        Ok(window) => window,
        Err(error) => return (json!({"status": "failed", "detail": error}), 1),
    };
    if is_window_minimized(&window) {
        return (
            json!({"status": "failed", "detail": "Claude Desktop window is minimized; refusing UI automation"}),
            1,
        );
    }
    if let Err(error) = ensure_supported_desktop_version(&window) {
        return (
            json!({"status": "failed", "detail": error, "session_id": args.session_id}),
            1,
        );
    }

    let mut selected = false;
    let mut view = match ui.inspect_window(window.clone()) {
        Ok(view) => Some(view),
        Err(error) => {
            if args.select {
                None
            } else {
                return (json!({"status": "failed", "detail": error}), 1);
            }
        }
    };
    let target_matches = view.as_ref().is_some_and(|view| {
        title_matches(&view.title, &expected_title)
            && folder_matches_any(view.folder.as_deref(), &project_candidates)
    });
    if !target_matches {
        if args.select && title_source == "session-title-fallback" {
            return (
                json!({
                    "status": "failed",
                    "detail": "session title metadata unavailable; refusing to select a non-active session by hook title",
                    "session_id": args.session_id,
                }),
                1,
            );
        }
        if !args.select {
            let view = view.expect("view exists when not selecting");
            if !title_matches(&view.title, &expected_title) {
                return (
                    json!({
                        "status": "failed",
                        "detail": "active Claude Desktop session title does not match target session; refusing to submit",
                        "session_id": args.session_id,
                    }),
                    1,
                );
            }
            return (
                json!({
                    "status": "failed",
                    "detail": "active Claude Desktop project folder does not match target project; refusing to submit",
                    "session_id": args.session_id,
                }),
                1,
            );
        }
        match ui.select_session_in_window(&window, &project_candidates, &expected_title) {
            Ok((selected_view, did_select)) => {
                view = Some(selected_view);
                selected = did_select;
            }
            Err(error) => {
                return (
                    json!({
                        "status": "failed",
                        "detail": error,
                        "session_id": args.session_id,
                    }),
                    1,
                )
            }
        }
    }
    let view = match view {
        Some(view) => view,
        None => {
            return (
                json!({"status": "failed", "detail": "active Claude Desktop session not found"}),
                1,
            )
        }
    };

    // Fail closed unless the active session matches the requested target.
    if !title_matches(&view.title, &expected_title) {
        return (
            json!({
                "status": "failed",
                "detail": "active Claude Desktop session title does not match target session; refusing to submit",
                "session_id": args.session_id,
            }),
            1,
        );
    }
    if !folder_matches_any(view.folder.as_deref(), &project_candidates) {
        return (
            json!({
                "status": "failed",
                "detail": "active Claude Desktop project folder does not match target project; refusing to submit",
                "session_id": args.session_id,
            }),
            1,
        );
    }

    // Re-resolve the active view immediately before touching the composer so a
    // session switch during validation cannot redirect the write.
    let view = match ui.inspect_window(view.window.clone()) {
        Ok(fresh) => fresh,
        Err(error) => return (json!({"status": "failed", "detail": error}), 1),
    };
    if !title_matches(&view.title, &expected_title)
        || !folder_matches_any(view.folder.as_deref(), &project_candidates)
    {
        return (
            json!({
                "status": "failed",
                "detail": "active Claude Desktop session changed before writing the prompt; refusing to submit",
                "session_id": args.session_id,
            }),
            1,
        );
    }
    let existing = match ui.composer_value(&view) {
        Ok(value) => value,
        Err(error) => return (json!({"status": "failed", "detail": error}), 1),
    };
    if !existing.trim().is_empty() {
        return (
            json!({
                "status": "failed",
                "detail": "composer already contains an unsent local draft; refusing to overwrite",
                "session_id": args.session_id,
            }),
            1,
        );
    }

    if let Err(error) = ui.set_composer_value(&view, prompt) {
        return (json!({"status": "failed", "detail": error}), 1);
    }
    let mut readback: Option<String> = None;
    let mut last_read_error: Option<String> = None;
    for attempt in 0..12 {
        if attempt == 0 {
            thread::sleep(Duration::from_millis(120));
        } else {
            thread::sleep(Duration::from_millis(75));
        }
        match ui.composer_value(&view) {
            Ok(value) => {
                last_read_error = None;
                let matched = prompt_text_matches(prompt, &value);
                readback = Some(value);
                if matched {
                    break;
                }
            }
            Err(error) => {
                last_read_error = Some(error);
            }
        }
    }
    let readback = match readback {
        Some(value) => value,
        None => {
            let _ = ui.set_composer_value(&view, "");
            return (
                json!({
                    "status": "failed",
                    "detail": format!(
                        "prompt text verification failed: {}",
                        last_read_error.unwrap_or_else(|| "composer readback failed".to_string())
                    ),
                }),
                1,
            );
        }
    };
    if !prompt_text_matches(prompt, &readback) {
        // Restore the empty composer since we know it was empty before.
        let _ = ui.set_composer_value(&view, "");
        let expected_chars = prompt.chars().count();
        let readback_chars = readback.chars().count();
        let expected_lines = prompt.matches('\n').count() + 1;
        let readback_lines = readback.matches('\n').count() + 1;
        return (
            json!({
                "status": "failed",
                "detail": format!(
                    "prompt text verification failed after setting composer value (expected {expected_chars} chars/{expected_lines} lines, readback {readback_chars} chars/{readback_lines} lines)",
                ),
            }),
            1,
        );
    }

    // Revalidate target and text again right before Send.
    let fresh = match ui.inspect_window(view.window.clone()) {
        Ok(fresh) => fresh,
        Err(error) => {
            let _ = ui.set_composer_value(&view, "");
            return (json!({"status": "failed", "detail": error}), 1);
        }
    };
    if !title_matches(&fresh.title, &expected_title)
        || !folder_matches(fresh.folder.as_deref(), &args.project)
    {
        return (
            json!({
                "status": "failed",
                "detail": "active Claude Desktop session changed before Send; refusing to submit",
                "session_id": args.session_id,
            }),
            1,
        );
    }
    let current = match ui.composer_value(&fresh) {
        Ok(value) => value,
        Err(error) => {
            let _ = ui.set_composer_value(&fresh, "");
            return (json!({"status": "failed", "detail": error}), 1);
        }
    };
    if !prompt_text_matches(prompt, &current) {
        let _ = ui.set_composer_value(&fresh, "");
        return (
            json!({
                "status": "failed",
                "detail": "prompt composer changed before Send; refusing to submit",
            }),
            1,
        );
    }
    let send_button = match ui.find_send_button(&fresh) {
        Ok(button) => button,
        Err(error) => {
            let _ = ui.set_composer_value(&fresh, "");
            return (json!({"status": "failed", "detail": error}), 1);
        }
    };
    if let Err(error) = ui.invoke_button(&send_button) {
        let _ = ui.set_composer_value(&fresh, "");
        return (json!({"status": "failed", "detail": error}), 1);
    }

    let start = Instant::now();
    loop {
        thread::sleep(Duration::from_millis(120));
        match ui.composer_value(&view) {
            Ok(value) if value.trim().is_empty() => {
                let still_target = ui.inspect_window(view.window.clone()).is_ok_and(|latest| {
                    title_matches(&latest.title, &expected_title)
                        && folder_matches(latest.folder.as_deref(), &args.project)
                });
                if still_target {
                    return (
                        json!({
                            "status": "submitted",
                            "detail": "prompt submitted into active Claude Desktop session",
                            "session_id": args.session_id,
                            "selected": selected,
                            "title_source": title_source,
                        }),
                        0,
                    );
                }
                return (
                    json!({
                        "status": "uncertain",
                        "detail": "Send was invoked but the active session changed before delivery could be verified",
                        "session_id": args.session_id,
                        "selected": selected,
                        "title_source": title_source,
                    }),
                    0,
                );
            }
            Ok(_) => {}
            Err(error) => {
                return (
                    json!({
                        "status": "uncertain",
                        "detail": format!("Send was invoked but composer state could not be read: {error}"),
                        "session_id": args.session_id,
                    }),
                    0,
                );
            }
        }
        if start.elapsed() >= SETTLE_TIMEOUT {
            return (
                json!({
                    "status": "uncertain",
                    "detail": "Send was invoked but the composer did not clear before timeout",
                    "session_id": args.session_id,
                    "selected": selected,
                    "title_source": title_source,
                }),
                0,
            );
        }
    }
}

fn list_projects_output() -> (Value, i32) {
    if is_workstation_locked() {
        return (
            json!({"status": "failed", "detail": "Windows workstation is locked; refusing UI automation"}),
            1,
        );
    }
    let ui = match Ui::new() {
        Ok(ui) => ui,
        Err(error) => return (json!({"status": "failed", "detail": error}), 1),
    };
    let window = match ui.find_window() {
        Ok(window) => window,
        Err(error) => return (json!({"status": "failed", "detail": error}), 1),
    };
    if is_window_minimized(&window) {
        return (
            json!({"status": "failed", "detail": "Claude Desktop window is minimized; refusing UI automation"}),
            1,
        );
    }
    match ui.sidebar_projects(&window) {
        Ok(projects) => (json!({"status": "ok", "projects": projects}), 0),
        Err(error) => (json!({"status": "failed", "detail": error}), 1),
    }
}

fn parse_project_arg(args: &[String]) -> Result<String, String> {
    let mut project: Option<String> = None;
    let mut index = 0;
    while index < args.len() {
        if args[index] == "--project" {
            if project.is_some() {
                return Err("--project may only be provided once".to_string());
            }
            let value = args
                .get(index + 1)
                .ok_or_else(|| "--project requires a value".to_string())?;
            let trimmed = value.trim();
            if trimmed.is_empty() {
                return Err("--project must not be empty".to_string());
            }
            project = Some(trimmed.to_string());
            index += 2;
            continue;
        }
        return Err(format!("unexpected argument: {}", args[index]));
    }
    project.ok_or_else(|| "--project is required".to_string())
}

fn create_session_output(project: &str, prompt: &str) -> (Value, i32) {
    if prompt.trim().is_empty() {
        return (json!({"status": "failed", "detail": "empty prompt"}), 1);
    }
    if is_workstation_locked() {
        return (
            json!({"status": "failed", "detail": "Windows workstation is locked; refusing UI automation"}),
            1,
        );
    }
    let ui = match Ui::new() {
        Ok(ui) => ui,
        Err(error) => return (json!({"status": "failed", "detail": error}), 1),
    };
    let window = match ui.find_window() {
        Ok(window) => window,
        Err(error) => return (json!({"status": "failed", "detail": error}), 1),
    };
    if is_window_minimized(&window) {
        return (
            json!({"status": "failed", "detail": "Claude Desktop window is minimized; refusing UI automation"}),
            1,
        );
    }
    if let Err(error) = ensure_supported_desktop_version(&window) {
        return (json!({"status": "failed", "detail": error}), 1);
    }
    let button = match ui.find_new_session_button(&window, project) {
        Ok(button) => button,
        Err(error) => return (json!({"status": "failed", "detail": error}), 1),
    };
    let invoke: IUIAutomationInvokePattern = match unsafe {
        button.GetCurrentPatternAs(UIA_InvokePatternId)
    } {
        Ok(pattern) => pattern,
        Err(error) => {
            return (
                json!({"status": "failed", "detail": format!("New session control does not support InvokePattern: {error}")}),
                1,
            )
        }
    };
    if let Err(error) = unsafe { invoke.Invoke() } {
        return (
            json!({"status": "failed", "detail": format!("failed to invoke New session: {error}")}),
            1,
        );
    }
    let start = Instant::now();
    let view = loop {
        thread::sleep(Duration::from_millis(150));
        if let Ok(view) = ui.inspect_new_session_view(window.clone()) {
            if folder_matches(view.folder.as_deref(), project) {
                match ui.composer_value(&view) {
                    Ok(value) if value.trim().is_empty() => break view,
                    Ok(_) => {
                        return (
                            json!({"status": "failed", "detail": "new session composer is not empty; refusing to overwrite"}),
                            1,
                        )
                    }
                    Err(_) => {}
                }
            }
        }
        if start.elapsed() >= SETTLE_TIMEOUT {
            return (
                json!({"status": "failed", "detail": "new Claude Desktop session did not become active with an empty composer"}),
                1,
            );
        }
    };
    if let Err(error) = ui.set_composer_value(&view, prompt) {
        return (json!({"status": "failed", "detail": error}), 1);
    }
    let mut readback: Option<String> = None;
    let mut last_read_error: Option<String> = None;
    for attempt in 0..12 {
        thread::sleep(Duration::from_millis(if attempt == 0 { 120 } else { 75 }));
        match ui.composer_value(&view) {
            Ok(value) => {
                last_read_error = None;
                let matched = prompt_text_matches(prompt, &value);
                readback = Some(value);
                if matched {
                    break;
                }
            }
            Err(error) => last_read_error = Some(error),
        }
    }
    let readback = match readback {
        Some(value) => value,
        None => {
            let _ = ui.set_composer_value(&view, "");
            return (
                json!({"status": "failed", "detail": format!("prompt text verification failed: {}", last_read_error.unwrap_or_else(|| "composer readback failed".to_string()))}),
                1,
            );
        }
    };
    if !prompt_text_matches(prompt, &readback) {
        let _ = ui.set_composer_value(&view, "");
        return (
            json!({"status": "failed", "detail": "prompt text verification failed after setting composer value"}),
            1,
        );
    }
    let fresh = match ui.inspect_new_session_view(view.window.clone()) {
        Ok(fresh) if folder_matches(fresh.folder.as_deref(), project) => fresh,
        Ok(_) => {
            let _ = ui.set_composer_value(&view, "");
            return (
                json!({"status": "failed", "detail": "active Claude Desktop session changed before Send; refusing to submit"}),
                1,
            );
        }
        Err(error) => {
            let _ = ui.set_composer_value(&view, "");
            return (json!({"status": "failed", "detail": error}), 1);
        }
    };
    match ui.composer_value(&fresh) {
        Ok(value) if prompt_text_matches(prompt, &value) => {}
        Ok(_) => {
            let _ = ui.set_composer_value(&fresh, "");
            return (
                json!({"status": "failed", "detail": "prompt composer changed before Send; refusing to submit"}),
                1,
            );
        }
        Err(error) => {
            let _ = ui.set_composer_value(&fresh, "");
            return (json!({"status": "failed", "detail": error}), 1);
        }
    }
    let send_button = match ui.find_send_button(&fresh) {
        Ok(button) => button,
        Err(error) => {
            let _ = ui.set_composer_value(&fresh, "");
            return (json!({"status": "failed", "detail": error}), 1);
        }
    };
    if let Err(error) = ui.invoke_button(&send_button) {
        let _ = ui.set_composer_value(&fresh, "");
        return (json!({"status": "failed", "detail": error}), 1);
    }
    let sent = Instant::now();
    loop {
        thread::sleep(Duration::from_millis(120));
        let current = ui
            .inspect_new_session_view(window.clone())
            .or_else(|_| ui.inspect_window(window.clone()));
        if let Ok(current) = current {
            match ui.composer_value(&current) {
                Ok(value) if value.trim().is_empty() => {
                    return (
                        json!({"status": "submitted", "detail": "initial prompt submitted into new Claude Desktop session", "project": project}),
                        0,
                    )
                }
                Ok(_) => {}
                Err(error) => {
                    return (
                        json!({"status": "uncertain", "detail": format!("Send was invoked but composer state could not be read: {error}")}),
                        0,
                    )
                }
            }
        }
        if sent.elapsed() >= SETTLE_TIMEOUT {
            return (
                json!({"status": "uncertain", "detail": "Send was invoked but the composer did not clear before timeout"}),
                0,
            );
        }
    }
}

fn archive_session_output(args: &SessionArgs) -> (Value, i32) {
    if is_workstation_locked() {
        return (
            json!({"status": "failed", "detail": "Windows workstation is locked; refusing UI automation"}),
            1,
        );
    }
    let ui = match Ui::new() {
        Ok(ui) => ui,
        Err(error) => return (json!({"status": "failed", "detail": error}), 1),
    };
    let (expected_title, _) =
        resolve_session_title(&args.transcript_path, &args.session_id, &args.session_title);
    if expected_title.is_empty() {
        return (
            json!({"status": "failed", "detail": "could not resolve target session title from metadata or arguments"}),
            1,
        );
    }
    let project_candidates = project_candidates(&args.project, &args.cwd, &args.transcript_path);
    let window = match ui.find_window() {
        Ok(window) => window,
        Err(error) => return (json!({"status": "failed", "detail": error}), 1),
    };
    if is_window_minimized(&window) {
        return (
            json!({"status": "failed", "detail": "Claude Desktop window is minimized; refusing UI automation"}),
            1,
        );
    }
    if let Err(error) = ensure_supported_desktop_version(&window) {
        return (json!({"status": "failed", "detail": error}), 1);
    }
    match ui.archive_session_in_window(&window, &project_candidates, &expected_title) {
        Ok(detail) => (
            json!({"status": "archived", "detail": detail, "session_id": args.session_id}),
            0,
        ),
        Err(error) => (json!({"status": "failed", "detail": error}), 1),
    }
}

fn resolve_session_output(args: &SessionArgs) -> (Value, i32) {
    if is_workstation_locked() {
        return (
            json!({"status": "failed", "detail": "Windows workstation is locked"}),
            1,
        );
    }
    let (expected_title, title_source) =
        resolve_session_title(&args.transcript_path, &args.session_id, &args.session_title);
    if expected_title.is_empty() {
        return (
            json!({
                "status": "failed",
                "detail": "could not resolve target session title from metadata or arguments",
                "session_id": args.session_id,
            }),
            1,
        );
    }
    let ui = match Ui::new() {
        Ok(ui) => ui,
        Err(error) => return (json!({"status": "failed", "detail": error}), 1),
    };
    let window = match ui.find_window() {
        Ok(window) => window,
        Err(error) => return (json!({"status": "failed", "detail": error}), 1),
    };
    let minimized = is_window_minimized(&window);
    let project_candidates = project_candidates(&args.project, &args.cwd, &args.transcript_path);
    let active = ui.inspect_window(window.clone()).ok();
    let active_matches = active.as_ref().is_some_and(|view| {
        title_matches(&view.title, &expected_title)
            && folder_matches_any(view.folder.as_deref(), &project_candidates)
    });
    let lookup = ui.scan_sidebar(&window, &project_candidates, &expected_title);
    let payload = json!({
        "status": "ok",
        "session_id": args.session_id,
        "project": args.project,
        "project_candidates": project_candidates,
        "expected_title": expected_title,
        "title_source": title_source,
        "active_matches": active_matches,
        "active_title": active.as_ref().map(|view| view.title.clone()),
        "active_folder": active.as_ref().and_then(|view| view.folder.clone()),
        "window_minimized": minimized,
        "project_found": lookup.project_found || active_matches,
        "project_collapsed": lookup.collapsed,
        "sidebar_match_count": lookup.matches.len(),
        "sidebar_unique_match": lookup.matches.len() == 1,
        "desktop_version": desktop_version_for_window(&window),
    });
    (payload, 0)
}

fn select_session_output(args: &SessionArgs) -> (Value, i32) {
    if is_workstation_locked() {
        return (
            json!({"status": "failed", "detail": "Windows workstation is locked"}),
            1,
        );
    }
    let (expected_title, title_source) =
        resolve_session_title(&args.transcript_path, &args.session_id, &args.session_title);
    if expected_title.is_empty() {
        return (
            json!({
                "status": "failed",
                "detail": "could not resolve target session title from metadata or arguments",
                "session_id": args.session_id,
            }),
            1,
        );
    }
    if title_source == "session-title-fallback" {
        return (
            json!({
                "status": "failed",
                "detail": "session title metadata unavailable; refusing to select a non-active session by hook title",
                "session_id": args.session_id,
            }),
            1,
        );
    }
    let ui = match Ui::new() {
        Ok(ui) => ui,
        Err(error) => return (json!({"status": "failed", "detail": error}), 1),
    };
    let window = match ui.find_window() {
        Ok(window) => window,
        Err(error) => return (json!({"status": "failed", "detail": error}), 1),
    };
    if is_window_minimized(&window) {
        return (
            json!({"status": "failed", "detail": "Claude Desktop window is minimized"}),
            1,
        );
    }
    if let Err(error) = ensure_supported_desktop_version(&window) {
        return (
            json!({"status": "failed", "detail": error, "session_id": args.session_id}),
            1,
        );
    }
    let project_candidates = project_candidates(&args.project, &args.cwd, &args.transcript_path);
    match ui.select_session_in_window(&window, &project_candidates, &expected_title) {
        Ok((view, selected)) => (
            json!({
                "status": "ok",
                "selected": selected,
                "already_active": !selected,
                "session_id": args.session_id,
                "title": view.title,
                "title_source": title_source,
                "folder": view.folder,
                "desktop_version": desktop_version_for_window(&view.window),
            }),
            0,
        ),
        Err(error) => (
            json!({
                "status": "failed",
                "detail": error,
                "session_id": args.session_id,
            }),
            1,
        ),
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(command) = args.first().map(String::as_str) else {
        eprintln!("usage: crc-uia submit-prompt --session-id <id> --project <name> --session-title <title> [--cwd <path>] [--transcript-path <path>] [--select]");
        eprintln!("       crc-uia select-session --session-id <id> --project <name> [--cwd <path>] [--transcript-path <path>] [--session-title <title>]");
        eprintln!("       crc-uia resolve-session --session-id <id> --project <name> [--cwd <path>] [--transcript-path <path>] [--session-title <title>]");
        eprintln!("       crc-uia list-projects");
        eprintln!("       crc-uia create-session --project <name>");
        eprintln!("       crc-uia archive-session --session-id <id> --project <name> --session-title <title> [--cwd <path>] [--transcript-path <path>]");
        eprintln!("       crc-uia inspect");
        eprintln!("       crc-uia self-check");
        std::process::exit(2);
    };
    match command {
        "inspect" => {
            let (payload, code) = run_inspect();
            println!("{payload}");
            std::process::exit(code);
        }
        "self-check" => {
            let (payload, code) = run_self_check();
            println!("{payload}");
            std::process::exit(code);
        }
        "resolve-session" => {
            let parsed = match parse_session_args(&args[1..]) {
                Ok(parsed) => parsed,
                Err(error) => {
                    print_result("failed", &error);
                    std::process::exit(2);
                }
            };
            let (payload, code) = resolve_session_output(&parsed);
            println!("{payload}");
            std::process::exit(code);
        }
        "list-projects" => {
            let (payload, code) = list_projects_output();
            println!("{payload}");
            std::process::exit(code);
        }
        "create-session" => {
            let project = match parse_project_arg(&args[1..]) {
                Ok(project) => project,
                Err(error) => {
                    print_result("failed", &error);
                    std::process::exit(2);
                }
            };
            let mut prompt = String::new();
            if std::io::stdin().read_to_string(&mut prompt).is_err() {
                print_result("failed", "failed to read prompt from stdin");
                std::process::exit(1);
            }
            let lock = match acquire_operation_lock(DEFAULT_LOCK_TIMEOUT_MS) {
                Ok(lock) => lock,
                Err(error) => {
                    print_result("failed", &error);
                    std::process::exit(1);
                }
            };
            let (payload, code) = create_session_output(&project, &prompt);
            drop(lock);
            println!("{payload}");
            std::process::exit(code);
        }
        "archive-session" => {
            let parsed = match parse_session_args(&args[1..]) {
                Ok(parsed) => parsed,
                Err(error) => {
                    print_result("failed", &error);
                    std::process::exit(2);
                }
            };
            let lock = match acquire_operation_lock(parsed.lock_timeout_ms) {
                Ok(lock) => lock,
                Err(error) => {
                    print_result("failed", &error);
                    std::process::exit(1);
                }
            };
            let (payload, code) = archive_session_output(&parsed);
            drop(lock);
            println!("{payload}");
            std::process::exit(code);
        }
        "select-session" => {
            let parsed = match parse_session_args(&args[1..]) {
                Ok(parsed) => parsed,
                Err(error) => {
                    print_result("failed", &error);
                    std::process::exit(2);
                }
            };
            let lock = match acquire_operation_lock(parsed.lock_timeout_ms) {
                Ok(lock) => lock,
                Err(error) => {
                    print_result("failed", &error);
                    std::process::exit(1);
                }
            };
            let (payload, code) = select_session_output(&parsed);
            drop(lock);
            println!("{payload}");
            std::process::exit(code);
        }
        "submit-prompt" => {
            let parsed = match parse_session_args(&args[1..]) {
                Ok(parsed) => parsed,
                Err(error) => {
                    print_result("failed", &error);
                    std::process::exit(2);
                }
            };
            let mut prompt = String::new();
            if std::io::stdin().read_to_string(&mut prompt).is_err() {
                print_result("failed", "failed to read prompt from stdin");
                std::process::exit(1);
            }
            let lock = match acquire_operation_lock(parsed.lock_timeout_ms) {
                Ok(lock) => lock,
                Err(error) => {
                    print_result("failed", &error);
                    std::process::exit(1);
                }
            };
            let (payload, code) = submit_prompt(parsed, &prompt);
            drop(lock);
            println!("{payload}");
            std::process::exit(code);
        }
        other => {
            print_result("failed", &format!("unknown command: {other}"));
            std::process::exit(2);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "crc-uia-test-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn parses_desktop_versions_from_msix_paths() {
        assert_eq!(
            parse_desktop_version(
                r"C:\Program Files\WindowsApps\Claude_19.28495.1.0_x64__test\app\Claude.exe"
            )
            .as_deref(),
            Some("19.28495.1.0")
        );
        assert_eq!(
            parse_desktop_version(
                r"C:\Program Files\WindowsApps\AnthropicPBC.Claude_19.9903.1.0_x64__test\app\Claude.exe"
            )
            .as_deref(),
            Some("19.9903.1.0")
        );
        assert_eq!(parse_desktop_version(r"C:\other\Claude.exe"), None);
        assert_eq!(parse_desktop_version("Claude_1_x64"), None);
    }

    #[test]
    fn parses_project_folder_labels_from_old_and_new_desktop_versions() {
        assert_eq!(
            folder_label("Folder: claude-remote-control"),
            Some("claude-remote-control")
        );
        assert_eq!(
            folder_label("Environment: HabitatFlow"),
            Some("HabitatFlow")
        );
        assert_eq!(folder_label("Environment: Local"), None);
        assert_eq!(folder_label("Runs on: Local"), None);
    }

    #[test]
    fn classifies_compatibility_and_desktop_paths() {
        assert_eq!(compatibility_for(Some("19.28495.1.0"), true), "supported");
        assert_eq!(compatibility_for(Some("19.39161.4.0"), true), "supported");
        assert_eq!(
            compatibility_for(Some("19.9903.1.0"), true),
            "unsupported_version"
        );
        assert_eq!(
            compatibility_for(Some("99.0.0.0"), true),
            "unsupported_version"
        );
        assert_eq!(compatibility_for(None, true), "unknown_version");
        assert_eq!(
            compatibility_for(Some("19.28495.1.0"), false),
            "incompatible"
        );
        assert!(is_claude_desktop_path(
            r"C:\Program Files\WindowsApps\Claude_19.28495.1.0_x64__test\app\Claude.exe"
        ));
        assert!(is_claude_desktop_path(
            r"C:\Program Files\WindowsApps\AnthropicPBC.Claude_19.9903.1.0_x64__test\app\Claude.exe"
        ));
        assert!(!is_claude_desktop_path(r"C:\Temp\Claude.exe"));
        assert!(!is_claude_desktop_path(
            r"C:\Temp\Evil\WindowsApps\Claude_1.0\app\other.exe"
        ));
    }

    #[test]
    fn window_state_reasons_fail_closed() {
        assert!(window_state_reason(true, false, false)
            .unwrap()
            .contains("locked"));
        assert!(window_state_reason(false, true, false)
            .unwrap()
            .contains("minimized"));
        assert!(window_state_reason(false, false, true)
            .unwrap()
            .contains("not visible"));
        assert!(window_state_reason(false, false, false).is_none());
    }

    #[test]
    fn matches_sidebar_hyperlink_names_and_status_suffixes() {
        assert!(hyperlink_name_matches(
            "CRC desktop demo",
            "CRC desktop demo"
        ));
        assert!(hyperlink_name_matches(
            "Open-source Claude remote control Running",
            "Open-source Claude remote control"
        ));
        assert!(hyperlink_name_matches("Title Needs attention", "Title"));
        assert!(!hyperlink_name_matches("Title Extended", "Title"));
        assert!(!hyperlink_name_matches("Other Title Running", "Title"));
        assert!(!hyperlink_name_matches("Anything", ""));
    }

    #[test]
    fn parses_session_arguments_and_flags() {
        let args = vec![
            "--session-id".to_string(),
            "s1".to_string(),
            "--project".to_string(),
            "proj".to_string(),
            "--cwd".to_string(),
            r"C:\work\proj".to_string(),
            "--session-title".to_string(),
            "Title".to_string(),
            "--transcript-path".to_string(),
            "C:/tmp/s1.jsonl".to_string(),
            "--select".to_string(),
            "--lock-timeout-ms".to_string(),
            "1234".to_string(),
        ];
        let parsed = parse_session_args(&args).unwrap();
        assert_eq!(parsed.session_id, "s1");
        assert_eq!(parsed.project, "proj");
        assert_eq!(parsed.cwd, r"C:\work\proj");
        assert_eq!(parsed.session_title, "Title");
        assert_eq!(parsed.transcript_path, "C:/tmp/s1.jsonl");
        assert!(parsed.select);
        assert_eq!(parsed.lock_timeout_ms, 1234);
        assert!(parse_session_args(&["--select".to_string()]).is_err());
        assert!(parse_session_args(&["--project".to_string()]).is_err());
        assert!(parse_session_args(&["--bogus".to_string()]).is_err());
    }

    #[test]
    fn prompt_text_matches_tolerates_composer_whitespace_normalization() {
        let prompt = "Please inspect the attached file(s).\n\nAttached files (local workstation paths):\n- photo.png (image/png, 12 bytes): C:\\work\\data\\uploads\\id-1\n";
        let crlf = prompt.replace('\n', "\r\n");
        assert!(prompt_text_matches(prompt, prompt));
        assert!(prompt_text_matches(prompt, &crlf));
        assert!(prompt_text_matches(prompt, &prompt.replace('\n', "\r")));
        assert!(prompt_text_matches(prompt, &prompt.replace("\n\n", "\n")));
        assert!(prompt_text_matches(
            prompt,
            &prompt.split_whitespace().collect::<Vec<_>>().join(" ")
        ));
        assert!(prompt_text_matches(prompt, &format!("{prompt}  \r\n")));
        assert!(!prompt_text_matches(prompt, ""));
        assert!(!prompt_text_matches(
            prompt,
            &crlf.replace("photo.png", "other.png")
        ));
        assert!(!prompt_text_matches(prompt, &prompt[..prompt.len() - 5]));
    }

    #[test]
    fn resolves_custom_title_from_metadata_with_fallbacks() {
        let dir = temp_dir("titles");
        let transcript = dir.join("session-1.jsonl");
        fs::write(&transcript, "{\"type\":\"user\"}\n").unwrap();

        // No metadata yet: fallback to the backend title.
        let (title, source) =
            resolve_session_title(transcript.to_str().unwrap(), "session-1", "Fallback title");
        assert_eq!(title, "Fallback title");
        assert_eq!(source, "session-title-fallback");

        // Transcript custom-title row.
        fs::write(
            &transcript,
            "{\"type\":\"user\"}\n{\"type\":\"custom-title\",\"customTitle\":\"Transcript title\"}\n",
        )
        .unwrap();
        let (title, source) =
            resolve_session_title(transcript.to_str().unwrap(), "session-1", "Fallback title");
        assert_eq!(title, "Transcript title");
        assert_eq!(source, "transcript-custom-title");

        // Sibling custom-title.json takes precedence.
        let session_dir = dir.join("session-1");
        fs::create_dir_all(&session_dir).unwrap();
        fs::write(
            session_dir.join("custom-title.json"),
            r#"{"customTitle":"Metadata title"}"#,
        )
        .unwrap();
        let (title, source) =
            resolve_session_title(transcript.to_str().unwrap(), "session-1", "Fallback title");
        assert_eq!(title, "Metadata title");
        assert_eq!(source, "custom-title");

        let (title, source) = resolve_session_title("", "missing", "  ");
        assert!(title.is_empty());
        assert_eq!(source, "unresolved");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn folders_compare_case_insensitively() {
        assert!(folder_matches(Some("Demo-Project"), "demo-project"));
        assert!(!folder_matches(Some("other"), "demo-project"));
        assert!(!folder_matches(None, "demo-project"));
        let projects = vec!["demo-project".to_string(), "Dotfiles".to_string()];
        assert!(folder_matches_any(Some("dotfiles"), &projects));
        assert!(folder_matches_any(Some("demo-project"), &projects));
        assert!(!folder_matches_any(Some("other"), &projects));
    }

    #[test]
    fn derives_repo_names_from_remote_urls() {
        assert_eq!(
            repo_name_from_url("https://github.com/example/dotfiles.git").as_deref(),
            Some("dotfiles")
        );
        assert_eq!(
            repo_name_from_url("host.invalid:owner/dotfiles.git").as_deref(),
            Some("dotfiles")
        );
        assert_eq!(
            repo_name_from_url("C:/Users/demo/dotfiles/").as_deref(),
            Some("dotfiles")
        );
        assert_eq!(repo_name_from_url(""), None);
        assert_eq!(repo_name_from_url("https://example.invalid/"), None);
    }

    #[test]
    fn worktree_project_candidates_include_main_repo_name() {
        let dir = temp_dir("worktree");
        let main = dir.join("main-repo");
        let git_dir = main.join(".git");
        let linked_git_dir = git_dir.join("worktrees").join("wt");
        fs::create_dir_all(&linked_git_dir).unwrap();
        fs::write(
            git_dir.join("config"),
            "[remote \"origin\"]\n\turl = https://example.invalid/owner/dotfiles.git\n",
        )
        .unwrap();
        let worktree = dir.join("worktrees").join("random-input-box-27e54e");
        fs::create_dir_all(&worktree).unwrap();
        fs::write(
            worktree.join(".git"),
            format!("gitdir: {}\n", linked_git_dir.display()),
        )
        .unwrap();
        let candidates =
            project_candidates("random-input-box-27e54e", worktree.to_str().unwrap(), "");
        assert!(candidates
            .iter()
            .any(|name| name == "random-input-box-27e54e"));
        assert!(candidates.iter().any(|name| name == "dotfiles"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn parses_create_session_project_argument() {
        let args = vec!["--project".to_string(), " alpha ".to_string()];
        assert_eq!(parse_project_arg(&args).unwrap(), "alpha");
        assert!(parse_project_arg(&[]).is_err());
        assert!(parse_project_arg(&["--project".to_string()]).is_err());
        assert!(parse_project_arg(&["--project".to_string(), " ".to_string()]).is_err());
        assert!(parse_project_arg(&["--other".to_string()]).is_err());
    }
}
