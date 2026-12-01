//! One-level folder listing and the shared sort, cap, and text layout.
//!
//! Folders are not walked recursively. A symlink or junction is one row in
//! the parent; it is not opened. `.` and `..` are left out. Zip bytes are
//! turned into the same rows by [`crate::zip_cd`], which reads only the
//! central directory.
//!
//! # Sort
//!
//! Directories come first, then files. Each group is ordered by Unicode
//! lowercase (`char::to_lowercase`), one scalar at a time. That is not the
//! Windows locale and not a numeric "natural" sort. The sort is stable, so
//! two names that fold to the same lowercase keep the order they were read.
//! Directory iteration order itself is not stable across machines; the stable
//! rule is what makes `A` and `a` deterministic given that read order.
//!
//! A real directory is `is_dir && !is_symlink`. On Windows, Rust reports
//! junctions as symlinks (`FileType::is_symlink`), so `is_dir` is false and
//! a junction sorts with files. It is still not opened.
//!
//! # Caps
//!
//! At most [`LIST_SHOW_CAP`] rows are shown. The walk keeps at most
//! [`LIST_SCAN_CAP`] names (each at most [`LIST_NAME_MAX`] bytes) so `+N more`
//! can be exact up to that point, then stops. The clock is checked before
//! each entry; past [`LIST_TIME_BUDGET`] the walk stops and the text says
//! `Listing timed out`. Declared zip sizes are numbers, never allocations.
//!
//! # Dates and sizes
//!
//! File sizes use [`crate::preview::format_compact_size`]. Directories, and
//! any row whose size is unknown, show an em dash (`—`). Dates are
//! `YYYY-MM-DD HH:MM`. Folder times are the local civil time. Zip times are
//! the DOS timestamp stored in the central directory, with no extra zone
//! conversion. Unknown times show the same em dash.
//!
//! # Text
//!
//! One row per entry, CRLF separated, plus a count line, optional notes, and
//! `+N more`. Names are sanitized (control characters become U+FFFD) so a
//! name cannot forge an extra row. The row is clipped to fixed character
//! columns so a long name cannot push the size and date off the line.

use std::cell::Cell;
use std::cmp::Ordering;
use std::fs::{self, DirEntry, FileType, ReadDir};
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::preview::{format_compact_size, format_grouped, CancelToken, Generation};
use crate::zip_cd::{self, WalkControl, ZipEnd, ZipEntry, ZipFail, ZipLimits};

/// Rows placed in the preview. Further names are `+N more`.
pub const LIST_SHOW_CAP: usize = 1_000;
/// Names examined (not file bodies) so the remainder can be exact up to here.
pub const LIST_SCAN_CAP: usize = 10_000;
/// Stop starting new entries after this long. Checked with [`Clock`].
pub const LIST_TIME_BUDGET: Duration = Duration::from_secs(1);
/// Stored name length. Longer names are cut on a char boundary and marked.
pub const LIST_NAME_MAX: usize = 512;
/// Largest slice asked of the zip reader before cancel and the clock are polled again.
const LIST_READ_CHUNK: usize = 64 * 1024;
/// Character columns for the name. Not display width.
pub const LIST_NAME_COLUMNS: usize = 40;
/// Character columns for the size.
pub const LIST_SIZE_COLUMNS: usize = 12;
/// Character columns for `YYYY-MM-DD HH:MM`.
pub const LIST_DATE_COLUMNS: usize = 16;
/// Shown for a directory size and for an unknown size or time.
pub const SIZE_UNKNOWN: &str = "\u{2014}";

/// Local or DOS civil time. Seconds are not shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CivilTime {
    pub year: i32,
    pub month: u8,
    pub day: u8,
    pub hour: u8,
    pub minute: u8,
}

/// `YYYY-MM-DD HH:MM`.
pub fn format_civil(time: CivilTime) -> String {
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}",
        time.year, time.month, time.day, time.hour, time.minute
    )
}

/// UTC civil time from seconds since the Unix epoch.
pub fn civil_from_unix(secs: i64) -> Option<CivilTime> {
    if secs < 0 {
        return None;
    }
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400) as u32;
    let (year, month, day) = civil_from_days(days)?;
    Some(CivilTime {
        year,
        month,
        day,
        hour: (rem / 3_600) as u8,
        minute: ((rem % 3_600) / 60) as u8,
    })
}

/// DOS date and time from a zip central-directory header.
///
/// The fields are already a civil clock. Invalid month, day, or hour is
/// `None` (the row shows `—`) rather than a clamped guess.
pub fn civil_from_dos(date: u16, time: u16) -> Option<CivilTime> {
    let day = (date & 0x1F) as u8;
    let month = ((date >> 5) & 0x0F) as u8;
    let year = i32::from((date >> 9) & 0x7F) + 1980;
    let minute = ((time >> 5) & 0x3F) as u8;
    let hour = ((time >> 11) & 0x1F) as u8;
    if !(1..=12).contains(&month) || hour > 23 || minute > 59 {
        return None;
    }
    if day == 0 || day > days_in_month(year, month) {
        return None;
    }
    Some(CivilTime {
        year,
        month,
        day,
        hour,
        minute,
    })
}

fn days_in_month(year: i32, month: u8) -> u8 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if is_leap(year) => 29,
        2 => 28,
        _ => 0,
    }
}

fn is_leap(year: i32) -> bool {
    let year = year as i64;
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

/// Howard Hinnant's `civil_from_days`. `days` is the Unix day count.
fn civil_from_days(days: i64) -> Option<(i32, u8, u8)> {
    let z = days.checked_add(719_468)?;
    let era = if z >= 0 { z } else { z.checked_sub(146_096)? } / 146_097;
    let doe = u64::try_from(z.checked_sub(era.checked_mul(146_097)?)?).ok()?;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = i64::try_from(yoe).ok()? + era.checked_mul(400)?;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if month <= 2 { y + 1 } else { y };
    let year = i32::try_from(year).ok()?;
    let month = u8::try_from(month).ok()?;
    let day = u8::try_from(day).ok()?;
    Some((year, month, day))
}

/// Local civil time for a folder entry. `None` before the Unix epoch.
pub fn system_time_to_civil(st: SystemTime) -> Option<CivilTime> {
    #[cfg(windows)]
    {
        civil_local_windows(st)
    }
    #[cfg(all(unix, not(windows)))]
    {
        let secs = unix_secs(st)?;
        civil_local_unix(secs)
    }
    #[cfg(not(any(unix, windows)))]
    {
        civil_from_unix(unix_secs(st)?)
    }
}

#[cfg(not(windows))]
fn unix_secs(st: SystemTime) -> Option<i64> {
    i64::try_from(st.duration_since(UNIX_EPOCH).ok()?.as_secs()).ok()
}

#[cfg(all(unix, not(windows)))]
fn civil_local_unix(secs: i64) -> Option<CivilTime> {
    // glibc and musl `struct tm` on the Linux hosts this is tested on.
    // `localtime_r` writes the whole struct; the extra fields stay unread.
    #[repr(C)]
    #[allow(dead_code)]
    struct LibcTm {
        tm_sec: i32,
        tm_min: i32,
        tm_hour: i32,
        tm_mday: i32,
        tm_mon: i32,
        tm_year: i32,
        tm_wday: i32,
        tm_yday: i32,
        tm_isdst: i32,
        tm_gmtoff: i64,
        tm_zone: *const i8,
    }
    extern "C" {
        fn localtime_r(timep: *const i64, result: *mut LibcTm) -> *mut LibcTm;
    }
    let mut tm = std::mem::MaybeUninit::<LibcTm>::zeroed();
    // SAFETY: `localtime_r` writes one `LibcTm` to `result` and does not keep
    // the pointer. It is thread-safe. `secs` is a Unix timestamp.
    let rc = unsafe { localtime_r(&secs, tm.as_mut_ptr()) };
    if rc.is_null() {
        return None;
    }
    let tm = unsafe { tm.assume_init() };
    if tm.tm_mon < 0 || tm.tm_mday <= 0 || tm.tm_hour < 0 || tm.tm_min < 0 {
        return None;
    }
    Some(CivilTime {
        year: tm.tm_year.saturating_add(1900),
        month: u8::try_from(tm.tm_mon).ok()?.saturating_add(1),
        day: u8::try_from(tm.tm_mday).ok()?,
        hour: u8::try_from(tm.tm_hour).ok()?,
        minute: u8::try_from(tm.tm_min).ok()?,
    })
}

#[cfg(windows)]
fn civil_local_windows(st: SystemTime) -> Option<CivilTime> {
    use windows::Win32::Foundation::{FILETIME, SYSTEMTIME};
    use windows::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime};

    const HUNDRED_NS_TO_UNIX: u128 = 116_444_736_000_000_000;
    let since_unix = st.duration_since(UNIX_EPOCH).ok()?;
    let ticks = since_unix.as_nanos() / 100 + HUNDRED_NS_TO_UNIX;
    let ticks = u64::try_from(ticks).ok()?;
    let file_time = FILETIME {
        dwLowDateTime: u32::try_from(ticks & 0xFFFF_FFFF).unwrap_or(0),
        dwHighDateTime: u32::try_from(ticks >> 32).unwrap_or(0),
    };
    let mut utc = SYSTEMTIME::default();
    let mut local = SYSTEMTIME::default();
    // SAFETY: both SYSTEMTIME values are live out-params. A null time-zone
    // converts UTC to the system local zone. No file bytes are read.
    unsafe {
        FileTimeToSystemTime(&file_time, &mut utc).ok()?;
        SystemTimeToTzSpecificLocalTime(None, &utc, &mut local).ok()?;
    }
    if local.wMonth == 0 || local.wDay == 0 {
        return None;
    }
    Some(CivilTime {
        year: i32::from(local.wYear),
        month: u8::try_from(local.wMonth).ok()?,
        day: u8::try_from(local.wDay).ok()?,
        hour: u8::try_from(local.wHour).ok()?,
        minute: u8::try_from(local.wMinute).ok()?,
    })
}

/// Elapsed time for the listing budget. Production uses [`ElapsedClock`].
/// Tests use [`ManualClock`] so the cap does not depend on the machine.
pub trait Clock {
    fn elapsed(&self) -> Duration;
}

/// Wall clock from the moment the walk starts.
pub struct ElapsedClock {
    start: Instant,
}

impl ElapsedClock {
    pub fn start() -> Self {
        Self {
            start: Instant::now(),
        }
    }
}

impl Clock for ElapsedClock {
    fn elapsed(&self) -> Duration {
        self.start.elapsed()
    }
}

/// Clock whose reading the test sets. `elapsed` does not advance by itself.
#[derive(Debug)]
pub struct ManualClock {
    elapsed: Cell<Duration>,
}

impl ManualClock {
    pub fn new(elapsed: Duration) -> Self {
        Self {
            elapsed: Cell::new(elapsed),
        }
    }

    pub fn set(&self, elapsed: Duration) {
        self.elapsed.set(elapsed);
    }
}

impl Clock for ManualClock {
    fn elapsed(&self) -> Duration {
        self.elapsed.get()
    }
}

/// What the preview is listing. The header word comes from this.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListKind {
    Folder,
    Zip,
}

impl ListKind {
    pub fn header_label(self) -> &'static str {
        match self {
            ListKind::Folder => "Folder",
            ListKind::Zip => "ZIP",
        }
    }
}

/// Caps for one walk. Values above the constants are clamped down.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ListLimits {
    pub show_cap: usize,
    pub scan_cap: usize,
    pub time_budget: Duration,
    pub name_max_bytes: usize,
    pub zip: ZipLimits,
}

impl Default for ListLimits {
    fn default() -> Self {
        Self {
            show_cap: LIST_SHOW_CAP,
            scan_cap: LIST_SCAN_CAP,
            time_budget: LIST_TIME_BUDGET,
            name_max_bytes: LIST_NAME_MAX,
            zip: ZipLimits::default(),
        }
    }
}

impl ListLimits {
    fn clamped(self) -> Self {
        let scan_cap = self.scan_cap.clamp(1, LIST_SCAN_CAP);
        let show_cap = self.show_cap.clamp(1, LIST_SHOW_CAP.min(scan_cap));
        let time_budget = if self.time_budget > LIST_TIME_BUDGET {
            LIST_TIME_BUDGET
        } else {
            self.time_budget
        };
        Self {
            show_cap,
            scan_cap,
            time_budget,
            name_max_bytes: self.name_max_bytes.clamp(1, LIST_NAME_MAX),
            zip: self.zip.clamped(),
        }
    }
}

/// One row before sorting.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WalkItem {
    pub name: String,
    pub is_dir: bool,
    pub size: Option<u64>,
    pub modified: Option<CivilTime>,
}

/// How many entries exist, when the walk knows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListTotal {
    Exact(u64),
    /// The walk stopped. At least this many names were seen.
    AtLeast(u64),
}

/// Remainder after the shown rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum More {
    None,
    /// The walk finished. This many names were not shown.
    Exact(u64),
    /// The walk stopped. At least this many further names were seen.
    AtLeast(u64),
    /// The walk stopped before it could count a remainder.
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListingNote {
    TimedOut,
    Damaged,
}

/// Sorted, capped listing ready to format.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListOutcome {
    pub kind: ListKind,
    pub shown: Vec<WalkItem>,
    pub total: ListTotal,
    pub timed_out: bool,
    pub more: More,
    pub notes: Vec<ListingNote>,
}

/// Header fields for the existing details line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListingHeader {
    pub kind_label: &'static str,
    pub count_label: String,
    pub timed_out: bool,
}

/// `12 items · Folder` or `1,000+ items · ZIP · timed out`.
pub fn format_listing_details(header: &ListingHeader) -> String {
    let mut details = format!("{} · {}", header.count_label, header.kind_label);
    if header.timed_out {
        details.push_str(" · timed out");
    }
    details
}

pub fn listing_header(outcome: &ListOutcome) -> ListingHeader {
    ListingHeader {
        kind_label: outcome.kind.header_label(),
        count_label: format_list_count(outcome.total),
        timed_out: outcome.timed_out,
    }
}

pub fn format_list_count(total: ListTotal) -> String {
    match total {
        ListTotal::Exact(n) => format_item_count(n),
        ListTotal::AtLeast(n) => format!("{}+ items", format_grouped(n)),
    }
}

fn format_item_count(n: u64) -> String {
    let grouped = format_grouped(n);
    if n == 1 {
        format!("{grouped} item")
    } else {
        format!("{grouped} items")
    }
}

pub fn format_more(more: More) -> Option<String> {
    match more {
        More::None => None,
        More::Exact(0) => None,
        More::Exact(n) => Some(format!("+{} more", format_grouped(n))),
        More::AtLeast(n) => Some(format!("+{}+ more", format_grouped(n))),
        More::Unknown => Some("+ more".to_string()),
    }
}

fn note_line(note: ListingNote) -> &'static str {
    match note {
        ListingNote::TimedOut => "Listing timed out",
        ListingNote::Damaged => "This list may be incomplete — the archive looks damaged.",
    }
}

/// CRLF body for the text preview. The first line is the same count the header uses.
pub fn format_listing_text(outcome: &ListOutcome) -> String {
    let mut lines = Vec::with_capacity(outcome.shown.len().saturating_add(4));
    lines.push(format_list_count(outcome.total));
    for note in &outcome.notes {
        lines.push(note_line(*note).to_string());
    }
    for entry in &outcome.shown {
        lines.push(format_entry_line(entry));
    }
    if let Some(more) = format_more(outcome.more) {
        lines.push(more);
    }
    lines.join("\r\n")
}

pub fn format_entry_line(entry: &WalkItem) -> String {
    let name = clip_columns(&sanitize_controls(&entry.name), LIST_NAME_COLUMNS);
    let size = if entry.is_dir {
        SIZE_UNKNOWN.to_string()
    } else {
        match entry.size {
            Some(bytes) => format_compact_size(bytes),
            None => SIZE_UNKNOWN.to_string(),
        }
    };
    let date = entry
        .modified
        .map(format_civil)
        .unwrap_or_else(|| SIZE_UNKNOWN.to_string());
    format!("{name:<LIST_NAME_COLUMNS$}  {size:>LIST_SIZE_COLUMNS$}  {date:<LIST_DATE_COLUMNS$}")
}

/// True when this entry is a directory to *label* as a folder.
///
/// A symlink or junction is never a folder here, even if the caller also
/// reports `is_dir`. The walker does not open it either way.
pub fn classify_directory(is_dir: bool, is_symlink: bool) -> bool {
    is_dir && !is_symlink
}

fn is_real_directory(ft: &FileType) -> bool {
    classify_directory(ft.is_dir(), ft.is_symlink())
}

/// `.` and `..` are not rows. `read_dir` already skips them; this is the
/// same rule if a source yields them.
pub fn is_dot_entry(name: &std::ffi::OsStr) -> bool {
    name == "." || name == ".."
}

/// Control characters become U+FFFD. An empty name becomes `(no name)`.
/// The stored form is at most `max_bytes` UTF-8 bytes.
pub fn sanitize_entry_name(name: &str, max_bytes: usize) -> String {
    let cleaned = sanitize_controls(name);
    let cleaned = if cleaned.is_empty() {
        "(no name)".to_string()
    } else {
        cleaned
    };
    clip_utf8_bytes(&cleaned, max_bytes.max(1))
}

fn sanitize_controls(name: &str) -> String {
    name.chars()
        .map(|ch| if ch.is_control() { '\u{FFFD}' } else { ch })
        .collect()
}

fn clip_utf8_bytes(s: &str, max_bytes: usize) -> String {
    if s.len() <= max_bytes {
        return s.to_string();
    }
    let ellipsis = '\u{2026}';
    let budget = max_bytes.saturating_sub(ellipsis.len_utf8());
    let mut end = budget.min(s.len());
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    let mut out = s[..end].to_string();
    if out.len() + ellipsis.len_utf8() <= max_bytes {
        out.push(ellipsis);
    }
    out
}

fn clip_columns(name: &str, cols: usize) -> String {
    if cols == 0 {
        return String::new();
    }
    let mut chars = name.chars();
    let mut out = String::new();
    for _ in 0..cols.saturating_sub(1) {
        match chars.next() {
            Some(ch) => out.push(ch),
            None => return name.to_string(),
        }
    }
    match chars.next() {
        None => name.to_string(),
        Some(ch) => {
            if chars.next().is_none() && out.chars().count() + 1 == cols {
                out.push(ch);
                out
            } else {
                out.push('\u{2026}');
                out
            }
        }
    }
}

fn cmp_ignore_case(a: &str, b: &str) -> Ordering {
    let mut ac = a.chars().flat_map(|ch| ch.to_lowercase());
    let mut bc = b.chars().flat_map(|ch| ch.to_lowercase());
    loop {
        match (ac.next(), bc.next()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(x), Some(y)) => {
                let ord = x.cmp(&y);
                if ord != Ordering::Equal {
                    return ord;
                }
            }
        }
    }
}

/// Folders first, then case-insensitive name. Stable for equal folds.
pub fn sort_entries(entries: &mut [WalkItem]) {
    entries.sort_by(|a, b| match (a.is_dir, b.is_dir) {
        (true, false) => Ordering::Less,
        (false, true) => Ordering::Greater,
        _ => cmp_ignore_case(&a.name, &b.name),
    });
}

pub fn assemble_listing(
    mut items: Vec<WalkItem>,
    finished: bool,
    timed_out: bool,
    show_cap: usize,
    kind: ListKind,
    damaged: bool,
) -> ListOutcome {
    sort_entries(&mut items);
    let seen = items.len() as u64;
    let show_cap = show_cap.clamp(1, LIST_SHOW_CAP);
    let show_n = items.len().min(show_cap);
    let shown: Vec<WalkItem> = items.into_iter().take(show_n).collect();
    let hidden = seen - show_n as u64;
    let (total, more) = if finished {
        let more = if hidden == 0 {
            More::None
        } else {
            More::Exact(hidden)
        };
        (ListTotal::Exact(seen), more)
    } else if hidden == 0 {
        (ListTotal::AtLeast(seen), More::Unknown)
    } else {
        (ListTotal::AtLeast(seen), More::AtLeast(hidden))
    };
    let mut notes = Vec::new();
    if timed_out {
        notes.push(ListingNote::TimedOut);
    }
    if damaged {
        notes.push(ListingNote::Damaged);
    }
    ListOutcome {
        kind,
        shown,
        total,
        timed_out,
        more,
        notes,
    }
}

struct WalkCtx<'a, C: Clock> {
    cancel: &'a CancelToken,
    gen: Generation,
    limits: ListLimits,
    clock: &'a C,
    kind: ListKind,
}

#[derive(Debug, PartialEq, Eq)]
pub enum ListError {
    Cancelled,
    /// The directory could not be opened.
    Unreadable,
    Zip(ZipFail),
}

/// List one directory level. Does not recurse and does not open symlinks.
pub fn list_directory<C: Clock>(
    path: &Path,
    cancel: &CancelToken,
    gen: Generation,
    clock: &C,
    limits: &ListLimits,
) -> Result<ListOutcome, ListError> {
    if cancel.is_cancelled(&gen) {
        return Err(ListError::Cancelled);
    }
    let rd = match fs::read_dir(path) {
        Ok(rd) => rd,
        Err(_) => return Err(ListError::Unreadable),
    };
    let limits = limits.clamped();
    let iter = DirIter {
        rd,
        name_max: limits.name_max_bytes,
    };
    collect_items(
        iter,
        &WalkCtx {
            cancel,
            gen,
            limits,
            clock,
            kind: ListKind::Folder,
        },
    )
}

/// Same caps and sort as [`list_directory`], over an in-memory source.
///
/// Tests use this for cancellation, the time budget, and the 1,000-row cap
/// without creating thousands of files.
pub fn list_items<I, C>(
    items: I,
    cancel: &CancelToken,
    gen: Generation,
    clock: &C,
    limits: &ListLimits,
    kind: ListKind,
) -> Result<ListOutcome, ListError>
where
    I: IntoIterator<Item = WalkItem>,
    C: Clock,
{
    let limits = limits.clamped();
    collect_items(
        items.into_iter(),
        &WalkCtx {
            cancel,
            gen,
            limits,
            clock,
            kind,
        },
    )
}

fn collect_items<I, C>(mut iter: I, ctx: &WalkCtx<'_, C>) -> Result<ListOutcome, ListError>
where
    I: Iterator<Item = WalkItem>,
    C: Clock,
{
    let scan_cap = ctx.limits.scan_cap as u64;
    let mut kept = Vec::new();
    loop {
        if ctx.cancel.is_cancelled(&ctx.gen) {
            return Err(ListError::Cancelled);
        }
        if ctx.clock.elapsed() >= ctx.limits.time_budget {
            return Ok(assemble_listing(
                kept,
                false,
                true,
                ctx.limits.show_cap,
                ctx.kind,
                false,
            ));
        }
        if kept.len() as u64 >= scan_cap {
            if ctx.cancel.is_cancelled(&ctx.gen) {
                return Err(ListError::Cancelled);
            }
            let more = iter.next().is_some();
            return Ok(assemble_listing(
                kept,
                !more,
                false,
                ctx.limits.show_cap,
                ctx.kind,
                false,
            ));
        }
        match iter.next() {
            None => {
                return Ok(assemble_listing(
                    kept,
                    true,
                    false,
                    ctx.limits.show_cap,
                    ctx.kind,
                    false,
                ));
            }
            Some(item) => kept.push(item),
        }
    }
}

struct DirIter {
    rd: ReadDir,
    name_max: usize,
}

impl Iterator for DirIter {
    type Item = WalkItem;

    fn next(&mut self) -> Option<WalkItem> {
        loop {
            match self.rd.next() {
                None => return None,
                Some(Err(_)) => continue,
                Some(Ok(entry)) => {
                    if is_dot_entry(&entry.file_name()) {
                        continue;
                    }
                    return Some(item_from_entry(&entry, self.name_max));
                }
            }
        }
    }
}

fn item_from_entry(entry: &DirEntry, name_max: usize) -> WalkItem {
    // `file_type` and `metadata` do not follow symlinks. `entry.path()` is
    // only used for the name via `file_name`; nothing calls `read_dir` on it.
    let ft = entry.file_type().ok();
    let is_dir = ft.as_ref().is_some_and(is_real_directory);
    let meta = entry.metadata().ok();
    let size = if is_dir {
        None
    } else {
        meta.as_ref().map(|meta| meta.len())
    };
    let modified = meta
        .as_ref()
        .and_then(|meta| meta.modified().ok())
        .and_then(system_time_to_civil);
    let name = sanitize_entry_name(&entry.file_name().to_string_lossy(), name_max);
    WalkItem {
        name,
        is_dir,
        size,
        modified,
    }
}

/// Polls cancel and the listing clock around each seek and read.
///
/// A chunk cap keeps a long central-directory transfer from running to the
/// byte cap before Esc, a newer file, or the one-second budget is noticed.
struct GatedRead<'a, R, C: Clock> {
    inner: &'a mut R,
    cancel: &'a CancelToken,
    gen: Generation,
    clock: &'a C,
    budget: Duration,
}

impl<R, C: Clock> GatedRead<'_, R, C> {
    fn gate(&self) -> io::Result<()> {
        if self.cancel.is_cancelled(&self.gen) {
            return Err(io::Error::new(io::ErrorKind::Interrupted, "cancelled"));
        }
        if self.clock.elapsed() >= self.budget {
            return Err(io::Error::new(io::ErrorKind::TimedOut, "listing timed out"));
        }
        Ok(())
    }
}

impl<R: Read, C: Clock> Read for GatedRead<'_, R, C> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.gate()?;
        if buf.is_empty() {
            return Ok(0);
        }
        let n = buf.len().min(LIST_READ_CHUNK);
        let read = self.inner.read(&mut buf[..n])?;
        self.gate()?;
        Ok(read)
    }
}

impl<R: Seek, C: Clock> Seek for GatedRead<'_, R, C> {
    fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
        self.gate()?;
        let pos = self.inner.seek(pos)?;
        self.gate()?;
        Ok(pos)
    }
}

/// List a zip from an already-open reader. Only the central directory is read.
pub fn list_zip<R, C>(
    reader: &mut R,
    cancel: &CancelToken,
    gen: Generation,
    clock: &C,
    limits: &ListLimits,
) -> Result<ListOutcome, ListError>
where
    R: Read + Seek,
    C: Clock,
{
    if cancel.is_cancelled(&gen) {
        return Err(ListError::Cancelled);
    }
    let limits = limits.clamped();
    let mut kept = Vec::new();
    let mut timed_out = false;
    let mut gated = GatedRead {
        inner: reader,
        cancel,
        gen,
        clock,
        budget: limits.time_budget,
    };
    let walked = zip_cd::walk_central_directory(&mut gated, &limits.zip, |entry| {
        if cancel.is_cancelled(&gen) {
            return WalkControl::Cancel;
        }
        if clock.elapsed() >= limits.time_budget {
            timed_out = true;
            return WalkControl::StopTimeout;
        }
        if kept.len() >= limits.scan_cap {
            return WalkControl::StopScan;
        }
        kept.push(walk_from_zip(entry, limits.name_max_bytes));
        WalkControl::KeepGoing
    });
    match walked {
        Err(ZipFail::Cancelled) => Err(ListError::Cancelled),
        Err(other) => Err(ListError::Zip(other)),
        Ok(end) => {
            let timed_out = timed_out
                || matches!(
                    end.end,
                    ZipEnd::Stopped {
                        reason: zip_cd::StopReason::Timeout,
                        ..
                    }
                );
            // A clean empty archive is "0 items". Anything else with no names
            // (damaged directory, byte cap, timeout) keeps the icon.
            let clean = matches!(end.end, ZipEnd::Finished { damaged: false });
            if kept.is_empty() && (timed_out || !clean) {
                let fail = if timed_out
                    || matches!(
                        end.end,
                        ZipEnd::Stopped {
                            reason: zip_cd::StopReason::Bytes,
                            ..
                        }
                    ) {
                    ZipFail::TimedOut
                } else {
                    ZipFail::Invalid
                };
                return Err(ListError::Zip(fail));
            }
            let (finished, damaged) = match end.end {
                ZipEnd::Finished { damaged } => (!damaged, damaged),
                ZipEnd::Stopped { damaged, .. } => (false, damaged),
            };
            Ok(assemble_listing(
                kept,
                finished,
                timed_out,
                limits.show_cap,
                ListKind::Zip,
                damaged,
            ))
        }
    }
}

fn walk_from_zip(entry: ZipEntry, name_max: usize) -> WalkItem {
    let is_dir = entry.is_dir;
    WalkItem {
        name: sanitize_entry_name(&entry.name, name_max),
        is_dir,
        size: if is_dir {
            None
        } else {
            entry.uncompressed_size
        },
        modified: entry.modified,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::File;
    use std::io::{self, Read, Seek, SeekFrom};
    use std::path::PathBuf;
    use std::sync::atomic::Ordering;

    fn token_pair() -> (CancelToken, Generation) {
        let token = CancelToken::new();
        let gen = token.generate();
        (token, gen)
    }

    fn file_item(name: &str) -> WalkItem {
        WalkItem {
            name: name.to_string(),
            is_dir: false,
            size: Some(1),
            modified: None,
        }
    }

    fn dir_item(name: &str) -> WalkItem {
        WalkItem {
            name: name.to_string(),
            is_dir: true,
            size: Some(4096),
            modified: None,
        }
    }

    fn zero_clock() -> ManualClock {
        ManualClock::new(Duration::ZERO)
    }

    #[test]
    fn caps_match_the_product_limits() {
        assert_eq!(LIST_SHOW_CAP, 1_000);
        assert_eq!(LIST_SCAN_CAP, 10_000);
        assert_eq!(LIST_TIME_BUDGET, Duration::from_secs(1));
        let limits = ListLimits::default();
        assert_eq!(limits.show_cap, 1_000);
        assert_eq!(limits.scan_cap, 10_000);
        let raised = ListLimits {
            show_cap: 50_000,
            scan_cap: 80_000,
            time_budget: Duration::from_secs(30),
            name_max_bytes: 10_000,
            ..ListLimits::default()
        };
        let clamped = raised.clamped();
        assert_eq!(clamped.show_cap, LIST_SHOW_CAP);
        assert_eq!(clamped.scan_cap, LIST_SCAN_CAP);
        assert_eq!(clamped.time_budget, LIST_TIME_BUDGET);
        assert_eq!(clamped.name_max_bytes, LIST_NAME_MAX);
    }

    #[test]
    fn civil_time_round_trips_known_unix_days() {
        assert_eq!(
            civil_from_unix(0),
            Some(CivilTime {
                year: 1970,
                month: 1,
                day: 1,
                hour: 0,
                minute: 0,
            })
        );
        assert_eq!(
            civil_from_unix(86_400),
            Some(CivilTime {
                year: 1970,
                month: 1,
                day: 2,
                hour: 0,
                minute: 0,
            })
        );
        // 2000-02-29 00:00 UTC. 2000-01-01 is Unix day 10,957; 31 + 28 days later.
        let leap = (10_957 + 31 + 28) * 86_400;
        assert_eq!(
            civil_from_unix(leap),
            Some(CivilTime {
                year: 2000,
                month: 2,
                day: 29,
                hour: 0,
                minute: 0,
            })
        );
        assert_eq!(
            format_civil(civil_from_unix(0).unwrap()),
            "1970-01-01 00:00"
        );
        assert!(civil_from_unix(-1).is_none());
    }

    #[test]
    fn dos_date_rejects_impossible_days() {
        let date = |y: u16, m: u16, d: u16| -> u16 { ((y - 1980) << 9) | (m << 5) | d };
        let time = |h: u16, min: u16| -> u16 { (h << 11) | (min << 5) };
        let ok = civil_from_dos(date(2026, 12, 1), time(15, 4)).unwrap();
        assert_eq!(
            ok,
            CivilTime {
                year: 2026,
                month: 12,
                day: 1,
                hour: 15,
                minute: 4,
            }
        );
        assert_eq!(format_civil(ok), "2026-12-01 15:04");
        assert!(civil_from_dos(date(2000, 2, 29), time(0, 0)).is_some());
        assert!(civil_from_dos(date(2001, 2, 29), time(0, 0)).is_none());
        assert!(civil_from_dos(date(2026, 13, 1), time(0, 0)).is_none());
        assert!(civil_from_dos(date(2026, 0, 1), time(0, 0)).is_none());
        assert!(civil_from_dos(date(2026, 4, 31), time(0, 0)).is_none());
        assert!(civil_from_dos(date(2026, 12, 1), time(24, 0)).is_none());
    }

    #[test]
    fn local_civil_time_is_a_real_clock_reading() {
        let stamp = UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        let civil = system_time_to_civil(stamp).expect("local time");
        assert!((1970..2100).contains(&civil.year), "{civil:?}");
        assert!((1..=12).contains(&civil.month));
        assert!((1..=31).contains(&civil.day));
        assert!(civil.hour < 24 && civil.minute < 60);
        let text = format_civil(civil);
        assert_eq!(text.len(), LIST_DATE_COLUMNS);
    }

    #[test]
    fn folders_sort_before_files_case_insensitive_and_stable() {
        let mut items = vec![
            file_item("b"),
            dir_item("B"),
            file_item("A"),
            dir_item("a"),
            file_item("a"),
            file_item("f10"),
            file_item("f2"),
        ];
        sort_entries(&mut items);
        let names: Vec<_> = items
            .iter()
            .map(|item| (item.is_dir, item.name.as_str()))
            .collect();
        assert_eq!(
            names,
            vec![
                (true, "a"),
                (true, "B"),
                (false, "A"),
                (false, "a"),
                (false, "b"),
                (false, "f10"),
                (false, "f2"),
            ]
        );

        let mut folded = vec![file_item("a"), file_item("A")];
        sort_entries(&mut folded);
        assert_eq!(folded[0].name, "a");
        assert_eq!(folded[1].name, "A");
    }

    #[test]
    fn symlink_bits_are_not_a_folder() {
        assert!(classify_directory(true, false));
        assert!(!classify_directory(true, true));
        assert!(!classify_directory(false, true));
        assert!(!classify_directory(false, false));
    }

    #[test]
    fn dot_entries_are_excluded() {
        assert!(is_dot_entry(std::ffi::OsStr::new(".")));
        assert!(is_dot_entry(std::ffi::OsStr::new("..")));
        assert!(!is_dot_entry(std::ffi::OsStr::new("...")));
        assert!(!is_dot_entry(std::ffi::OsStr::new(".gitignore")));
    }

    #[test]
    fn names_lose_controls_and_stay_within_the_byte_cap() {
        let cleaned = sanitize_entry_name("a\r\nb", 512);
        assert_eq!(cleaned, "a\u{FFFD}\u{FFFD}b");
        assert!(!cleaned.chars().any(|ch| ch.is_control()));
        assert_eq!(sanitize_entry_name(" \t", 32), " \u{FFFD}");
        assert_eq!(sanitize_entry_name("", 32), "(no name)");
        let long = "é".repeat(400);
        let clipped = sanitize_entry_name(&long, 32);
        assert!(clipped.len() <= 32, "{}", clipped.len());
        assert!(clipped.ends_with('\u{2026}'));
    }

    #[test]
    fn entry_line_uses_compact_size_and_an_em_dash_for_directories() {
        let dir = WalkItem {
            name: "docs".to_string(),
            is_dir: true,
            size: Some(4096),
            modified: Some(CivilTime {
                year: 2026,
                month: 12,
                day: 1,
                hour: 15,
                minute: 4,
            }),
        };
        let line = format_entry_line(&dir);
        let chars: Vec<char> = line.chars().collect();
        assert_eq!(
            chars.len(),
            LIST_NAME_COLUMNS + 2 + LIST_SIZE_COLUMNS + 2 + LIST_DATE_COLUMNS
        );
        assert!(line.starts_with("docs"));
        assert!(line.ends_with("2026-12-01 15:04"));
        let size: String = chars[LIST_NAME_COLUMNS + 2..LIST_NAME_COLUMNS + 2 + LIST_SIZE_COLUMNS]
            .iter()
            .collect();
        assert_eq!(size.trim(), SIZE_UNKNOWN);
        assert!(!line.contains("4 KB"));
        assert!(!line.contains("4096"));

        let file = WalkItem {
            name: "notes.txt".to_string(),
            is_dir: false,
            size: Some(1536),
            modified: dir.modified,
        };
        let file_line = format_entry_line(&file);
        assert!(file_line.contains("1.5 KB"), "{file_line}");
        assert!(file_line.contains("2026-12-01 15:04"));
        assert!(!file_line.contains(SIZE_UNKNOWN));

        let unknown = WalkItem {
            name: "lost.bin".to_string(),
            is_dir: false,
            size: None,
            modified: None,
        };
        let unknown_line = format_entry_line(&unknown);
        assert_eq!(unknown_line.matches(SIZE_UNKNOWN).count(), 2);

        let long = WalkItem {
            name: "a".repeat(80),
            is_dir: false,
            size: Some(0),
            modified: None,
        };
        let long_line = format_entry_line(&long);
        assert_eq!(long_line.chars().count(), chars.len());
        assert_eq!(
            long_line.chars().nth(LIST_NAME_COLUMNS - 1),
            Some('\u{2026}')
        );
        assert!(long_line.contains("0 B"));
    }

    #[test]
    fn show_cap_is_one_thousand_with_exact_remainder_and_total() {
        let items: Vec<_> = (0..1_040)
            .map(|i| WalkItem {
                name: format!("f{i:04}"),
                is_dir: false,
                size: Some(2),
                modified: None,
            })
            .collect();
        let outcome = assemble_listing(items, true, false, LIST_SHOW_CAP, ListKind::Folder, false);
        assert_eq!(outcome.shown.len(), 1_000);
        assert_eq!(outcome.shown[0].name, "f0000");
        assert_eq!(outcome.shown[999].name, "f0999");
        assert!(outcome.shown.iter().all(|item| item.name != "f1000"));
        assert_eq!(outcome.total, ListTotal::Exact(1_040));
        assert_eq!(outcome.more, More::Exact(40));
        let text = format_listing_text(&outcome);
        assert!(text.starts_with("1,040 items\r\n"), "{text}");
        assert!(text.ends_with("+40 more"), "{text}");
        assert!(!text.replace("\r\n", "").contains(['\n', '\r']));
        let header = listing_header(&outcome);
        assert_eq!(format_listing_details(&header), "1,040 items · Folder");
        assert_eq!(header.count_label, format_list_count(outcome.total));
    }

    #[test]
    fn exact_cap_has_no_more_line_and_one_item_is_singular() {
        let one = assemble_listing(
            vec![file_item("only")],
            true,
            false,
            LIST_SHOW_CAP,
            ListKind::Zip,
            false,
        );
        assert_eq!(format_list_count(one.total), "1 item");
        assert_eq!(
            format_listing_details(&listing_header(&one)),
            "1 item · ZIP"
        );
        assert!(!format_listing_text(&one).contains("more"));

        let thousand: Vec<_> = (0..1_000).map(|i| file_item(&format!("n{i:04}"))).collect();
        let exact = assemble_listing(
            thousand,
            true,
            false,
            LIST_SHOW_CAP,
            ListKind::Folder,
            false,
        );
        assert_eq!(exact.shown.len(), 1_000);
        assert_eq!(exact.more, More::None);
        assert_eq!(format_list_count(exact.total), "1,000 items");
    }

    #[test]
    fn scan_cap_and_timeout_use_capped_or_unknown_more() {
        let (token, gen) = token_pair();
        let limits = ListLimits {
            show_cap: 2,
            scan_cap: 4,
            ..ListLimits::default()
        };
        let items: Vec<_> = (0..10).map(|i| file_item(&format!("n{i}"))).collect();
        let capped =
            list_items(items, &token, gen, &zero_clock(), &limits, ListKind::Folder).unwrap();
        assert_eq!(capped.shown.len(), 2);
        assert_eq!(capped.total, ListTotal::AtLeast(4));
        assert_eq!(capped.more, More::AtLeast(2));
        assert!(!capped.timed_out);
        let text = format_listing_text(&capped);
        assert!(text.starts_with("4+ items\r\n"), "{text}");
        assert!(text.contains("+2+ more"), "{text}");

        let (token, gen) = token_pair();
        let expired = ManualClock::new(LIST_TIME_BUDGET);
        let timed = list_items(
            (0..10).map(|i| file_item(&format!("n{i}"))),
            &token,
            gen,
            &expired,
            &ListLimits::default(),
            ListKind::Folder,
        )
        .unwrap();
        assert!(timed.shown.is_empty());
        assert!(timed.timed_out);
        assert_eq!(timed.total, ListTotal::AtLeast(0));
        assert_eq!(timed.more, More::Unknown);
        let text = format_listing_text(&timed);
        assert!(text.contains("0+ items"));
        assert!(text.contains("Listing timed out"));
        assert!(text.contains("+ more"));
        assert_eq!(
            format_listing_details(&listing_header(&timed)),
            "0+ items · Folder · timed out"
        );
    }

    #[test]
    fn time_budget_stops_after_the_rows_already_accepted() {
        let (token, gen) = token_pair();
        // The walk checks the clock before pulling the next row. Expire the
        // budget once three rows have been produced.
        let seen = Cell::new(0u32);
        let clock = ManualClock::new(Duration::ZERO);
        let items = std::iter::from_fn(|| {
            let n = seen.get();
            if n >= 6 {
                return None;
            }
            // `n == 2` is the third row. The walker checks the clock before
            // the next pull, so the fourth row is not taken.
            if n == 2 {
                clock.set(Duration::from_secs(5));
            }
            seen.set(n + 1);
            Some(file_item(&format!("n{n}")))
        });
        let outcome = list_items(
            items,
            &token,
            gen,
            &clock,
            &ListLimits::default(),
            ListKind::Zip,
        )
        .unwrap();
        assert!(outcome.timed_out, "{outcome:?}");
        assert_eq!(outcome.shown.len(), 3, "{outcome:?}");
        assert!(format_listing_text(&outcome).contains("Listing timed out"));
        assert_eq!(outcome.kind, ListKind::Zip);
    }

    #[test]
    fn cancellation_drops_the_partial_list() {
        let token = CancelToken::new();
        let gen = token.generate();
        let token_in = token.clone();
        let seen = Cell::new(0u32);
        let items = std::iter::from_fn(move || {
            let n = seen.get();
            seen.set(n + 1);
            if n == 2 {
                let _ = token_in.generate();
            }
            if n >= 8 {
                return None;
            }
            Some(file_item(&format!("n{n}")))
        });
        let err = list_items(
            items,
            &token,
            gen,
            &zero_clock(),
            &ListLimits::default(),
            ListKind::Folder,
        )
        .unwrap_err();
        assert_eq!(err, ListError::Cancelled);

        let (token, gen) = token_pair();
        let _ = token.generate();
        assert!(token.is_cancelled(&gen));
        let err = list_items(
            [file_item("a")],
            &token,
            gen,
            &zero_clock(),
            &ListLimits::default(),
            ListKind::Folder,
        )
        .unwrap_err();
        assert_eq!(err, ListError::Cancelled);
        let _ = Ordering::SeqCst;
    }

    #[test]
    fn empty_folder_is_zero_items() {
        let dir = tempfile::tempdir().unwrap();
        let (token, gen) = token_pair();
        let outcome = list_directory(
            dir.path(),
            &token,
            gen,
            &zero_clock(),
            &ListLimits::default(),
        )
        .unwrap();
        assert!(outcome.shown.is_empty());
        assert_eq!(outcome.total, ListTotal::Exact(0));
        assert_eq!(outcome.more, More::None);
        assert!(!outcome.timed_out);
        assert_eq!(format_listing_text(&outcome), "0 items");
        assert_eq!(
            format_listing_details(&listing_header(&outcome)),
            "0 items · Folder"
        );
    }

    #[test]
    fn folder_lists_one_level_with_sizes_dates_and_folder_first_order() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir(root.join("Sub")).unwrap();
        fs::create_dir(root.join("mid")).unwrap();
        fs::write(root.join("mid").join("inner.txt"), b"hidden").unwrap();
        fs::write(root.join("B.txt"), b"Z").unwrap();
        fs::write(root.join("a.txt"), vec![b'a'; 1536]).unwrap();
        fs::write(root.join("a.txt"), vec![b'a'; 1536]).unwrap();
        let stamp = UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        let _ = File::options()
            .write(true)
            .open(root.join("a.txt"))
            .and_then(|file| file.set_modified(stamp));

        let (token, gen) = token_pair();
        let outcome =
            list_directory(root, &token, gen, &zero_clock(), &ListLimits::default()).unwrap();
        let names: Vec<_> = outcome
            .shown
            .iter()
            .map(|item| (item.is_dir, item.name.as_str()))
            .collect();
        assert_eq!(
            names,
            vec![
                (true, "mid"),
                (true, "Sub"),
                (false, "a.txt"),
                (false, "B.txt"),
            ]
        );
        assert!(outcome
            .shown
            .iter()
            .all(|item| item.name != "inner.txt" && item.name != "." && item.name != ".."));
        assert_eq!(outcome.total, ListTotal::Exact(4));

        let text = format_listing_text(&outcome);
        assert!(text.starts_with("4 items\r\n"), "{text}");
        let a = outcome
            .shown
            .iter()
            .find(|item| item.name == "a.txt")
            .unwrap();
        assert_eq!(a.size, Some(1536));
        assert!(!a.is_dir);
        let a_line = format_entry_line(a);
        assert!(a_line.contains("1.5 KB"), "{a_line}");
        let meta = fs::metadata(root.join("a.txt")).unwrap();
        match meta.modified().ok().and_then(system_time_to_civil) {
            Some(civil) => assert!(a_line.contains(&format_civil(civil)), "{a_line}"),
            None => assert!(a_line.contains(SIZE_UNKNOWN)),
        }
        let sub = outcome
            .shown
            .iter()
            .find(|item| item.name == "Sub")
            .unwrap();
        assert!(sub.is_dir);
        assert!(sub.size.is_none());
        assert!(format_entry_line(sub).contains(SIZE_UNKNOWN));
        let b = outcome
            .shown
            .iter()
            .find(|item| item.name == "B.txt")
            .unwrap();
        assert_eq!(b.size, Some(1));
        assert!(format_entry_line(b).contains("1 B"));
    }

    #[test]
    fn folder_time_budget_and_scan_cap_apply_to_read_dir() {
        let dir = tempfile::tempdir().unwrap();
        for i in 0..6 {
            fs::write(dir.path().join(format!("f{i}.txt")), b"x").unwrap();
        }
        let (token, gen) = token_pair();
        let expired = ManualClock::new(Duration::from_secs(5));
        let timed =
            list_directory(dir.path(), &token, gen, &expired, &ListLimits::default()).unwrap();
        assert!(timed.shown.is_empty(), "{timed:?}");
        assert!(timed.timed_out);
        assert!(format_listing_text(&timed).contains("Listing timed out"));

        let (token, gen) = token_pair();
        let limits = ListLimits {
            show_cap: 2,
            scan_cap: 4,
            ..ListLimits::default()
        };
        let capped = list_directory(dir.path(), &token, gen, &zero_clock(), &limits).unwrap();
        assert_eq!(capped.shown.len(), 2);
        assert_eq!(capped.total, ListTotal::AtLeast(4));
        assert!(format_listing_text(&capped).contains("+2+ more"));
    }

    #[test]
    fn folder_that_cannot_be_opened_is_unreadable() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("nope");
        let (token, gen) = token_pair();
        let err = list_directory(&missing, &token, gen, &zero_clock(), &ListLimits::default())
            .unwrap_err();
        assert_eq!(err, ListError::Unreadable);
    }

    #[test]
    fn symlink_entry_is_listed_and_not_descended() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let real = root.join("realdir");
        fs::create_dir(&real).unwrap();
        fs::write(real.join("secret.txt"), vec![b's'; 100]).unwrap();
        fs::write(root.join("notes.txt"), b"hi").unwrap();
        let link = root.join("link");
        if !make_dir_link(&real, &link) {
            // Creating a symlink or junction needs a privilege this process
            // may not have. The classification test still covers the rule.
            return;
        }
        let (token, gen) = token_pair();
        let outcome =
            list_directory(root, &token, gen, &zero_clock(), &ListLimits::default()).unwrap();
        let names: Vec<_> = outcome
            .shown
            .iter()
            .map(|item| item.name.as_str())
            .collect();
        assert!(names.contains(&"realdir"), "{names:?}");
        assert!(names.contains(&"link"), "{names:?}");
        assert!(names.contains(&"notes.txt"), "{names:?}");
        assert!(!names.contains(&"secret.txt"), "{names:?}");
        let link_row = outcome
            .shown
            .iter()
            .find(|item| item.name == "link")
            .unwrap();
        assert!(!link_row.is_dir, "symlink must not sort as a folder");
        let real_row = outcome
            .shown
            .iter()
            .find(|item| item.name == "realdir")
            .unwrap();
        assert!(real_row.is_dir);
        assert!(real_row.size.is_none());
        // Following the link would report the target file's 100 bytes somewhere.
        assert!(outcome.shown.iter().all(|item| item.size != Some(100)));
    }

    fn make_dir_link(target: &Path, link: &Path) -> bool {
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(target.file_name().unwrap_or(target.as_os_str()), link)
                .is_ok()
        }
        #[cfg(windows)]
        {
            std::os::windows::fs::symlink_dir(target, link).is_ok()
        }
        #[cfg(not(any(unix, windows)))]
        {
            let _ = (target, link);
            false
        }
    }

    #[test]
    fn pre_cancelled_directory_does_not_list() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("a.txt"), b"a").unwrap();
        let token = CancelToken::new();
        let gen = token.generate();
        let _ = token.generate();
        let err = list_directory(
            dir.path(),
            &token,
            gen,
            &zero_clock(),
            &ListLimits::default(),
        )
        .unwrap_err();
        assert_eq!(err, ListError::Cancelled);
    }

    #[allow(dead_code)]
    fn _path_buf_used(path: PathBuf) -> PathBuf {
        path
    }

    fn empty_eocd() -> Vec<u8> {
        let mut bytes = vec![0u8; 22];
        bytes[..4].copy_from_slice(&0x0605_4b50u32.to_le_bytes());
        bytes
    }

    /// EOCD claims one entry. The four directory bytes are not a header.
    fn zip_with_bad_central_directory() -> Vec<u8> {
        let mut bytes = b"XXXX".to_vec();
        bytes.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
        bytes.extend_from_slice(&0u16.to_le_bytes());
        bytes.extend_from_slice(&0u16.to_le_bytes());
        bytes.extend_from_slice(&1u16.to_le_bytes());
        bytes.extend_from_slice(&1u16.to_le_bytes());
        bytes.extend_from_slice(&4u32.to_le_bytes());
        bytes.extend_from_slice(&0u32.to_le_bytes());
        bytes.extend_from_slice(&0u16.to_le_bytes());
        bytes
    }

    struct PanicRead;

    impl Read for PanicRead {
        fn read(&mut self, _buf: &mut [u8]) -> io::Result<usize> {
            panic!("zip bytes were read after the budget expired");
        }
    }

    impl Seek for PanicRead {
        fn seek(&mut self, _pos: SeekFrom) -> io::Result<u64> {
            panic!("zip was seeked after the budget expired");
        }
    }

    struct CancelOnRead {
        data: Vec<u8>,
        pos: u64,
        token: CancelToken,
    }

    impl Read for CancelOnRead {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            let _ = self.token.generate();
            let start = usize::try_from(self.pos).unwrap_or(self.data.len());
            if start >= self.data.len() {
                return Ok(0);
            }
            let n = (self.data.len() - start).min(buf.len());
            buf[..n].copy_from_slice(&self.data[start..start + n]);
            self.pos += u64::try_from(n).unwrap_or(0);
            Ok(n)
        }
    }

    impl Seek for CancelOnRead {
        fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
            let len = u64::try_from(self.data.len()).unwrap_or(u64::MAX);
            let next = match pos {
                SeekFrom::Start(n) => n,
                SeekFrom::End(delta) => apply_delta(len, delta),
                SeekFrom::Current(delta) => apply_delta(self.pos, delta),
            };
            self.pos = next;
            Ok(next)
        }
    }

    fn apply_delta(base: u64, delta: i64) -> u64 {
        if delta >= 0 {
            base.saturating_add(u64::try_from(delta).unwrap_or(u64::MAX))
        } else {
            base.saturating_sub(delta.unsigned_abs())
        }
    }

    #[test]
    fn empty_zip_lists_zero_items() {
        let (token, gen) = token_pair();
        let mut bytes = empty_eocd();
        let outcome = list_zip(
            &mut io::Cursor::new(&mut bytes),
            &token,
            gen,
            &zero_clock(),
            &ListLimits::default(),
        )
        .unwrap();
        assert_eq!(outcome.total, ListTotal::Exact(0));
        assert!(outcome.shown.is_empty());
        assert!(!outcome.timed_out);
    }

    #[test]
    fn damaged_directory_with_no_names_is_not_a_listing() {
        let (token, gen) = token_pair();
        let mut bytes = zip_with_bad_central_directory();
        let err = list_zip(
            &mut io::Cursor::new(&mut bytes),
            &token,
            gen,
            &zero_clock(),
            &ListLimits::default(),
        )
        .unwrap_err();
        assert_eq!(err, ListError::Zip(ZipFail::Invalid));
    }

    #[test]
    fn expired_budget_does_not_touch_the_zip() {
        let (token, gen) = token_pair();
        let err = list_zip(
            &mut PanicRead,
            &token,
            gen,
            &ManualClock::new(LIST_TIME_BUDGET),
            &ListLimits::default(),
        )
        .unwrap_err();
        assert_eq!(err, ListError::Zip(ZipFail::TimedOut));
    }

    #[test]
    fn cancel_during_the_central_directory_read_drops_the_list() {
        let token = CancelToken::new();
        let gen = token.generate();
        let mut reader = CancelOnRead {
            data: empty_eocd(),
            pos: 0,
            token: token.clone(),
        };
        let err = list_zip(
            &mut reader,
            &token,
            gen,
            &zero_clock(),
            &ListLimits::default(),
        )
        .unwrap_err();
        assert_eq!(err, ListError::Cancelled);
    }
}
