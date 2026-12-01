//! Read-only ZIP central-directory walk for untrusted bytes.
//!
//! Only the end-of-central-directory record, the optional ZIP64 locator and
//! record, and the central-directory headers are read. Local file data is
//! never seeked to, and nothing is inflated or extracted. Lengths from the
//! file are checked against the real file length before use. Allocations are
//! bounded by [`ZipLimits`], not by a length stored in the archive.

use std::io::{Read, Seek, SeekFrom};
use std::time::{Duration, Instant};

use crate::listing::{civil_from_dos, CivilTime, LIST_TIME_BUDGET};

/// Bytes at the end of the file that can hold an EOCD plus its comment.
pub const ZIP_EOCD_TAIL: u64 = 65_535 + 22;
/// Central-directory entries yielded in one walk.
pub const ZIP_MAX_ENTRIES: u64 = 10_000;
/// Bytes this walker will read. Local file payloads are not included.
pub const ZIP_MAX_READ_BYTES: u64 = 8 * 1024 * 1024;
/// Stored name length in bytes, after decoding, cut on a char boundary.
pub const ZIP_NAME_MAX: usize = 512;

const EOCD_SIG: u32 = 0x0605_4b50;
const EOCD64_SIG: u32 = 0x0606_4b50;
const LOC64_SIG: u32 = 0x0706_4b50;
const CD_SIG: u32 = 0x0201_4b50;
const EOCD_FIXED: usize = 22;
const EOCD64_FIXED: usize = 56;
const LOC64_FIXED: usize = 20;
const CD_FIXED: usize = 46;
const ZIP64_EXTRA_ID: u16 = 0x0001;

/// Caps for one central-directory walk. [`ZipLimits::clamped`] pulls every
/// field down to the constants above. A `time_budget` of `None` leaves the
/// clock to the callback.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ZipLimits {
    pub max_entries: u64,
    pub max_read_bytes: u64,
    pub name_max_bytes: usize,
    pub time_budget: Option<Duration>,
}

impl Default for ZipLimits {
    fn default() -> Self {
        Self {
            max_entries: ZIP_MAX_ENTRIES,
            max_read_bytes: ZIP_MAX_READ_BYTES,
            name_max_bytes: ZIP_NAME_MAX,
            time_budget: None,
        }
    }
}

impl ZipLimits {
    /// Replace values above the hard caps. Zero entries or a zero name cap
    /// become one. The read budget stays large enough for a comment-less EOCD.
    pub fn clamped(self) -> Self {
        let time_budget = match self.time_budget {
            Some(budget) if budget > LIST_TIME_BUDGET => Some(LIST_TIME_BUDGET),
            other => other,
        };
        Self {
            max_entries: self.max_entries.clamp(1, ZIP_MAX_ENTRIES),
            max_read_bytes: self
                .max_read_bytes
                .clamp(EOCD_FIXED as u64, ZIP_MAX_READ_BYTES),
            name_max_bytes: self.name_max_bytes.clamp(1, ZIP_NAME_MAX),
            time_budget,
        }
    }
}

/// What the walker should do after one entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WalkControl {
    KeepGoing,
    /// Stop with [`ZipFail::Cancelled`].
    Cancel,
    /// Stop with [`StopReason::Timeout`].
    StopTimeout,
    /// Stop with [`StopReason::Scan`].
    StopScan,
}

/// Why a walk stopped before the central directory was finished.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StopReason {
    Timeout,
    Scan,
    /// [`ZipLimits::max_entries`] was reached and further entries were declared.
    Entries,
    /// [`ZipLimits::max_read_bytes`] was reached before the directory ended.
    Bytes,
}

/// How the walk ended when it did not fail.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ZipEnd {
    /// Every declared entry that fit in the central directory was visited.
    /// `damaged` means the archive disagreed with itself (count, sizes, or a
    /// header) but the walk still finished what it could verify.
    Finished { damaged: bool },
    /// The callback or a cap stopped the walk. `damaged` is what had already
    /// been noticed.
    Stopped { reason: StopReason, damaged: bool },
}

/// Failure before a usable listing exists, or a callback cancel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ZipFail {
    Cancelled,
    TimedOut,
    /// No usable end-of-central-directory record, or the records contradict
    /// the file (bad signature, multi-disk, ZIP64 required but absent).
    Invalid,
    /// A declared offset or size falls outside the file.
    Truncated,
    /// Reading the archive failed.
    Io,
}

/// One central-directory header. `uncompressed_size` is `None` when a ZIP64
/// marker is set and the extra field does not carry the size.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZipEntry {
    pub name: String,
    pub is_dir: bool,
    pub uncompressed_size: Option<u64>,
    pub modified: Option<CivilTime>,
}

/// Result of a walk that did not fail.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZipWalk {
    pub end: ZipEnd,
    /// Times the callback was invoked.
    pub yielded: u64,
}

struct Eocd {
    /// File offset of the EOCD signature.
    offset: u64,
    disk: u16,
    cd_disk: u16,
    entries_here: u64,
    entries: u64,
    cd_size: u64,
    cd_offset: u64,
    zip64: bool,
}

struct Reader<'a, R> {
    inner: &'a mut R,
    file_len: u64,
    pos: u64,
    left: u64,
    used: u64,
}

impl<'a, R: Read + Seek> Reader<'a, R> {
    fn open(inner: &'a mut R, max_read: u64) -> Result<Self, ZipFail> {
        let file_len = seek_to(inner, SeekFrom::End(0))?;
        Ok(Self {
            inner,
            file_len,
            pos: file_len,
            left: max_read,
            used: 0,
        })
    }

    fn seek_to(&mut self, pos: u64) -> Result<(), ZipFail> {
        if pos > self.file_len {
            return Err(ZipFail::Truncated);
        }
        seek_to(self.inner, SeekFrom::Start(pos))?;
        self.pos = pos;
        Ok(())
    }

    /// Read `buf.len()` bytes, counting them against the budget.
    fn read_exact(&mut self, buf: &mut [u8]) -> Result<(), ZipFail> {
        self.charge(buf.len() as u64)?;
        let mut filled = 0;
        while filled < buf.len() {
            let n = self.inner.read(&mut buf[filled..]).map_err(io_fail)?;
            if n == 0 {
                return Err(ZipFail::Truncated);
            }
            filled += n;
        }
        self.pos = self.pos.saturating_add(buf.len() as u64);
        Ok(())
    }

    fn charge(&mut self, n: u64) -> Result<(), ZipFail> {
        if n > self.left {
            // Structural reads ask only for bytes still inside the budget.
            // A miss here is a bug in the caller, not a listing timeout.
            return Err(ZipFail::Invalid);
        }
        self.left -= n;
        self.used = self.used.saturating_add(n);
        Ok(())
    }

    fn take_tail(&mut self, n: u64) -> Result<Vec<u8>, ZipFail> {
        let n = n.min(self.file_len);
        let start = self.file_len - n;
        self.seek_to(start)?;
        let mut buf = vec![0u8; usize::try_from(n).map_err(|_| ZipFail::Invalid)?];
        self.read_exact(&mut buf)?;
        Ok(buf)
    }
}

fn seek_to<R: Seek>(inner: &mut R, from: SeekFrom) -> Result<u64, ZipFail> {
    inner.seek(from).map_err(io_fail)
}

/// `Interrupted` and `TimedOut` are how the listing gate asks the walk to stop.
/// A real file read does not surface those kinds (`std` retries `EINTR`).
fn io_fail(err: std::io::Error) -> ZipFail {
    match err.kind() {
        std::io::ErrorKind::Interrupted => ZipFail::Cancelled,
        std::io::ErrorKind::TimedOut => ZipFail::TimedOut,
        _ => ZipFail::Io,
    }
}

fn u16_le(buf: &[u8], at: usize) -> Result<u16, ZipFail> {
    let b = buf.get(at..at + 2).ok_or(ZipFail::Truncated)?;
    Ok(u16::from_le_bytes([b[0], b[1]]))
}

fn u32_le(buf: &[u8], at: usize) -> Result<u32, ZipFail> {
    let b = buf.get(at..at + 4).ok_or(ZipFail::Truncated)?;
    Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

fn u64_le(buf: &[u8], at: usize) -> Result<u64, ZipFail> {
    let b = buf.get(at..at + 8).ok_or(ZipFail::Truncated)?;
    Ok(u64::from_le_bytes([
        b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7],
    ]))
}

/// Last plausible EOCD whose comment length lands on the end of `window`.
fn find_eocd(window: &[u8], window_start: u64) -> Result<Eocd, ZipFail> {
    if window.len() < EOCD_FIXED {
        return Err(ZipFail::Truncated);
    }
    let mut index = window.len() - EOCD_FIXED;
    loop {
        if u32_le(window, index)? == EOCD_SIG {
            let comment = u16_le(window, index + 20)? as usize;
            if index + EOCD_FIXED + comment == window.len() {
                return eocd_from(window, index, window_start);
            }
        }
        if index == 0 {
            break;
        }
        index -= 1;
    }
    Err(ZipFail::Invalid)
}

fn eocd_from(window: &[u8], index: usize, window_start: u64) -> Result<Eocd, ZipFail> {
    let disk = u16_le(window, index + 4)?;
    let cd_disk = u16_le(window, index + 6)?;
    let entries_here = u16_le(window, index + 8)?;
    let entries = u16_le(window, index + 10)?;
    let cd_size = u32_le(window, index + 12)?;
    let cd_offset = u32_le(window, index + 16)?;
    let zip64 = entries_here == u16::MAX
        || entries == u16::MAX
        || cd_size == u32::MAX
        || cd_offset == u32::MAX
        || disk == u16::MAX
        || cd_disk == u16::MAX;
    Ok(Eocd {
        offset: window_start + index as u64,
        disk,
        cd_disk,
        entries_here: u64::from(entries_here),
        entries: u64::from(entries),
        cd_size: u64::from(cd_size),
        cd_offset: u64::from(cd_offset),
        zip64,
    })
}

/// Locator and fixed ZIP64 record may sit just in front of a max-length comment.
const ZIP64_LOOKBACK: u64 = ZIP_EOCD_TAIL + LOC64_FIXED as u64 + EOCD64_FIXED as u64;

enum Zip64Status {
    Applied,
    /// The record is outside the bytes already held and the read budget is spent.
    NeedBudget,
}

fn zip64_earliest(file_len: u64) -> u64 {
    file_len.saturating_sub(ZIP64_LOOKBACK)
}

fn tail_bytes(tail: &[u8], window_start: u64, at: u64, len: usize) -> Option<&[u8]> {
    let rel = usize::try_from(at.checked_sub(window_start)?).ok()?;
    let end = rel.checked_add(len)?;
    tail.get(rel..end)
}

fn overlap(start: u64, end: u64, win_start: u64, win_end: u64) -> u64 {
    let lo = start.max(win_start);
    let hi = end.min(win_end);
    hi.saturating_sub(lo)
}

/// Copy `N` bytes from the tail when they were already read. Otherwise read
/// them once, or report [`Zip64Status::NeedBudget`] when the cap is spent.
fn copy_or_read<R: Read + Seek, const N: usize>(
    reader: &mut Reader<'_, R>,
    tail: &[u8],
    window_start: u64,
    at: u64,
) -> Result<Option<[u8; N]>, ZipFail> {
    if let Some(found) = tail_bytes(tail, window_start, at, N) {
        let mut buf = [0u8; N];
        buf.copy_from_slice(found);
        return Ok(Some(buf));
    }
    if (N as u64) > reader.left {
        return Ok(None);
    }
    let end = at.checked_add(N as u64).ok_or(ZipFail::Invalid)?;
    if end > reader.file_len {
        return Err(ZipFail::Truncated);
    }
    reader.seek_to(at)?;
    let mut buf = [0u8; N];
    reader.read_exact(&mut buf)?;
    Ok(Some(buf))
}

/// ZIP64 locator sits immediately before the EOCD. The record it points at
/// must start inside the same end-of-file window. Bytes already in `tail`
/// are not charged again.
fn apply_zip64<R: Read + Seek>(
    reader: &mut Reader<'_, R>,
    eocd: &mut Eocd,
    tail: &[u8],
    window_start: u64,
) -> Result<Zip64Status, ZipFail> {
    if !eocd.zip64 {
        return Ok(Zip64Status::Applied);
    }
    let loc_at = eocd
        .offset
        .checked_sub(LOC64_FIXED as u64)
        .ok_or(ZipFail::Invalid)?;
    let earliest = zip64_earliest(reader.file_len);
    if loc_at < earliest {
        return Err(ZipFail::Invalid);
    }
    let Some(loc) = copy_or_read::<_, LOC64_FIXED>(reader, tail, window_start, loc_at)? else {
        return Ok(Zip64Status::NeedBudget);
    };
    if u32_le(&loc, 0)? != LOC64_SIG {
        return Err(ZipFail::Invalid);
    }
    let loc_disk = u32_le(&loc, 4)?;
    let rec_at = u64_le(&loc, 8)?;
    let disks = u32_le(&loc, 16)?;
    if loc_disk != 0 || disks > 1 {
        return Err(ZipFail::Invalid);
    }
    let rec_fixed_end = rec_at
        .checked_add(EOCD64_FIXED as u64)
        .ok_or(ZipFail::Invalid)?;
    if rec_at < earliest || rec_fixed_end > loc_at {
        return Err(ZipFail::Invalid);
    }
    if rec_fixed_end > reader.file_len {
        return Err(ZipFail::Truncated);
    }
    let Some(rec) = copy_or_read::<_, EOCD64_FIXED>(reader, tail, window_start, rec_at)? else {
        return Ok(Zip64Status::NeedBudget);
    };
    if u32_le(&rec, 0)? != EOCD64_SIG {
        return Err(ZipFail::Invalid);
    }
    let rec_size = u64_le(&rec, 4)?;
    // Size excludes the signature and the size field itself.
    let rec_end = rec_at
        .checked_add(12)
        .and_then(|base| base.checked_add(rec_size))
        .ok_or(ZipFail::Invalid)?;
    if rec_size < 44 || rec_end > loc_at {
        return Err(ZipFail::Invalid);
    }
    if rec_end > reader.file_len {
        return Err(ZipFail::Truncated);
    }
    let disk = u32_le(&rec, 16)?;
    let cd_disk = u32_le(&rec, 20)?;
    if disk != 0 || cd_disk != 0 {
        return Err(ZipFail::Invalid);
    }
    eocd.disk = 0;
    eocd.cd_disk = 0;
    eocd.entries_here = u64_le(&rec, 24)?;
    eocd.entries = u64_le(&rec, 32)?;
    eocd.cd_size = u64_le(&rec, 40)?;
    eocd.cd_offset = u64_le(&rec, 48)?;
    eocd.zip64 = false;
    Ok(Zip64Status::Applied)
}

fn reject_spanned(eocd: &Eocd) -> Result<(), ZipFail> {
    if eocd.zip64 || eocd.disk != 0 || eocd.cd_disk != 0 || eocd.entries_here != eocd.entries {
        return Err(ZipFail::Invalid);
    }
    Ok(())
}

struct CdView {
    bytes: Vec<u8>,
    /// `false` when the byte cap cut the directory short of `declared_len`.
    complete: bool,
    declared_len: u64,
}

fn load_cd<R: Read + Seek>(
    reader: &mut Reader<'_, R>,
    eocd: &Eocd,
    tail: &[u8],
    window_start: u64,
) -> Result<CdView, ZipFail> {
    if eocd.cd_offset > reader.file_len {
        return Err(ZipFail::Truncated);
    }
    let cd_end = eocd
        .cd_offset
        .checked_add(eocd.cd_size)
        .ok_or(ZipFail::Invalid)?;
    if cd_end > reader.file_len {
        return Err(ZipFail::Truncated);
    }
    if cd_end > eocd.offset {
        return Err(ZipFail::Invalid);
    }
    let want = eocd.cd_size;
    let tail_len = u64::try_from(tail.len()).map_err(|_| ZipFail::Invalid)?;
    let window_end = window_start.saturating_add(tail_len);
    // The tail is a suffix of the file, so this is the part not already read.
    let already = overlap(eocd.cd_offset, cd_end, window_start, window_end);
    let fresh = want.saturating_sub(already);
    let take_fresh = fresh.min(reader.left);
    if take_fresh < fresh {
        let n = usize::try_from(take_fresh).map_err(|_| ZipFail::Invalid)?;
        let mut bytes = vec![0u8; n];
        if n > 0 {
            reader.seek_to(eocd.cd_offset)?;
            reader.read_exact(&mut bytes)?;
        }
        return Ok(CdView {
            bytes,
            complete: false,
            declared_len: want,
        });
    }
    let fresh_n = usize::try_from(fresh).map_err(|_| ZipFail::Invalid)?;
    let mut bytes = vec![0u8; fresh_n];
    if fresh_n > 0 {
        reader.seek_to(eocd.cd_offset)?;
        reader.read_exact(&mut bytes)?;
    }
    if already > 0 {
        let overlap_at = eocd.cd_offset.max(window_start);
        let n = usize::try_from(already).map_err(|_| ZipFail::Invalid)?;
        let slice = tail_bytes(tail, window_start, overlap_at, n).ok_or(ZipFail::Invalid)?;
        bytes.extend_from_slice(slice);
    }
    Ok(CdView {
        bytes,
        complete: true,
        declared_len: want,
    })
}

/// Unicode for CP437 bytes 0x80..=0xFF. Bytes below 0x80 are ASCII.
const CP437_HIGH: [char; 128] = [
    '\u{00C7}', '\u{00FC}', '\u{00E9}', '\u{00E2}', '\u{00E4}', '\u{00E0}', '\u{00E5}', '\u{00E7}',
    '\u{00EA}', '\u{00EB}', '\u{00E8}', '\u{00EF}', '\u{00EE}', '\u{00EC}', '\u{00C4}', '\u{00C5}',
    '\u{00C9}', '\u{00E6}', '\u{00C6}', '\u{00F4}', '\u{00F6}', '\u{00F2}', '\u{00FB}', '\u{00F9}',
    '\u{00FF}', '\u{00D6}', '\u{00DC}', '\u{00A2}', '\u{00A3}', '\u{00A5}', '\u{20A7}', '\u{0192}',
    '\u{00E1}', '\u{00ED}', '\u{00F3}', '\u{00FA}', '\u{00F1}', '\u{00D1}', '\u{00AA}', '\u{00BA}',
    '\u{00BF}', '\u{2310}', '\u{00AC}', '\u{00BD}', '\u{00BC}', '\u{00A1}', '\u{00AB}', '\u{00BB}',
    '\u{2591}', '\u{2592}', '\u{2593}', '\u{2502}', '\u{2524}', '\u{2561}', '\u{2562}', '\u{2556}',
    '\u{2555}', '\u{2563}', '\u{2551}', '\u{2557}', '\u{255D}', '\u{255C}', '\u{255B}', '\u{2510}',
    '\u{2514}', '\u{2534}', '\u{252C}', '\u{251C}', '\u{2500}', '\u{253C}', '\u{255E}', '\u{255F}',
    '\u{255A}', '\u{2554}', '\u{2569}', '\u{2566}', '\u{2560}', '\u{2550}', '\u{256C}', '\u{2567}',
    '\u{2568}', '\u{2564}', '\u{2565}', '\u{2559}', '\u{2558}', '\u{2552}', '\u{2553}', '\u{256B}',
    '\u{256A}', '\u{2518}', '\u{250C}', '\u{2588}', '\u{2584}', '\u{258C}', '\u{2590}', '\u{2580}',
    '\u{03B1}', '\u{00DF}', '\u{0393}', '\u{03C0}', '\u{03A3}', '\u{03C3}', '\u{00B5}', '\u{03C4}',
    '\u{03A6}', '\u{0398}', '\u{03A9}', '\u{03B4}', '\u{221E}', '\u{03C6}', '\u{03B5}', '\u{2229}',
    '\u{2261}', '\u{00B1}', '\u{2265}', '\u{2264}', '\u{2320}', '\u{2321}', '\u{00F7}', '\u{2248}',
    '\u{00B0}', '\u{2219}', '\u{00B7}', '\u{221A}', '\u{207F}', '\u{00B2}', '\u{25A0}', '\u{00A0}',
];

fn decode_name(raw: &[u8], utf8: bool, max_bytes: usize) -> String {
    let decoded = if utf8 {
        String::from_utf8_lossy(raw).into_owned()
    } else {
        raw.iter()
            .map(|byte| {
                if *byte < 0x80 {
                    char::from(*byte)
                } else {
                    CP437_HIGH[usize::from(*byte - 0x80)]
                }
            })
            .collect()
    };
    truncate_chars(decoded, max_bytes)
}

fn truncate_chars(mut text: String, max_bytes: usize) -> String {
    if text.len() <= max_bytes {
        return text;
    }
    let mut end = max_bytes.min(text.len());
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    text.truncate(end);
    text
}

fn entry_is_dir(name_ends_sep: bool, made_by: u16, attrs: u32) -> bool {
    if name_ends_sep {
        return true;
    }
    match made_by >> 8 {
        3 | 19 => (attrs >> 16) & 0o170000 == 0o040000,
        0 | 10 | 14 => attrs & 0x10 != 0,
        _ => false,
    }
}

enum Parsed {
    Entry {
        next: usize,
        entry: ZipEntry,
        damaged: bool,
    },
    /// Header does not fit in the loaded bytes but might fit in the full CD.
    NeedMore,
    /// Signature or lengths are not a central-directory header.
    Malformed,
}

fn parse_entry(cd: &[u8], at: usize, declared_len: u64, name_max: usize, file_len: u64) -> Parsed {
    let Some(head_end) = at.checked_add(CD_FIXED) else {
        return Parsed::Malformed;
    };
    let Some(head) = cd.get(at..head_end) else {
        return Parsed::NeedMore;
    };
    if u32_le(head, 0).ok() != Some(CD_SIG) {
        return Parsed::Malformed;
    }
    // Fixed 46-byte central-directory header. See APPNOTE 4.3.12.
    let made_by = u16_le(head, 4).unwrap_or(0);
    let flags = u16_le(head, 8).unwrap_or(0);
    let dos_time = u16_le(head, 12).unwrap_or(0);
    let dos_date = u16_le(head, 14).unwrap_or(0);
    let comp_size = u32_le(head, 20).unwrap_or(0);
    let uncomp_size = u32_le(head, 24).unwrap_or(0);
    let name_len = usize::from(u16_le(head, 28).unwrap_or(0));
    let extra_len = usize::from(u16_le(head, 30).unwrap_or(0));
    let comment_len = usize::from(u16_le(head, 32).unwrap_or(0));
    let disk = u16_le(head, 34).unwrap_or(0);
    let attrs = u32_le(head, 38).unwrap_or(0);
    let local_off = u32_le(head, 42).unwrap_or(0);
    let Some(tail) = name_len
        .checked_add(extra_len)
        .and_then(|n| n.checked_add(comment_len))
    else {
        return Parsed::Malformed;
    };
    let Some(next) = at.checked_add(CD_FIXED).and_then(|n| n.checked_add(tail)) else {
        return Parsed::Malformed;
    };
    if u64::try_from(next).ok().is_none_or(|n| n > declared_len) {
        return Parsed::Malformed;
    }
    if next > cd.len() {
        return Parsed::NeedMore;
    }
    let name_bytes = &cd[at + CD_FIXED..at + CD_FIXED + name_len];
    let extra_at = at + CD_FIXED + name_len;
    let extra = &cd[extra_at..extra_at + extra_len];
    let (size, local, extra_bad) = zip64_sizes(extra, uncomp_size, comp_size, local_off, disk);
    let damaged = extra_bad || local >= file_len;
    let ends_sep = name_bytes.last().is_some_and(|b| *b == b'/' || *b == b'\\');
    let keep = name_len.min(name_max);
    let entry = ZipEntry {
        name: decode_name(&name_bytes[..keep], flags & (1u16 << 11) != 0, name_max),
        is_dir: entry_is_dir(ends_sep, made_by, attrs),
        uncompressed_size: size,
        modified: civil_from_dos(dos_date, dos_time),
    };
    Parsed::Entry {
        next,
        entry,
        damaged,
    }
}

/// Uncompressed size and local-header offset, applying a ZIP64 extra field
/// only for the words that are the 0xFFFF/0xFFFFFFFF sentinel.
fn zip64_sizes(
    extra: &[u8],
    uncomp: u32,
    comp: u32,
    offset: u32,
    disk: u16,
) -> (Option<u64>, u64, bool) {
    let mut size = if uncomp == u32::MAX {
        None
    } else {
        Some(u64::from(uncomp))
    };
    let mut local = u64::from(offset);
    if uncomp != u32::MAX && comp != u32::MAX && offset != u32::MAX && disk != u16::MAX {
        return (size, local, false);
    }
    let mut i = 0;
    while i + 4 <= extra.len() {
        let Ok(id) = u16_le(extra, i) else {
            return (size, local, true);
        };
        let Ok(sz) = u16_le(extra, i + 2) else {
            return (size, local, true);
        };
        let sz = usize::from(sz);
        let data = i + 4;
        let Some(end) = data.checked_add(sz) else {
            return (size, local, true);
        };
        if end > extra.len() {
            return (size, local, true);
        }
        if id == ZIP64_EXTRA_ID {
            let mut p = data;
            let take = |p: &mut usize, n: usize| -> Option<usize> {
                let next = p.checked_add(n)?;
                if next > end {
                    return None;
                }
                let at = *p;
                *p = next;
                Some(at)
            };
            if uncomp == u32::MAX {
                let Some(at) = take(&mut p, 8) else {
                    return (None, local, true);
                };
                size = u64_le(extra, at).ok();
            }
            if comp == u32::MAX && take(&mut p, 8).is_none() {
                return (size, local, true);
            }
            if offset == u32::MAX {
                let Some(at) = take(&mut p, 8) else {
                    return (size, local, true);
                };
                local = u64_le(extra, at).unwrap_or(u64::MAX);
            }
            if disk == u16::MAX && take(&mut p, 4).is_none() {
                return (size, local, true);
            }
            let bad =
                (uncomp == u32::MAX && size.is_none()) || (offset == u32::MAX && local == u64::MAX);
            return (size, local, bad);
        }
        i = end;
    }
    let bad = uncomp == u32::MAX || offset == u32::MAX;
    (size, local, bad)
}

fn stopped(reason: StopReason, damaged: bool, yielded: u64) -> ZipWalk {
    ZipWalk {
        end: ZipEnd::Stopped { reason, damaged },
        yielded,
    }
}

fn finished(damaged: bool, yielded: u64) -> ZipWalk {
    ZipWalk {
        end: ZipEnd::Finished { damaged },
        yielded,
    }
}

fn walk_loaded<F>(
    cd: &CdView,
    limits: &ZipLimits,
    file_len: u64,
    declared: u64,
    visit: &mut F,
) -> Result<ZipWalk, ZipFail>
where
    F: FnMut(ZipEntry) -> WalkControl,
{
    let started = Instant::now();
    let mut at = 0usize;
    let mut index = 0u64;
    let mut yielded = 0u64;
    let mut damaged = false;
    loop {
        if index >= declared {
            let consumed = u64::try_from(at).ok();
            if consumed != Some(cd.declared_len) {
                if !cd.complete {
                    return Ok(stopped(StopReason::Bytes, damaged, yielded));
                }
                damaged = true;
            }
            return Ok(finished(damaged, yielded));
        }
        if at >= cd.bytes.len() {
            return Ok(if cd.complete {
                finished(true, yielded)
            } else {
                stopped(StopReason::Bytes, damaged, yielded)
            });
        }
        if index >= limits.max_entries {
            return Ok(stopped(StopReason::Entries, damaged, yielded));
        }
        if limits
            .time_budget
            .is_some_and(|budget| started.elapsed() >= budget)
        {
            return Ok(stopped(StopReason::Timeout, damaged, yielded));
        }
        match parse_entry(
            &cd.bytes,
            at,
            cd.declared_len,
            limits.name_max_bytes,
            file_len,
        ) {
            Parsed::Malformed => return Ok(finished(true, yielded)),
            Parsed::NeedMore => {
                return Ok(if cd.complete {
                    finished(true, yielded)
                } else {
                    stopped(StopReason::Bytes, true, yielded)
                });
            }
            Parsed::Entry {
                next,
                entry,
                damaged: bad,
            } => {
                damaged |= bad;
                at = next;
                index += 1;
                yielded += 1;
                match visit(entry) {
                    WalkControl::KeepGoing => {}
                    WalkControl::Cancel => return Err(ZipFail::Cancelled),
                    WalkControl::StopTimeout => {
                        return Ok(stopped(StopReason::Timeout, damaged, yielded));
                    }
                    WalkControl::StopScan => {
                        return Ok(stopped(StopReason::Scan, damaged, yielded))
                    }
                }
            }
        }
    }
}

/// Walk the central directory of an untrusted zip.
///
/// `visit` is called once per entry, in archive order, before the next
/// header is read. Returning [`WalkControl::Cancel`] fails the walk.
/// [`WalkControl::StopTimeout`] and [`WalkControl::StopScan`] end it with
/// [`ZipEnd::Stopped`]. A [`ZipLimits::time_budget`] is checked at the start
/// of each entry as well.
pub fn walk_central_directory<R, F>(
    reader: &mut R,
    limits: &ZipLimits,
    mut visit: F,
) -> Result<ZipWalk, ZipFail>
where
    R: Read + Seek,
    F: FnMut(ZipEntry) -> WalkControl,
{
    let limits = limits.clamped();
    let mut reader = Reader::open(reader, limits.max_read_bytes)?;
    if reader.file_len < EOCD_FIXED as u64 {
        return Err(ZipFail::Truncated);
    }
    let tail_n = ZIP_EOCD_TAIL.min(reader.file_len).min(reader.left);
    let tail = reader.take_tail(tail_n)?;
    let window_start = reader.file_len - u64::try_from(tail.len()).map_err(|_| ZipFail::Invalid)?;
    let mut eocd = find_eocd(&tail, window_start)?;
    match apply_zip64(&mut reader, &mut eocd, &tail, window_start)? {
        Zip64Status::NeedBudget => return Ok(stopped(StopReason::Bytes, false, 0)),
        Zip64Status::Applied => {}
    }
    reject_spanned(&eocd)?;
    let cd = load_cd(&mut reader, &eocd, &tail, window_start)?;
    walk_loaded(&cd, &limits, reader.file_len, eocd.entries, &mut visit)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;
    use std::time::Duration;

    const DOS_TIME: u16 = (13 << 11) | (45 << 5);
    const DOS_DATE: u16 = ((2024 - 1980) << 9) | (6 << 5) | 15;

    fn walk_with<F>(bytes: &[u8], limits: ZipLimits, visit: F) -> Result<ZipWalk, ZipFail>
    where
        F: FnMut(ZipEntry) -> WalkControl,
    {
        let mut cur = Cursor::new(bytes);
        walk_central_directory(&mut cur, &limits, visit)
    }

    fn collect(bytes: &[u8], limits: ZipLimits) -> (Result<ZipWalk, ZipFail>, Vec<ZipEntry>) {
        let mut found = Vec::new();
        let end = walk_with(bytes, limits, |entry| {
            found.push(entry);
            WalkControl::KeepGoing
        });
        (end, found)
    }

    struct Member {
        name: Vec<u8>,
        data: Vec<u8>,
        flags: u16,
        made_by: u16,
        attrs: u32,
    }

    fn file(name: &[u8], data: &[u8]) -> Member {
        Member {
            name: name.to_vec(),
            data: data.to_vec(),
            flags: 0,
            made_by: 20,
            attrs: 0,
        }
    }

    fn build(members: &[Member]) -> Vec<u8> {
        let mut local = Vec::new();
        let mut cd = Vec::new();
        for member in members {
            let offset = u32::try_from(local.len()).unwrap();
            local.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
            local.extend_from_slice(&20u16.to_le_bytes());
            local.extend_from_slice(&member.flags.to_le_bytes());
            local.extend_from_slice(&0u16.to_le_bytes());
            local.extend_from_slice(&DOS_TIME.to_le_bytes());
            local.extend_from_slice(&DOS_DATE.to_le_bytes());
            local.extend_from_slice(&0u32.to_le_bytes());
            let size = u32::try_from(member.data.len()).unwrap();
            local.extend_from_slice(&size.to_le_bytes());
            local.extend_from_slice(&size.to_le_bytes());
            local.extend_from_slice(&u16::try_from(member.name.len()).unwrap().to_le_bytes());
            local.extend_from_slice(&0u16.to_le_bytes());
            local.extend_from_slice(&member.name);
            local.extend_from_slice(&member.data);

            cd.extend_from_slice(&CD_SIG.to_le_bytes());
            cd.extend_from_slice(&member.made_by.to_le_bytes());
            cd.extend_from_slice(&20u16.to_le_bytes());
            cd.extend_from_slice(&member.flags.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&DOS_TIME.to_le_bytes());
            cd.extend_from_slice(&DOS_DATE.to_le_bytes());
            cd.extend_from_slice(&0u32.to_le_bytes());
            cd.extend_from_slice(&size.to_le_bytes());
            cd.extend_from_slice(&size.to_le_bytes());
            cd.extend_from_slice(&u16::try_from(member.name.len()).unwrap().to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&member.attrs.to_le_bytes());
            cd.extend_from_slice(&offset.to_le_bytes());
            cd.extend_from_slice(&member.name);
        }
        let cd_off = u32::try_from(local.len()).unwrap();
        let cd_size = u32::try_from(cd.len()).unwrap();
        let count = u16::try_from(members.len()).unwrap();
        let mut out = local;
        out.extend(cd);
        out.extend_from_slice(&EOCD_SIG.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&count.to_le_bytes());
        out.extend_from_slice(&count.to_le_bytes());
        out.extend_from_slice(&cd_size.to_le_bytes());
        out.extend_from_slice(&cd_off.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out
    }

    fn sample() -> Vec<u8> {
        build(&[file(b"a.txt", b"hi"), file(b"sub/", b"")])
    }

    #[test]
    fn reads_names_sizes_and_dos_time() {
        let (end, entries) = collect(&sample(), ZipLimits::default());
        let end = end.unwrap();
        assert_eq!(end.end, ZipEnd::Finished { damaged: false });
        assert_eq!(end.yielded, 2);
        assert_eq!(entries[0].name, "a.txt");
        assert!(!entries[0].is_dir);
        assert_eq!(entries[0].uncompressed_size, Some(2));
        assert_eq!(
            entries[0].modified,
            Some(CivilTime {
                year: 2024,
                month: 6,
                day: 15,
                hour: 13,
                minute: 45,
            })
        );
        assert!(entries[1].is_dir);
        assert_eq!(entries[1].name, "sub/");
    }

    #[test]
    fn empty_zip_finishes_clean() {
        let (end, entries) = collect(&build(&[]), ZipLimits::default());
        assert_eq!(end.unwrap().end, ZipEnd::Finished { damaged: false });
        assert!(entries.is_empty());
    }

    #[test]
    fn decodes_utf8_flag_and_cp437() {
        let mut utf8 = file("héllo.txt".as_bytes(), b"x");
        utf8.flags = 1 << 11;
        let cp = file(&[0x82], b"x");
        let (_, entries) = collect(&build(&[utf8, cp]), ZipLimits::default());
        assert_eq!(entries[0].name, "héllo.txt");
        assert_eq!(entries[1].name, "é");
    }

    #[test]
    fn name_is_cut_on_a_char_boundary() {
        let limits = ZipLimits {
            name_max_bytes: 4,
            ..ZipLimits::default()
        };
        let (_, entries) = collect(&build(&[file(b"abcdefghij", b"x")]), limits);
        assert_eq!(entries[0].name, "abcd");
    }

    #[test]
    fn lossy_utf8_does_not_panic() {
        let mut flagged = file(&[0xff, 0xfe], b"x");
        flagged.flags = 1 << 11;
        let (end, entries) = collect(&build(&[flagged]), ZipLimits::default());
        assert_eq!(end.unwrap().end, ZipEnd::Finished { damaged: false });
        assert!(entries[0].name.contains('\u{FFFD}'));
    }

    #[test]
    fn callback_cancel_timeout_and_scan() {
        let bytes = sample();
        let err = walk_with(&bytes, ZipLimits::default(), |_| WalkControl::Cancel).unwrap_err();
        assert_eq!(err, ZipFail::Cancelled);
        let end = walk_with(&bytes, ZipLimits::default(), |_| WalkControl::StopTimeout).unwrap();
        assert_eq!(
            end.end,
            ZipEnd::Stopped {
                reason: StopReason::Timeout,
                damaged: false,
            }
        );
        let end = walk_with(&bytes, ZipLimits::default(), |_| WalkControl::StopScan).unwrap();
        assert_eq!(end.yielded, 1);
        assert!(matches!(
            end.end,
            ZipEnd::Stopped {
                reason: StopReason::Scan,
                ..
            }
        ));
    }

    #[test]
    fn entry_cap_and_zero_time_budget_stop() {
        let bytes = sample();
        let capped = ZipLimits {
            max_entries: 1,
            ..ZipLimits::default()
        };
        let end = walk_with(&bytes, capped, |_| WalkControl::KeepGoing).unwrap();
        assert_eq!(end.yielded, 1);
        assert_eq!(
            end.end,
            ZipEnd::Stopped {
                reason: StopReason::Entries,
                damaged: false,
            }
        );
        let timed = ZipLimits {
            time_budget: Some(Duration::ZERO),
            ..ZipLimits::default()
        };
        let end = walk_with(&bytes, timed, |_| WalkControl::KeepGoing).unwrap();
        assert_eq!(end.yielded, 0);
        assert!(matches!(
            end.end,
            ZipEnd::Stopped {
                reason: StopReason::Timeout,
                ..
            }
        ));
    }

    #[test]
    fn byte_budget_stops_before_the_directory() {
        let limits = ZipLimits {
            max_read_bytes: EOCD_FIXED as u64,
            ..ZipLimits::default()
        };
        let end = walk_with(&sample(), limits, |_| WalkControl::KeepGoing).unwrap();
        assert_eq!(end.yielded, 0);
        assert_eq!(
            end.end,
            ZipEnd::Stopped {
                reason: StopReason::Bytes,
                damaged: false,
            }
        );
    }

    #[test]
    fn clamped_limits_stay_inside_the_hard_caps() {
        let raised = ZipLimits {
            max_entries: u64::MAX,
            max_read_bytes: u64::MAX,
            name_max_bytes: 10_000,
            time_budget: Some(Duration::from_secs(30)),
        };
        let caps = raised.clamped();
        assert_eq!(caps.max_entries, ZIP_MAX_ENTRIES);
        assert_eq!(caps.max_read_bytes, ZIP_MAX_READ_BYTES);
        assert_eq!(caps.name_max_bytes, ZIP_NAME_MAX);
        assert_eq!(caps.time_budget, Some(LIST_TIME_BUDGET));
        let floor = ZipLimits {
            max_entries: 0,
            max_read_bytes: 0,
            name_max_bytes: 0,
            time_budget: None,
        }
        .clamped();
        assert_eq!(floor.max_entries, 1);
        assert_eq!(floor.max_read_bytes, EOCD_FIXED as u64);
        assert_eq!(floor.name_max_bytes, 1);
        assert_eq!(floor.time_budget, None);
    }

    fn patch_counts(zip: &mut [u8], count: u16) {
        let at = zip.len() - EOCD_FIXED + 8;
        zip[at..at + 2].copy_from_slice(&count.to_le_bytes());
        zip[at + 2..at + 4].copy_from_slice(&count.to_le_bytes());
    }

    #[test]
    fn sentinel_entry_count_without_zip64_is_rejected() {
        let mut zip = build(&[file(b"a.txt", b"hi")]);
        patch_counts(&mut zip, u16::MAX);
        let err = walk_with(&zip, ZipLimits::default(), |_| WalkControl::KeepGoing).unwrap_err();
        assert_eq!(err, ZipFail::Invalid);
    }

    #[test]
    fn declared_count_past_the_directory_is_damaged() {
        let mut zip = build(&[file(b"a.txt", b"hi")]);
        patch_counts(&mut zip, 1_000);
        let (end, entries) = collect(&zip, ZipLimits::default());
        let end = end.unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(end.end, ZipEnd::Finished { damaged: true });
    }

    fn as_zip64(mut zip: Vec<u8>, entries: u64, cd_size: u64, cd_offset: u64) -> Vec<u8> {
        zip.truncate(zip.len() - EOCD_FIXED);
        let rec_at = u64::try_from(zip.len()).unwrap();
        zip.extend_from_slice(&EOCD64_SIG.to_le_bytes());
        zip.extend_from_slice(&44u64.to_le_bytes());
        zip.extend_from_slice(&45u16.to_le_bytes());
        zip.extend_from_slice(&45u16.to_le_bytes());
        zip.extend_from_slice(&0u32.to_le_bytes());
        zip.extend_from_slice(&0u32.to_le_bytes());
        zip.extend_from_slice(&entries.to_le_bytes());
        zip.extend_from_slice(&entries.to_le_bytes());
        zip.extend_from_slice(&cd_size.to_le_bytes());
        zip.extend_from_slice(&cd_offset.to_le_bytes());
        zip.extend_from_slice(&LOC64_SIG.to_le_bytes());
        zip.extend_from_slice(&0u32.to_le_bytes());
        zip.extend_from_slice(&rec_at.to_le_bytes());
        zip.extend_from_slice(&1u32.to_le_bytes());
        zip.extend_from_slice(&EOCD_SIG.to_le_bytes());
        for _ in 0..4 {
            zip.extend_from_slice(&u16::MAX.to_le_bytes());
        }
        zip.extend_from_slice(&u32::MAX.to_le_bytes());
        zip.extend_from_slice(&u32::MAX.to_le_bytes());
        zip.extend_from_slice(&0u16.to_le_bytes());
        zip
    }

    fn cd_fields(zip: &[u8]) -> (u64, u64) {
        let at = zip.len() - EOCD_FIXED;
        let size = u32::from_le_bytes(zip[at + 12..at + 16].try_into().unwrap());
        let off = u32::from_le_bytes(zip[at + 16..at + 20].try_into().unwrap());
        (u64::from(size), u64::from(off))
    }

    #[test]
    fn zip64_huge_count_does_not_allocate_or_loop() {
        let plain = build(&[file(b"a.txt", b"hi")]);
        let (size, off) = cd_fields(&plain);
        let zip = as_zip64(plain, u64::MAX, size, off);
        let (end, entries) = collect(&zip, ZipLimits::default());
        let end = end.unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].name, "a.txt");
        assert_eq!(end.end, ZipEnd::Finished { damaged: true });
    }

    #[test]
    fn zip64_cd_past_eof_and_overflowing_size_are_errors() {
        let plain = build(&[file(b"a.txt", b"hi")]);
        let (size, _) = cd_fields(&plain);
        let past = as_zip64(plain.clone(), 1, size, u64::MAX);
        assert_eq!(
            walk_with(&past, ZipLimits::default(), |_| WalkControl::KeepGoing).unwrap_err(),
            ZipFail::Truncated
        );
        let huge = as_zip64(plain, 1, u64::MAX, 0);
        assert!(walk_with(&huge, ZipLimits::default(), |_| WalkControl::KeepGoing).is_err());
    }

    #[test]
    fn classic_cd_offset_past_eof_is_truncated() {
        let mut zip = build(&[file(b"a.txt", b"hi")]);
        let at = zip.len() - EOCD_FIXED + 16;
        zip[at..at + 4].copy_from_slice(&0x00FF_0000u32.to_le_bytes());
        assert_eq!(
            walk_with(&zip, ZipLimits::default(), |_| WalkControl::KeepGoing).unwrap_err(),
            ZipFail::Truncated
        );
    }

    #[test]
    fn garbage_and_every_truncation_prefix_fail() {
        for bytes in [
            vec![0u8; 64],
            vec![0xff; 80],
            b"this is not a zip file, really!!".to_vec(),
        ] {
            assert!(walk_with(&bytes, ZipLimits::default(), |_| WalkControl::KeepGoing).is_err());
        }
        let full = sample();
        for n in 0..full.len() {
            let result = walk_with(&full[..n], ZipLimits::default(), |_| WalkControl::KeepGoing);
            assert!(result.is_err(), "prefix {n} parsed");
        }
    }

    #[test]
    fn unix_directory_attribute_without_a_slash() {
        let mut member = file(b"folder", b"");
        member.made_by = (3 << 8) | 30;
        member.attrs = 0o040755 << 16;
        let (_, entries) = collect(&build(&[member]), ZipLimits::default());
        assert!(entries[0].is_dir);
    }

    #[test]
    fn budget_that_covers_the_file_once_still_lists_it() {
        for bytes in [sample(), {
            let plain = build(&[file(b"a.txt", b"hi")]);
            let (size, off) = cd_fields(&plain);
            as_zip64(plain, 1, size, off)
        }] {
            let limits = ZipLimits {
                max_read_bytes: u64::try_from(bytes.len()).unwrap(),
                ..ZipLimits::default()
            };
            let (end, entries) = collect(&bytes, limits);
            let end = end.unwrap();
            assert_eq!(end.end, ZipEnd::Finished { damaged: false }, "{end:?}");
            assert_eq!(
                entries.len(),
                if bytes.len() == sample().len() { 2 } else { 1 }
            );
        }
    }

    #[test]
    fn huge_uncompressed_size_is_stored_not_allocated() {
        let mut zip = build(&[file(b"a.txt", b"hi")]);
        let (_, cd_off) = cd_fields(&zip);
        let at = usize::try_from(cd_off).unwrap() + 24;
        zip[at..at + 4].copy_from_slice(&0x7FFF_FFFFu32.to_le_bytes());
        let (end, entries) = collect(&zip, ZipLimits::default());
        assert_eq!(end.unwrap().end, ZipEnd::Finished { damaged: false });
        assert_eq!(entries[0].uncompressed_size, Some(0x7FFF_FFFF));
    }

    #[test]
    fn local_offset_at_eof_marks_the_archive_damaged() {
        let mut zip = build(&[file(b"a.txt", b"hi")]);
        let (_, cd_off) = cd_fields(&zip);
        let at = usize::try_from(cd_off).unwrap() + 42;
        let end_off = u32::try_from(zip.len()).unwrap();
        zip[at..at + 4].copy_from_slice(&end_off.to_le_bytes());
        let (end, entries) = collect(&zip, ZipLimits::default());
        assert_eq!(entries[0].name, "a.txt");
        assert_eq!(end.unwrap().end, ZipEnd::Finished { damaged: true });
    }

    #[test]
    fn random_garbage_and_flipped_bytes_do_not_panic() {
        let base = sample();
        for index in 0..base.len() {
            let mut bytes = base.clone();
            bytes[index] ^= 0xFF;
            let _ = walk_with(&bytes, ZipLimits::default(), |_| WalkControl::KeepGoing);
        }
        let mut state = 0xA5A5_1234u32;
        for len in 0..128 {
            let mut bytes = vec![0u8; len];
            for byte in &mut bytes {
                state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                *byte = (state >> 24) as u8;
            }
            let _ = walk_with(&bytes, ZipLimits::default(), |_| WalkControl::KeepGoing);
        }
    }

    #[test]
    fn zip64_record_before_the_eocd_window_is_rejected() {
        let plain = build(&[file(b"a.txt", b"hi")]);
        let (size, off) = cd_fields(&plain);
        let zip = as_zip64(plain, 1, size, off);
        let pad = usize::try_from(ZIP64_LOOKBACK).unwrap() + 64;
        let mut padded = vec![0u8; pad];
        padded[0..4].copy_from_slice(&EOCD64_SIG.to_le_bytes());
        padded[4..12].copy_from_slice(&44u64.to_le_bytes());
        padded.extend_from_slice(&zip);
        let loc_at = padded.len() - EOCD_FIXED - LOC64_FIXED;
        padded[loc_at + 8..loc_at + 16].copy_from_slice(&0u64.to_le_bytes());
        assert_eq!(
            walk_with(&padded, ZipLimits::default(), |_| WalkControl::KeepGoing).unwrap_err(),
            ZipFail::Invalid
        );
    }
}
