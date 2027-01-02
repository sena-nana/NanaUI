//! Shared, strictly de-identified stability and crash summary extraction
//! from `.nlog` snapshots.
//!
//! Supports all five stability snapshot kinds (`Panic`, `NativeCrash`,
//! `UncleanExit`, `MainThreadStalled`, `GpuDeviceLost`) and exposes strict
//! redaction helpers so diagnostic package exports and remote telemetry share
//! the exact same sanitization guarantees:
//! - never leaks panic payload free text, absolute local paths, usernames,
//!   hostnames, raw memory addresses, or symbol names;
//! - strips local drive/home/workspace prefixes from panic locations;
//! - restricts stack frames to `module+0xoffset` (capped at 16 frames);
//! - restricts recent events to consecutive-deduplicated static event names
//!   matching `[a-z0-9_.-]` (capped at 12 entries).

use std::collections::VecDeque;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::crash::{
    CrashKind, DEVICE_LOST_REASON, NATIVE_CRASH_REASON, PANIC_REASON, STALL_REASON,
    UNCLEAN_EXIT_REASON, snapshot_reason,
};
use crate::files::sanitize;
use crate::nlog::{Entry, NlogFile, Value, read_file};
use crate::runtime::{Diagnostics, global};

const MAX_HEADER_CHARS: usize = 32;
const MAX_THREAD_CHARS: usize = 48;
const MAX_LOCATION_CHARS: usize = 128;
const MAX_MODULE_CHARS: usize = 48;
const MAX_STALL_CALLBACK_CHARS: usize = 64;
const MAX_STACK_FRAMES: usize = 16;
const MAX_RECENT_EVENTS: usize = 12;

/// Classification of a persisted stability snapshot in the crash directory.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StabilityKind {
    /// A Rust panic (`-panic.nlog` / `diagnostics.panic`).
    Panic,
    /// An unhandled native exception or C `abort()` (`-native-crash.nlog` /
    /// `diagnostics.native_crash`).
    NativeCrash,
    /// A prior session that disappeared without shutting down cleanly
    /// (`-unclean-exit.nlog` / `diagnostics.unclean_exit`).
    UncleanExit,
    /// An event-loop stall (`-stall.nlog` / `diagnostics.main_thread_stalled`).
    MainThreadStalled,
    /// A GPU device loss (`-device-lost.nlog` / `gpu.device_lost`).
    GpuDeviceLost,
}

impl StabilityKind {
    /// Convert to [`CrashKind`] if this stability snapshot represents a process
    /// crash (`Panic`, `NativeCrash`, or `UncleanExit`).
    pub const fn as_crash_kind(self) -> Option<CrashKind> {
        match self {
            Self::Panic => Some(CrashKind::Panic),
            Self::NativeCrash => Some(CrashKind::NativeCrash),
            Self::UncleanExit => Some(CrashKind::UncleanExit),
            Self::MainThreadStalled | Self::GpuDeviceLost => None,
        }
    }
}

impl From<CrashKind> for StabilityKind {
    fn from(kind: CrashKind) -> Self {
        match kind {
            CrashKind::Panic => Self::Panic,
            CrashKind::NativeCrash => Self::NativeCrash,
            CrashKind::UncleanExit => Self::UncleanExit,
        }
    }
}

/// Metadata for a stability snapshot file found in a crash directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StabilitySnapshot {
    pub kind: StabilityKind,
    /// The snapshot's modification time.
    pub time: SystemTime,
    /// Modification time in whole seconds since the Unix epoch.
    pub time_unix_secs: u64,
    /// File stem of the snapshot (without `.nlog`), used for watermark
    /// deduplication when multiple snapshots share the same second.
    pub snapshot_name: String,
    pub path: PathBuf,
}

/// De-identified structural summary extracted from a local `.nlog` stability
/// snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StabilitySummary {
    pub kind: StabilityKind,
    pub time_unix_secs: u64,
    /// File stem of the snapshot (for local watermark deduplication only).
    pub snapshot_name: String,
    pub app_version: String,
    pub build_id: String,
    pub os: String,
    pub arch: String,
    pub thread: Option<String>,
    pub panic_location: Option<String>,
    pub exception_code: Option<String>,
    pub stall_callback: Option<String>,
    pub stall_duration_ms: Option<u64>,
    pub stack_frames: Vec<String>,
    pub uptime_secs: Option<u64>,
    pub recent_events: Vec<String>,
}

/// Alias matching the cross-repo telemetry and diagnostics contract.
pub type CrashSummary = StabilitySummary;

fn stability_kind_of(reason: &str) -> Option<StabilityKind> {
    match reason {
        PANIC_REASON => Some(StabilityKind::Panic),
        NATIVE_CRASH_REASON => Some(StabilityKind::NativeCrash),
        UNCLEAN_EXIT_REASON => Some(StabilityKind::UncleanExit),
        STALL_REASON => Some(StabilityKind::MainThreadStalled),
        DEVICE_LOST_REASON => Some(StabilityKind::GpuDeviceLost),
        _ => None,
    }
}

/// List stability snapshots for `app_id` in `dir`, optionally filtered to
/// snapshots with `time_unix_secs >= since`.
///
/// Results are sorted chronologically (oldest first, breaking ties by
/// `snapshot_name`) so callers can advance a `(time_unix_secs, snapshot_name)`
/// watermark monotonically.
pub fn recent_stability_snapshots_in(
    dir: &Path,
    app_id: &str,
    since_unix_secs: Option<u64>,
) -> Vec<StabilitySnapshot> {
    let app = sanitize(app_id);
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut snapshots: Vec<StabilitySnapshot> = entries
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let path = entry.path();
            let name = path.file_name()?.to_str()?;
            let reason = snapshot_reason(name, &app)?;
            let kind = stability_kind_of(reason)?;
            let snapshot_name = path.file_stem()?.to_str()?.to_owned();
            let meta = entry.metadata().ok()?;
            if !meta.is_file() {
                return None;
            }
            let time = meta.modified().ok()?;
            let time_unix_secs = time.duration_since(UNIX_EPOCH).ok()?.as_secs();
            if since_unix_secs.is_some_and(|since| time_unix_secs < since) {
                return None;
            }
            Some(StabilitySnapshot {
                kind,
                time,
                time_unix_secs,
                snapshot_name,
                path,
            })
        })
        .collect();
    snapshots.sort_by(|a, b| {
        a.time
            .cmp(&b.time)
            .then_with(|| a.snapshot_name.cmp(&b.snapshot_name))
    });
    snapshots
}

/// List stability snapshots for the global [`Diagnostics`] instance.
pub fn recent_stability_snapshots(since_unix_secs: Option<u64>) -> Vec<StabilitySnapshot> {
    global().map_or_else(Vec::new, |diagnostics| {
        diagnostics.recent_stability_snapshots(since_unix_secs)
    })
}

/// Read and extract de-identified [`StabilitySummary`] values for `app_id` in
/// `dir`, optionally filtered to snapshots with `time_unix_secs >= since`.
///
/// Unreadable or corrupted `.nlog` files are skipped; results are sorted
/// chronologically (oldest first, breaking ties by `snapshot_name`).
pub fn recent_stability_summaries_in(
    dir: &Path,
    app_id: &str,
    since_unix_secs: Option<u64>,
) -> Vec<StabilitySummary> {
    recent_stability_snapshots_in(dir, app_id, since_unix_secs)
        .into_iter()
        .filter_map(|snapshot| {
            let file = read_file(&snapshot.path).ok()?;
            Some(extract_stability_summary(
                &file,
                snapshot.kind,
                snapshot.time_unix_secs,
                snapshot.snapshot_name,
            ))
        })
        .collect()
}

/// Read and extract de-identified [`StabilitySummary`] values for the global
/// [`Diagnostics`] instance.
pub fn recent_stability_summaries(since_unix_secs: Option<u64>) -> Vec<StabilitySummary> {
    global().map_or_else(Vec::new, |diagnostics| {
        diagnostics.recent_stability_summaries(since_unix_secs)
    })
}

impl Diagnostics {
    /// List stability snapshots of this app in its crash directory, sorted
    /// chronologically (oldest first).
    pub fn recent_stability_snapshots(
        &self,
        since_unix_secs: Option<u64>,
    ) -> Vec<StabilitySnapshot> {
        let Some(dir) = self.paths().crash.as_deref() else {
            return Vec::new();
        };
        recent_stability_snapshots_in(dir, &self.metadata().app_id, since_unix_secs)
    }

    /// Read and extract de-identified stability summaries of this app in its
    /// crash directory, sorted chronologically (oldest first).
    pub fn recent_stability_summaries(
        &self,
        since_unix_secs: Option<u64>,
    ) -> Vec<StabilitySummary> {
        let Some(dir) = self.paths().crash.as_deref() else {
            return Vec::new();
        };
        recent_stability_summaries_in(dir, &self.metadata().app_id, since_unix_secs)
    }
}

/// Extract a strictly de-identified [`StabilitySummary`] from a decoded `.nlog`
/// snapshot.
pub fn extract_stability_summary(
    file: &NlogFile,
    kind: StabilityKind,
    time_unix_secs: u64,
    snapshot_name: impl Into<String>,
) -> StabilitySummary {
    let app_version = sanitize_header_token(&file.header.app_version);
    let build_id = sanitize_header_token(&file.header.build_id);
    let os = sanitize_header_lower(&file.header.os);
    let arch = sanitize_header_lower(&file.header.arch);

    let mut thread = None;
    let mut panic_location = None;
    let mut exception_code = None;
    let mut stall_callback = None;
    let mut stall_duration_ms: Option<u64> = None;
    let mut stack_frames = Vec::new();
    let mut uptime_secs = None;
    let mut max_ts_ns = 0u64;
    let mut recent = VecDeque::with_capacity(MAX_RECENT_EVENTS);

    for entry in &file.entries {
        max_ts_ns = max_ts_ns.max(entry.ts_ns());
        match entry {
            Entry::Event { key, .. } => {
                if let Some(name) = file.event_name(*key) {
                    push_recent_event(&mut recent, name);
                }
            }
            Entry::Fault {
                key,
                values,
                message,
                ..
            } => {
                let name = file.event_name(*key);
                match name {
                    Some("diagnostics.panic") => {
                        if let Some(msg) = message.as_deref() {
                            if thread.is_none() {
                                thread = parse_panic_thread(msg);
                            }
                            if panic_location.is_none() {
                                panic_location = parse_panic_location(msg);
                            }
                        }
                    }
                    Some("diagnostics.native_crash") => {
                        if exception_code.is_none() {
                            if let Some(Value::U64(code)) = values.first() {
                                exception_code = Some(format!("0x{:08x}", *code as u32));
                            } else if let Some(msg) = message.as_deref() {
                                exception_code = parse_native_exception_code(msg);
                            }
                        }
                        if let Some(msg) = message.as_deref() {
                            if thread.is_none() {
                                thread = parse_native_thread(msg);
                            }
                            if stack_frames.is_empty() {
                                stack_frames = parse_stack_frames(msg);
                            }
                        }
                    }
                    Some("diagnostics.unclean_exit") => {
                        if uptime_secs.is_none()
                            && let (Some(Value::U64(start)), Some(Value::U64(last))) =
                                (values.get(2), values.get(3))
                            && *start > 0
                            && *last >= *start
                        {
                            uptime_secs = Some((*last - *start) / 1_000_000_000);
                        }
                        if exception_code.is_none()
                            && let Some(msg) = message.as_deref()
                        {
                            exception_code = parse_unclean_exception_code(msg);
                        }
                    }
                    Some("diagnostics.main_thread_stalled") => {
                        if let Some(Value::U64(ms)) = values.first() {
                            stall_duration_ms =
                                Some(stall_duration_ms.map_or(*ms, |prev| prev.max(*ms)));
                        } else if stall_duration_ms.is_none()
                            && let Some(msg) = message.as_deref()
                        {
                            stall_duration_ms = parse_stall_duration_ms(msg);
                        }
                        if let Some(msg) = message.as_deref() {
                            if stall_callback.is_none() {
                                stall_callback = parse_stall_callback(msg);
                            }
                            if stack_frames.is_empty() {
                                stack_frames = parse_stall_stack_frames(msg);
                            }
                        }
                        if kind != StabilityKind::MainThreadStalled {
                            push_recent_event(&mut recent, "diagnostics.main_thread_stalled");
                        }
                    }
                    Some("gpu.device_lost") => {
                        // Never inspect `gpu.device_lost` fault message: it comes
                        // from driver/adapter strings that may carry hardware
                        // identifiers or local details.
                        if kind != StabilityKind::GpuDeviceLost {
                            push_recent_event(&mut recent, "gpu.device_lost");
                        }
                    }
                    Some(other) => push_recent_event(&mut recent, other),
                    None => {}
                }
            }
            _ => {}
        }
    }

    if uptime_secs.is_none() && max_ts_ns > 0 {
        uptime_secs = Some(max_ts_ns / 1_000_000_000);
    }

    StabilitySummary {
        kind,
        time_unix_secs,
        snapshot_name: snapshot_name.into(),
        app_version,
        build_id,
        os,
        arch,
        thread,
        panic_location,
        exception_code,
        stall_callback,
        stall_duration_ms,
        stack_frames,
        uptime_secs,
        recent_events: recent.into_iter().collect(),
    }
}

/// Sanitize a fault message for diagnostic package exports using the exact same
/// redaction rules as [`extract_stability_summary`].
///
/// Currently preserves redacted structure for `diagnostics.panic` and
/// `diagnostics.native_crash`, returning `None` for all other fault events.
pub fn sanitize_fault_message(event_name: &str, message: &str) -> Option<String> {
    match event_name {
        "diagnostics.panic" => sanitize_panic_message(message),
        "diagnostics.native_crash" => sanitize_native_crash_message(message),
        _ => None,
    }
}

/// Redact a `diagnostics.panic` fault message so it retains only the sanitized
/// thread name and stripped source location (`file:line`), discarding all
/// panic payload free text and local filesystem prefixes.
pub fn sanitize_panic_message(message: &str) -> Option<String> {
    let thread = parse_panic_thread(message);
    let location = parse_panic_location(message);
    match (thread, location) {
        (Some(t), Some(loc)) => Some(format!("thread '{t}' panicked at {loc}")),
        (None, Some(loc)) => Some(format!("panicked at {loc}")),
        (Some(t), None) => Some(format!("thread '{t}' panicked")),
        (None, None) => None,
    }
}

/// Redact a `diagnostics.native_crash` fault message so it retains only the
/// exception code (or `SIGABRT`), sanitized thread name, and up to 16
/// `module+0xoffset` stack frames — stripping raw memory addresses, symbol
/// names, and paths.
pub fn sanitize_native_crash_message(message: &str) -> Option<String> {
    let header = if message.contains("abort() called (SIGABRT)") {
        Some("abort() called (SIGABRT)".to_owned())
    } else {
        parse_native_exception_code(message).map(|code| format!("unhandled exception {code}"))
    };
    let thread = parse_native_thread(message);
    let frames = parse_stack_frames(message);
    if header.is_none() && thread.is_none() && frames.is_empty() {
        return None;
    }
    let mut out = String::new();
    if let Some(header) = header {
        out.push_str(&header);
    }
    if let Some(thread) = thread {
        if !out.is_empty() {
            out.push('\n');
        }
        let _ = write!(out, "thread '{thread}'");
    }
    if !frames.is_empty() {
        if !out.is_empty() {
            out.push('\n');
        }
        out.push_str("stack:\n");
        for (index, frame) in frames.iter().enumerate() {
            let _ = writeln!(out, "  {index:2} {frame}");
        }
    }
    Some(out)
}

/// Strip local drive letters, home directories, and workspace prefixes from a
/// `file:line[:col]` panic location, returning `crates/.../src/...:line`,
/// `app/src/...:line`, `editor/src/...:line`, `<crate>/src/...:line`, or
/// `basename:line`.
pub fn sanitize_panic_location(raw_loc: &str) -> Option<String> {
    let normalized = raw_loc.trim().replace('\\', "/");
    if normalized.is_empty() {
        return None;
    }
    let (file_part, line_suffix) = split_line_suffix(&normalized)?;
    let rel_file = strip_path_prefix(file_part);
    format_sanitized_location(rel_file, line_suffix).or_else(|| {
        let basename = file_part.rsplit('/').next().unwrap_or(file_part);
        format_sanitized_location(basename, line_suffix)
    })
}

fn format_sanitized_location(rel_file: &str, line_suffix: &str) -> Option<String> {
    if rel_file.is_empty() || rel_file.contains("..") {
        return None;
    }
    let combined = format!("{rel_file}:{line_suffix}");
    if combined.len() > MAX_LOCATION_CHARS
        || !combined
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'/' | b':' | b'-'))
    {
        return None;
    }
    Some(combined)
}

fn push_recent_event(recent: &mut VecDeque<String>, name: &str) {
    if matches!(
        name,
        "diagnostics.panic"
            | "diagnostics.native_crash"
            | "diagnostics.unclean_exit"
            | "app.error_notice"
    ) {
        return;
    }
    if name.is_empty()
        || name.len() > 64
        || !name
            .bytes()
            .all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'_' | b'.' | b'-'))
    {
        return;
    }
    if recent.back().is_some_and(|prev| prev == name) {
        return;
    }
    if recent.len() == MAX_RECENT_EVENTS {
        recent.pop_front();
    }
    recent.push_back(name.to_owned());
}

fn sanitize_header_token(raw: &str) -> String {
    let cleaned: String = raw
        .trim()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '+' | '-'))
        .take(MAX_HEADER_CHARS)
        .collect();
    if cleaned.is_empty() {
        "unknown".into()
    } else {
        cleaned
    }
}

fn sanitize_header_lower(raw: &str) -> String {
    sanitize_header_token(raw).to_ascii_lowercase()
}

fn sanitize_thread_name(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed == "<unnamed>" || trimmed.contains(['/', '\\']) {
        return None;
    }
    let cleaned: String = trimmed
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'))
        .take(MAX_THREAD_CHARS)
        .collect();
    (!cleaned.is_empty()).then_some(cleaned)
}

fn parse_panic_thread(message: &str) -> Option<String> {
    let after = message.strip_prefix("thread '")?;
    let end = after.find('\'')?;
    sanitize_thread_name(&after[..end])
}

fn parse_panic_location(message: &str) -> Option<String> {
    let marker = " panicked at ";
    let idx = message.find(marker)?;
    let rest = &message[idx + marker.len()..];
    // `thread '...' panicked at {file}:{line}[:{col}]: {payload}` (or `:\n` / no payload).
    let first_line = rest.lines().next().unwrap_or(rest);
    let raw_loc = match first_line.split_once(": ") {
        Some((loc, _)) => loc,
        None => first_line.trim_end_matches(':'),
    };
    sanitize_panic_location(raw_loc)
}

fn split_line_suffix(path_with_line: &str) -> Option<(&str, &str)> {
    let last_colon = path_with_line.rfind(':')?;
    let tail = &path_with_line[last_colon + 1..];
    if tail.is_empty() || !tail.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let head = &path_with_line[..last_colon];
    // Handle `file.rs:line:col` vs `file.rs:line`.
    if let Some(prev_colon) = head.rfind(':') {
        let maybe_line = &head[prev_colon + 1..];
        if !maybe_line.is_empty() && maybe_line.bytes().all(|b| b.is_ascii_digit()) {
            let file = &head[..prev_colon];
            if !file.is_empty() {
                return Some((file, &path_with_line[prev_colon + 1..]));
            }
        }
    }
    Some((head, tail))
}

fn strip_path_prefix(file_part: &str) -> &str {
    // 1. Prefer repo workspace roots containing `/src/`.
    let mut best_start: Option<usize> = None;
    for root in ["/app/src/", "/editor/src/"] {
        if let Some(pos) = file_part.rfind(root) {
            let start = pos + 1;
            if best_start.is_none_or(|b| start > b) {
                best_start = Some(start);
            }
        }
    }
    if let Some(pos) = file_part.rfind("/crates/") {
        let start = pos + 1;
        if file_part[start..].contains("/src/") && best_start.is_none_or(|b| start > b) {
            best_start = Some(start);
        }
    }
    if let Some(start) = best_start {
        return &file_part[start..];
    }

    // Already relative `crates/...`, `app/...`, `editor/...`.
    for prefix in ["app/src/", "editor/src/"] {
        if file_part.starts_with(prefix) {
            return file_part;
        }
    }
    if file_part.starts_with("crates/") && file_part.contains("/src/") {
        return file_part;
    }

    // 2. Crate path such as `.../.cargo/registry/src/index/wgpu-24.0.0/src/lib.rs`:
    // keep the immediate crate directory + `/src/...` when safe (never a
    // direct user home directory like `/home/<user>/src/...` or `C:/Users/<user>/src/...`).
    if let Some(src_pos) = file_part.rfind("/src/") {
        let before_src = &file_part[..src_pos];
        if let Some(parent_start) = before_src.rfind('/').map(|i| i + 1).or(Some(0)) {
            let parent = &before_src[parent_start..];
            let grand = before_src[..parent_start].trim_end_matches('/');
            let grand_leaf = grand.rsplit('/').next().unwrap_or(grand);
            let is_home_parent =
                grand_leaf.eq_ignore_ascii_case("users") || grand_leaf.eq_ignore_ascii_case("home");
            if !is_home_parent
                && !parent.is_empty()
                && !parent.contains(':')
                && parent
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
            {
                return &file_part[parent_start..];
            }
        }
        return file_part.rsplit('/').next().unwrap_or(file_part);
    }

    // 3. Fallback: basename only so absolute paths/usernames never leak.
    file_part.rsplit('/').next().unwrap_or(file_part)
}

fn parse_native_thread(message: &str) -> Option<String> {
    for line in message.lines() {
        if let Some(rest) = line.strip_prefix("thread '")
            && let Some(end) = rest.find('\'')
        {
            return sanitize_thread_name(&rest[..end]);
        }
    }
    None
}

fn parse_native_exception_code(message: &str) -> Option<String> {
    let lower = message.to_ascii_lowercase();
    let idx = lower.find("unhandled exception 0x")?;
    let after = &lower[idx + "unhandled exception 0x".len()..];
    let hex: String = after
        .chars()
        .take_while(|c| c.is_ascii_hexdigit())
        .take(8)
        .collect();
    let val = u32::from_str_radix(&hex, 16).ok()?;
    Some(format!("0x{val:08x}"))
}

fn parse_stack_frames(message: &str) -> Vec<String> {
    let mut frames = Vec::new();
    let Some(stack_idx) = message.find("\nstack:\n") else {
        return frames;
    };
    for line in message[stack_idx + "\nstack:\n".len()..].lines() {
        if frames.len() >= MAX_STACK_FRAMES {
            break;
        }
        if let Some(frame) = sanitize_stack_frame(line) {
            frames.push(frame);
        }
    }
    frames
}

fn parse_stall_stack_frames(message: &str) -> Vec<String> {
    let mut frames = Vec::new();
    let mut in_sample = false;
    for line in message.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("sample ") {
            if !frames.is_empty() {
                break;
            }
            in_sample = trimmed.ends_with(':');
            continue;
        }
        if in_sample {
            if frames.len() >= MAX_STACK_FRAMES {
                break;
            }
            if let Some(frame) = sanitize_stack_frame(line) {
                frames.push(frame);
            }
        }
    }
    frames
}

fn sanitize_stack_frame(line: &str) -> Option<String> {
    let mut parts = line.split_whitespace();
    let idx_token = parts.next()?;
    if !idx_token.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let location_token = parts.next()?;
    // Ignore raw addresses like `0x7ff...` or path-containing frames.
    let (module, offset_hex) = location_token.split_once("+0x")?;
    if module.is_empty()
        || module.len() > MAX_MODULE_CHARS
        || !module
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
    {
        return None;
    }
    if offset_hex.is_empty()
        || offset_hex.len() > 16
        || !offset_hex.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return None;
    }
    Some(format!("{module}+0x{}", offset_hex.to_ascii_lowercase()))
}

fn parse_unclean_exception_code(message: &str) -> Option<String> {
    for prefix in ["native exception 0x", "exception_code=0x"] {
        if let Some(pos) = message.find(prefix) {
            let after = &message[pos + prefix.len()..];
            let hex: String = after
                .chars()
                .take_while(|c| c.is_ascii_hexdigit())
                .take(8)
                .collect();
            if !hex.is_empty()
                && let Ok(val) = u32::from_str_radix(&hex, 16)
            {
                return Some(format!("0x{val:08x}"));
            }
        }
    }
    None
}

fn parse_stall_callback(message: &str) -> Option<String> {
    let line = message.lines().next()?.trim();
    let rest = line.strip_prefix("event-loop thread inside ")?;
    let before_for = rest
        .find(" for ")
        .or_else(|| rest.find(';'))
        .map_or(rest, |idx| &rest[..idx]);
    let trimmed = before_for.trim();
    if trimmed.is_empty() {
        return None;
    }
    let combined = if let Some((cb, act_rest)) = trimmed.split_once(" (") {
        let cb = cb.trim();
        let act = act_rest.strip_suffix(')').unwrap_or(act_rest).trim();
        if act.is_empty() {
            cb.to_owned()
        } else {
            format!("{cb}:{act}")
        }
    } else {
        trimmed.to_owned()
    };
    let cleaned: String = combined
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | ':' | '-'))
        .take(MAX_STALL_CALLBACK_CHARS)
        .collect();
    (!cleaned.is_empty()).then_some(cleaned)
}

fn parse_stall_duration_ms(message: &str) -> Option<u64> {
    let line = message.lines().next()?;
    let idx = line.find(" for ")?;
    let after = &line[idx + " for ".len()..];
    let secs_str = after.split('s').next()?;
    if secs_str.is_empty() || !secs_str.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
        return None;
    }
    let secs: f64 = secs_str.parse().ok()?;
    (secs.is_finite() && secs >= 0.0).then(|| (secs * 1000.0).round() as u64)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::Duration;

    use crate::nlog::{ChunkWriter, EventSchema, SessionHeader, encode_header};
    use crate::{Domain, EventDescriptor, FieldDescriptor, SchemaKey, Severity};

    use super::*;

    static NEXT_TEST_DIR: AtomicU64 = AtomicU64::new(1);

    fn temp_dir(name: &str) -> PathBuf {
        let seq = NEXT_TEST_DIR.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "nana-diag-summary-{name}-{}-{seq}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    fn test_file(reason: &str) -> NlogFile {
        NlogFile {
            header: SessionHeader {
                schema_version: 1,
                session_id: 1,
                reason: reason.into(),
                app_id: "dev.sena-nana.nanalive".into(),
                app_name: "nanalive".into(),
                app_version: "0.9.0".into(),
                build_id: "abc1234".into(),
                framework_version: "0.1.0".into(),
                os: "Windows".into(),
                arch: "x86_64".into(),
                pid: 42,
                wall_start_unix_ns: 1_700_000_000_000_000_000,
                monotonic_start_ns: 0,
                extra: Vec::new(),
            },
            event_schemas: BTreeMap::new(),
            metric_schemas: BTreeMap::new(),
            threads: BTreeMap::new(),
            entries: Vec::new(),
            truncated: false,
            unknown_chunks: 0,
        }
    }

    fn register_event(file: &mut NlogFile, domain: Domain, id: u32, name: &str) -> SchemaKey {
        let key = SchemaKey { domain, id };
        file.event_schemas.insert(
            key,
            EventSchema {
                key,
                name: name.into(),
                severity: Severity::Info,
                fields: Vec::new(),
            },
        );
        key
    }

    fn write_minimal_snapshot(path: &Path, reason: &str, event_name: &str) {
        let meta =
            crate::SessionMetadata::new("dev.nana.test", "Test", "1.2.3").build_id("deadbeef");
        let mut bytes = encode_header(&meta, reason);
        let mut writer = ChunkWriter::default();
        let desc: &'static EventDescriptor = Box::leak(Box::new(EventDescriptor::new(
            Domain(0x0100),
            1,
            Box::leak(event_name.to_owned().into_boxed_str()),
            Severity::Info,
            &[] as &[FieldDescriptor],
        )));
        writer.event_schema(&mut bytes, desc);
        fs::write(path, bytes).expect("write nlog");
    }

    #[test]
    fn panic_summary_strips_paths_and_ignores_payload_text() {
        let mut file = test_file("snapshot:panic");
        let panic_key = register_event(&mut file, Domain::DIAGNOSTICS, 1, "diagnostics.panic");
        file.entries.push(Entry::Fault {
            ts_ns: 45_000_000_000,
            key: panic_key,
            thread: 0,
            values: Vec::new(),
            message: Some(
                r"thread 'nanalive-main' panicked at C:\Users\alice\repo\app\src\host\mod.rs:412: called `Option::unwrap()` on Alice's secret line".into(),
            ),
        });

        let summary = extract_stability_summary(
            &file,
            StabilityKind::Panic,
            1_700_000_045,
            "dev.sena-nana.nanalive-20260922T010203Z-42-panic",
        );
        assert_eq!(summary.kind, StabilityKind::Panic);
        assert_eq!(summary.time_unix_secs, 1_700_000_045);
        assert_eq!(
            summary.snapshot_name,
            "dev.sena-nana.nanalive-20260922T010203Z-42-panic"
        );
        assert_eq!(summary.app_version, "0.9.0");
        assert_eq!(summary.build_id, "abc1234");
        assert_eq!(summary.os, "windows");
        assert_eq!(summary.arch, "x86_64");
        assert_eq!(summary.thread.as_deref(), Some("nanalive-main"));
        assert_eq!(
            summary.panic_location.as_deref(),
            Some("app/src/host/mod.rs:412")
        );
        assert_eq!(summary.uptime_secs, Some(45));
        assert!(summary.recent_events.is_empty());

        // Multiline panic payload and missing location must never leak payload.
        let sanitized = sanitize_panic_message(
            "thread 'worker' panicked at /home/alice/work/crates/nanalive-app/src/lib.rs:88:5:\nsecret payload: with colons",
        );
        assert_eq!(
            sanitized.as_deref(),
            Some("thread 'worker' panicked at crates/nanalive-app/src/lib.rs:88:5")
        );
        assert_eq!(
            sanitize_panic_message("thread 'worker' panicked at : secret payload").as_deref(),
            Some("thread 'worker' panicked")
        );
        assert_eq!(
            sanitize_panic_message("thread '<unnamed>' panicked at not_a_loc: secret"),
            None
        );
    }

    #[test]
    fn panic_location_strips_windows_unix_and_cargo_registry_paths() {
        assert_eq!(
            sanitize_panic_location(r"C:\Users\alice\repo\crates\nana-ui-runtime\src\world.rs:412")
                .as_deref(),
            Some("crates/nana-ui-runtime/src/world.rs:412")
        );
        assert_eq!(
            sanitize_panic_location(
                "/home/alice/dev/NanaLive/crates/nanalive-app/src/live2d/mod.rs:88:5"
            )
            .as_deref(),
            Some("crates/nanalive-app/src/live2d/mod.rs:88:5")
        );
        assert_eq!(
            sanitize_panic_location(r"D:\work\editor\src\panel.rs:25").as_deref(),
            Some("editor/src/panel.rs:25")
        );
        assert_eq!(
            sanitize_panic_location(
                r"C:\Users\alice\.cargo\registry\src\index.crates.io-1\wgpu-24.0.0\src\lib.rs:99:13"
            )
            .as_deref(),
            Some("wgpu-24.0.0/src/lib.rs:99:13")
        );
        assert_eq!(
            sanitize_panic_location(
                "/home/alice/.cargo/registry/src/index.crates.io-6f17/tokio-1.40.0/src/task.rs:17"
            )
            .as_deref(),
            Some("tokio-1.40.0/src/task.rs:17")
        );
        assert_eq!(
            sanitize_panic_location(r"D:\private\secret_workspace\foo.rs:12").as_deref(),
            Some("foo.rs:12")
        );
        assert_eq!(
            sanitize_panic_location("/home/alice/src/secret_mod.rs:12").as_deref(),
            Some("secret_mod.rs:12")
        );
        assert_eq!(
            sanitize_panic_location(r"C:\Users\alice\src\secret_mod.rs:12").as_deref(),
            Some("secret_mod.rs:12")
        );
    }

    #[test]
    fn native_crash_keeps_only_module_offsets_and_exception_code() {
        let mut file = test_file("snapshot:native-crash");
        let native_key = register_event(
            &mut file,
            Domain::DIAGNOSTICS,
            5,
            "diagnostics.native_crash",
        );
        let mut stack_lines = String::new();
        for i in 0..20 {
            let _ = writeln!(stack_lines, "  {i:2} mod{i}.dll+0x{i:x} sym_{i}+0x10");
        }
        let msg = format!(
            "unhandled exception 0xC0000005 (access violation) at 0x7ff612345678, reading 0x0\n\
             thread 'render-worker' (999)\n\
             stack:\n\
               0 C:\\Users\\alice\\nanalive.exe+0x1111 secret_sym+0x1\n\
               1 0x7ff699990000\n\
             {stack_lines}"
        );
        file.entries.push(Entry::Fault {
            ts_ns: 120_000_000_000,
            key: native_key,
            thread: 0,
            values: vec![
                Value::U64(0xC000_0005),
                Value::U64(0x7ff6_1234_5678),
                Value::U64(999),
            ],
            message: Some(msg.clone()),
        });

        let summary =
            extract_stability_summary(&file, StabilityKind::NativeCrash, 1_700_000_120, "snap");
        assert_eq!(summary.exception_code.as_deref(), Some("0xc0000005"));
        assert_eq!(summary.thread.as_deref(), Some("render-worker"));
        assert_eq!(summary.stack_frames.len(), 16);
        assert_eq!(summary.stack_frames[0], "mod0.dll+0x0");
        assert_eq!(summary.stack_frames[15], "mod15.dll+0xf");
        assert_eq!(summary.uptime_secs, Some(120));

        let sanitized = sanitize_fault_message("diagnostics.native_crash", &msg)
            .expect("sanitized native crash");
        assert!(!sanitized.contains("0x7ff612345678"));
        assert!(!sanitized.contains("0x7ff699990000"));
        assert!(!sanitized.contains("alice"));
        assert!(!sanitized.contains("sym_0"));
        assert!(sanitized.contains("unhandled exception 0xc0000005"));
        assert!(sanitized.contains("thread 'render-worker'"));
        assert!(sanitized.contains("mod0.dll+0x0"));
    }

    #[test]
    fn unclean_exit_computes_uptime_and_exception_breadcrumb() {
        let mut file = test_file("snapshot:unclean-exit");
        let unclean_key = register_event(
            &mut file,
            Domain::DIAGNOSTICS,
            4,
            "diagnostics.unclean_exit",
        );
        file.entries.push(Entry::Fault {
            ts_ns: 1_000_000_000,
            key: unclean_key,
            thread: 0,
            values: vec![
                Value::U64(77),
                Value::U64(888),
                Value::U64(10_000_000_000),
                Value::U64(375_000_000_000),
            ],
            message: Some(
                "previous session 004d (version 0.9.0, pid 888) started 2027-01-02T00:00:10Z, \
                 last alive 2027-01-02T00:06:15Z, did not shut down; \
                 native exception 0xc00000fd at 0x1234; crash snapshot foo.nlog"
                    .into(),
            ),
        });

        let summary =
            extract_stability_summary(&file, StabilityKind::UncleanExit, 1_700_000_500, "snap");
        assert_eq!(summary.kind, StabilityKind::UncleanExit);
        assert_eq!(summary.uptime_secs, Some(365));
        assert_eq!(summary.exception_code.as_deref(), Some("0xc00000fd"));
        assert!(summary.recent_events.is_empty());
    }

    #[test]
    fn main_thread_stalled_extracts_callback_duration_and_sanitized_frames() {
        let mut file = test_file("snapshot:stall");
        let stall_key = register_event(
            &mut file,
            Domain::DIAGNOSTICS,
            2,
            "diagnostics.main_thread_stalled",
        );
        let ev_load = register_event(&mut file, Domain(0x0100), 1, "live2d.model_loaded");
        file.entries.push(Entry::Event {
            ts_ns: 10_000_000_000,
            key: ev_load,
            thread: 0,
            values: Vec::new(),
        });
        file.entries.push(Entry::Fault {
            ts_ns: 25_000_000_000,
            key: stall_key,
            thread: 1,
            values: vec![Value::U64(5420), Value::U64(1), Value::U64(985)],
            message: Some(
                "event-loop thread inside window_event (Resized) for 5.4s, using 98.5% of one core\n\
                 sample 1:\n\
                   0 nanalive.exe+0x22ab00 nanalive::stage::render+0x12\n\
                   1 0x7ff700001234\n\
                   2 ntdll.dll+0x4a10 NtWaitForSingleObject+0x14\n\
                 sample 2: same as sample 1\n"
                    .into(),
            ),
        });

        let summary = extract_stability_summary(
            &file,
            StabilityKind::MainThreadStalled,
            1_700_000_600,
            "snap-stall",
        );
        assert_eq!(summary.kind, StabilityKind::MainThreadStalled);
        assert_eq!(
            summary.stall_callback.as_deref(),
            Some("window_event:Resized")
        );
        assert_eq!(summary.stall_duration_ms, Some(5420));
        assert_eq!(
            summary.stack_frames,
            vec!["nanalive.exe+0x22ab00", "ntdll.dll+0x4a10"]
        );
        assert_eq!(summary.uptime_secs, Some(25));
        assert_eq!(summary.recent_events, vec!["live2d.model_loaded"]);
    }

    #[test]
    fn gpu_device_lost_never_leaks_driver_message() {
        let mut file = test_file("snapshot:device-lost");
        let ev_render = register_event(&mut file, Domain(0x0100), 2, "render.pipeline_ready");
        let lost_key = register_event(&mut file, Domain::GPU, 2, "gpu.device_lost");
        file.entries.push(Entry::Event {
            ts_ns: 61_000_000_000,
            key: ev_render,
            thread: 0,
            values: Vec::new(),
        });
        file.entries.push(Entry::Fault {
            ts_ns: 65_000_000_000,
            key: lost_key,
            thread: 0,
            values: vec![Value::U64(1)],
            message: Some(
                "Destroyed: NVIDIA GeForce RTX 4090 C:\\Users\\alice\\shader.wgsl".into(),
            ),
        });

        let summary = extract_stability_summary(
            &file,
            StabilityKind::GpuDeviceLost,
            1_700_000_700,
            "snap-device-lost",
        );
        assert_eq!(summary.kind, StabilityKind::GpuDeviceLost);
        assert_eq!(summary.uptime_secs, Some(65));
        assert_eq!(summary.recent_events, vec!["render.pipeline_ready"]);
        assert_eq!(summary.panic_location, None);
        assert_eq!(summary.exception_code, None);
        assert!(summary.stack_frames.is_empty());
    }

    #[test]
    fn recent_events_collapse_consecutive_duplicates_and_keep_last_twelve() {
        let mut file = test_file("snapshot:panic");
        let ev_a = register_event(&mut file, Domain(0x0100), 1, "app.settings_loaded");
        let ev_notice = register_event(&mut file, Domain(0x0100), 3, "app.error_notice");
        let ev_panic = register_event(&mut file, Domain::DIAGNOSTICS, 1, "diagnostics.panic");
        let ev_bad = register_event(&mut file, Domain(0x0100), 4, "bad/event name!");
        let ev_b = register_event(&mut file, Domain(0x0102), 1, "output.spout_failed");
        let mut keys = Vec::new();
        for i in 0..15u32 {
            let name = format!("speech.step_{i:02}");
            keys.push(register_event(&mut file, Domain(0x0111), 10 + i, &name));
        }

        file.entries.push(Entry::Event {
            ts_ns: 100,
            key: ev_a,
            thread: 0,
            values: Vec::new(),
        });
        file.entries.push(Entry::Event {
            ts_ns: 150,
            key: ev_panic,
            thread: 0,
            values: Vec::new(),
        });
        file.entries.push(Entry::Event {
            ts_ns: 175,
            key: ev_bad,
            thread: 0,
            values: Vec::new(),
        });
        file.entries.push(Entry::Fault {
            ts_ns: 200,
            key: ev_notice,
            thread: 0,
            values: Vec::new(),
            message: Some("sensitive".into()),
        });
        file.entries.push(Entry::Fault {
            ts_ns: 300,
            key: ev_b,
            thread: 0,
            values: Vec::new(),
            message: None,
        });
        file.entries.push(Entry::Fault {
            ts_ns: 400,
            key: ev_b,
            thread: 0,
            values: Vec::new(),
            message: None,
        });
        for (i, key) in keys.into_iter().enumerate() {
            file.entries.push(Entry::Event {
                ts_ns: 500 + i as u64,
                key,
                thread: 0,
                values: Vec::new(),
            });
        }

        let summary = extract_stability_summary(&file, StabilityKind::Panic, 100, "snap");
        assert_eq!(summary.recent_events.len(), 12);
        assert_eq!(summary.recent_events[0], "speech.step_03");
        assert_eq!(summary.recent_events[11], "speech.step_14");
        assert!(
            !summary
                .recent_events
                .iter()
                .any(|e| e == "app.error_notice")
        );
        assert!(
            !summary
                .recent_events
                .iter()
                .any(|e| e == "diagnostics.panic")
        );
        assert!(!summary.recent_events.iter().any(|e| e == "bad/event name!"));
    }

    #[test]
    fn recent_stability_snapshots_and_summaries_filter_by_kind_app_and_watermark() {
        let dir = temp_dir("watermark");
        let base_time = SystemTime::now() - Duration::from_secs(300);
        let t1 = base_time;
        let t2 = base_time + Duration::from_secs(100);
        let t3 = base_time + Duration::from_secs(200);
        let t2_secs = t2.duration_since(UNIX_EPOCH).unwrap().as_secs();

        let p_old = dir.join("dev.nana.test-20260922T010203Z-10-panic.nlog");
        let p_stall = dir.join("dev.nana.test-20260922T010303Z-11-stall.nlog");
        let p_devlost = dir.join("dev.nana.test-20260922T010403Z-12-device-lost-2.nlog");
        let p_export = dir.join("dev.nana.test-20260922T010403Z-12-export.nlog");
        let p_other_app = dir.join("dev.nana.test-beta-20260922T010403Z-12-panic.nlog");

        for (p, reason, time) in [
            (&p_old, "snapshot:panic", t1),
            (&p_stall, "snapshot:stall", t2),
            (&p_devlost, "snapshot:device-lost", t3),
            (&p_export, "snapshot:export", t3),
            (&p_other_app, "snapshot:panic", t3),
        ] {
            write_minimal_snapshot(p, reason, "app.boot");
            let file = fs::OpenOptions::new().write(true).open(p).unwrap();
            file.set_modified(time).unwrap();
        }

        let all = recent_stability_snapshots_in(&dir, "dev.nana.test", None);
        assert_eq!(all.len(), 3);
        assert_eq!(all[0].kind, StabilityKind::Panic);
        assert_eq!(all[1].kind, StabilityKind::MainThreadStalled);
        assert_eq!(all[2].kind, StabilityKind::GpuDeviceLost);
        assert_eq!(
            all[2].snapshot_name,
            "dev.nana.test-20260922T010403Z-12-device-lost-2"
        );

        let since_t2 = recent_stability_summaries_in(&dir, "dev.nana.test", Some(t2_secs));
        assert_eq!(since_t2.len(), 2);
        assert_eq!(since_t2[0].kind, StabilityKind::MainThreadStalled);
        assert_eq!(since_t2[1].kind, StabilityKind::GpuDeviceLost);
        assert_eq!(since_t2[0].app_version, "1.2.3");
        assert_eq!(since_t2[0].build_id, "deadbeef");

        // `last_crash_in` still sees only the panic snapshot, not stall/device-lost.
        let last = crate::last_crash_in(&dir, "dev.nana.test").expect("last crash");
        assert_eq!(last.kind, CrashKind::Panic);
        assert_eq!(last.path, p_old);

        let _ = fs::remove_dir_all(dir);
    }
}
