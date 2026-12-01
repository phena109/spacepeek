use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use crate::image_preview::{
    decode_image, sniff_image, DecodedImage, ImageError, ImageFormat, ImageLimits,
};
use crate::listing::{
    format_listing_details, format_listing_text, list_directory, list_zip, listing_header,
    ElapsedClock, ListError, ListLimits, ListOutcome,
};
use crate::markdown::{is_markdown_path, render_markdown, should_render_markdown};
use crate::pdf::{extensionless_pdf, gate_pdf_file, is_pdf_path, PdfError, PdfGate, PdfLimits};
use crate::svg::{is_svg_path, render_svg, sniff_svg, SvgError, SvgLimits, SVG_SNIFF_BYTES};
use crate::zip_cd::ZipFail;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeniedKind {
    /// Raster image. Later preview work can match this without a second list.
    Image,
    /// Executable, archive, document, media, or other container.
    Binary,
}

/// How many entries a directory listing produced.
///
/// [`DirectoryCount::Capped`] means the listing stopped after [`DIRECTORY_COUNT_CAP`]
/// so a huge folder cannot be walked without a bound.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DirectoryCount {
    Exact(u64),
    Capped,
}

/// Stop counting directory entries after this many. One extra entry is read
/// so an exact cap and "cap+" stay distinct.
pub const DIRECTORY_COUNT_CAP: u64 = 10_000;

/// Cheap facts for a file that cannot be previewed.
///
/// Nothing here is file contents. A missing field is left out of
/// [`format_quick_info`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct QuickInfo {
    /// Shell type name, or an extension fallback such as `ZIP file`.
    pub type_name: Option<String>,
    pub size_bytes: Option<u64>,
    /// Local date and time, already formatted for display.
    pub modified: Option<String>,
}

/// `Size: 1.2 MB (1,234,567 bytes)`. The compact size and the exact byte
/// count both come from the existing formatters.
pub fn format_size_line(bytes: u64) -> String {
    let exact = if bytes == 1 {
        "1 byte".to_string()
    } else {
        format!("{} bytes", format_grouped(bytes))
    };
    format!("{} ({exact})", format_compact_size(bytes))
}

/// Type, size, and modified lines. Empty when every field is missing.
///
/// Lines are separated with CRLF so `DrawTextW` breaks them.
pub fn format_quick_info(info: &QuickInfo) -> String {
    let mut lines = Vec::new();
    if let Some(type_name) = trimmed(info.type_name.as_deref()) {
        lines.push(format!("Type: {type_name}"));
    }
    if let Some(bytes) = info.size_bytes {
        lines.push(format!("Size: {}", format_size_line(bytes)));
    }
    if let Some(modified) = trimmed(info.modified.as_deref()) {
        lines.push(format!("Modified: {modified}"));
    }
    lines.join("\r\n")
}

/// `message`, then a blank line and [`format_quick_info`], when that has lines.
pub fn message_with_quick_info(message: &str, info: &QuickInfo) -> String {
    let extra = format_quick_info(info);
    if extra.is_empty() {
        message.to_string()
    } else {
        format!("{message}\r\n\r\n{extra}")
    }
}

/// `ZIP file` from `zip` or `.zip`. An empty extension is `None`.
pub fn fallback_type_name(extension: &str) -> Option<String> {
    let ext = extension.trim().trim_start_matches('.');
    if ext.is_empty() {
        None
    } else {
        Some(format!("{} file", ext.to_ascii_uppercase()))
    }
}

fn trimmed(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|text| !text.is_empty())
}

#[derive(Debug)]
pub enum PreviewError {
    /// Content sniff failed (NUL or invalid UTF-8 in the sniff window).
    Binary {
        info: QuickInfo,
    },
    /// Extension is on the deny-list. The kind says which family it is.
    Denied {
        kind: DeniedKind,
        info: QuickInfo,
    },
    /// A directory. `count` is omitted when the entries could not be read.
    Directory {
        count: Option<DirectoryCount>,
    },
    /// Zero-byte file. Distinct from a preview that has not loaded yet.
    Empty,
    Cancelled,
    Io(std::io::Error),
    /// `.lnk` shortcut. `target` is the stored path when it could be read
    /// without searching or showing UI. Resolution itself is Win32 glue.
    Shortcut {
        target: Option<String>,
    },
    /// An image that could not be shown. The inner error is the sentence.
    Image(ImageError),
    /// An SVG that could not be shown. Uses the unsupported-file view
    /// (quick info and the shell icon) with a short reason.
    Svg {
        error: SvgError,
        info: QuickInfo,
    },
    /// A PDF. [`PdfError::Rendering`] is the icon placeholder while the
    /// first page renders. Other variants keep that icon and say why.
    Pdf {
        error: PdfError,
        info: QuickInfo,
    },
    /// A `.zip` that produced no listing. The icon view explains why.
    Zip {
        fail: ZipListFail,
        info: QuickInfo,
    },
}

/// Why a zip preview fell back to the icon instead of a name list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ZipListFail {
    /// No central directory, or the records do not fit the file.
    Damaged,
    /// The time budget expired before any name was kept.
    TimedOut,
    /// The archive could not be read.
    Unreadable,
}

impl PartialEq for PreviewError {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (PreviewError::Io(a), PreviewError::Io(b)) => {
                a.kind() == b.kind() && a.to_string() == b.to_string()
            }
            (
                PreviewError::Denied { kind: a, info: ia },
                PreviewError::Denied { kind: b, info: ib },
            ) => a == b && ia == ib,
            (PreviewError::Directory { count: a }, PreviewError::Directory { count: b }) => a == b,
            (PreviewError::Shortcut { target: a }, PreviewError::Shortcut { target: b }) => a == b,
            (PreviewError::Image(a), PreviewError::Image(b)) => a == b,
            (
                PreviewError::Svg { error: a, info: ia },
                PreviewError::Svg { error: b, info: ib },
            ) => a == b && ia == ib,
            (
                PreviewError::Pdf { error: a, info: ia },
                PreviewError::Pdf { error: b, info: ib },
            ) => a == b && ia == ib,
            (PreviewError::Zip { fail: a, info: ia }, PreviewError::Zip { fail: b, info: ib }) => {
                a == b && ia == ib
            }
            (PreviewError::Binary { info: a }, PreviewError::Binary { info: b }) => a == b,
            (PreviewError::Empty, PreviewError::Empty)
            | (PreviewError::Cancelled, PreviewError::Cancelled) => true,
            _ => false,
        }
    }
}

impl Eq for PreviewError {}

impl std::fmt::Display for PreviewError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PreviewError::Binary { .. } => write!(f, "file looks binary"),
            PreviewError::Denied {
                kind: DeniedKind::Image,
                ..
            } => write!(f, "image file"),
            PreviewError::Denied {
                kind: DeniedKind::Binary,
                ..
            } => write!(f, "unsupported file type"),
            PreviewError::Directory { .. } => write!(f, "is a directory"),
            PreviewError::Empty => write!(f, "empty file"),
            PreviewError::Cancelled => write!(f, "cancelled"),
            PreviewError::Io(e) => write!(f, "io error: {e}"),
            PreviewError::Shortcut { .. } => write!(f, "shortcut"),
            PreviewError::Image(err) => write!(f, "{err}"),
            PreviewError::Svg { error, .. } => write!(f, "{error}"),
            PreviewError::Pdf { error, .. } => write!(f, "{error}"),
            PreviewError::Zip { fail, .. } => write!(f, "{fail}"),
        }
    }
}

impl std::fmt::Display for ZipListFail {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ZipListFail::Damaged => write!(f, "zip looks damaged"),
            ZipListFail::TimedOut => write!(f, "listing timed out"),
            ZipListFail::Unreadable => write!(f, "zip can't be read"),
        }
    }
}

impl PreviewError {
    /// Sentence for a person, including the file name where it helps.
    ///
    /// [`Display`] stays the short technical form. Callers that draw the
    /// preview use this instead.
    pub fn user_message(&self, file_name: &str) -> String {
        let name = display_name(file_name);
        match self {
            PreviewError::Binary { .. } => format!("{name} doesn't look like text"),
            PreviewError::Denied { .. } => {
                format!("{name} can't be previewed — this file type isn't supported yet")
            }
            PreviewError::Directory { count } => format_directory_message(name, *count),
            PreviewError::Empty => "This file is empty".to_string(),
            PreviewError::Cancelled => "Preview cancelled".to_string(),
            PreviewError::Shortcut {
                target: Some(target),
            } if !target.trim().is_empty() => {
                format!("Shortcut to {target}")
            }
            PreviewError::Shortcut { .. } => {
                "Shortcut — previewing shortcuts isn't supported yet".to_string()
            }
            PreviewError::Io(err) => io_user_message(name, err),
            PreviewError::Image(err) => err.user_message(),
            PreviewError::Svg { error, .. } => error.user_message(name),
            PreviewError::Pdf { error, .. } => error.user_message(name),
            PreviewError::Zip { fail, .. } => match fail {
                ZipListFail::Damaged => format!("{name} looks damaged or isn't a valid ZIP"),
                ZipListFail::TimedOut => format!("Listing {name} timed out"),
                ZipListFail::Unreadable => format!("{name} can't be read"),
            },
        }
    }

    /// Short second line for the header. The centred body uses [`Self::user_message`].
    pub fn header_status(&self) -> String {
        match self {
            PreviewError::Binary { .. } => "Not text".to_string(),
            PreviewError::Denied { .. } => "Not supported".to_string(),
            PreviewError::Directory { count } => match count {
                Some(count) => format_directory_count(*count),
                None => "Folder".to_string(),
            },
            PreviewError::Empty => format_compact_size(0),
            PreviewError::Cancelled => "Cancelled".to_string(),
            PreviewError::Shortcut { .. } => "Shortcut".to_string(),
            PreviewError::Io(err) => io_header_status(err).to_string(),
            PreviewError::Image(err) => err.header_status(),
            PreviewError::Svg { error, .. } => error.header_status(),
            PreviewError::Pdf { error, .. } => error.header_status(),
            PreviewError::Zip { fail, .. } => match fail {
                ZipListFail::Damaged => "Not a ZIP".to_string(),
                ZipListFail::TimedOut => "Timed out".to_string(),
                ZipListFail::Unreadable => "Can't read".to_string(),
            },
        }
    }

    /// Sniff failure before quick info has been filled in.
    pub fn binary() -> Self {
        Self::Binary {
            info: QuickInfo::default(),
        }
    }

    /// Deny-list failure before quick info has been filled in.
    pub fn denied(kind: DeniedKind) -> Self {
        Self::Denied {
            kind,
            info: QuickInfo::default(),
        }
    }

    /// Type, size, and modified time for the two "can't preview this" outcomes.
    pub fn quick_info(&self) -> Option<&QuickInfo> {
        match self {
            PreviewError::Binary { info }
            | PreviewError::Denied { info, .. }
            | PreviewError::Svg { info, .. }
            | PreviewError::Pdf { info, .. }
            | PreviewError::Zip { info, .. } => Some(info),
            _ => None,
        }
    }

    pub fn wants_quick_info(&self) -> bool {
        self.quick_info().is_some()
    }

    /// Attach gathered facts. Other outcomes keep their payload.
    pub fn with_quick_info(self, info: QuickInfo) -> Self {
        match self {
            PreviewError::Binary { .. } => PreviewError::Binary { info },
            PreviewError::Denied { kind, .. } => PreviewError::Denied { kind, info },
            PreviewError::Svg { error, .. } => PreviewError::Svg { error, info },
            PreviewError::Pdf { error, .. } => PreviewError::Pdf { error, info },
            PreviewError::Zip { fail, .. } => PreviewError::Zip { fail, info },
            other => other,
        }
    }

    /// Zip fallback before quick info has been filled in.
    pub fn zip_list(fail: ZipListFail) -> Self {
        Self::Zip {
            fail,
            info: QuickInfo::default(),
        }
    }

    /// SVG cap or parse failure before quick info has been filled in.
    pub fn svg(error: SvgError) -> Self {
        Self::Svg {
            error,
            info: QuickInfo::default(),
        }
    }

    /// PDF outcome before quick info has been filled in.
    pub fn pdf(error: PdfError) -> Self {
        Self::Pdf {
            error,
            info: QuickInfo::default(),
        }
    }

    /// The shell-icon placeholder shown while the first page renders.
    pub fn is_pdf_placeholder(&self) -> bool {
        matches!(
            self,
            PreviewError::Pdf {
                error: PdfError::Rendering,
                ..
            }
        )
    }

    /// Any PDF outcome, including the placeholder and the failures.
    pub fn is_pdf(&self) -> bool {
        matches!(self, PreviewError::Pdf { .. })
    }
}

fn display_name(name: &str) -> &str {
    if name.is_empty() {
        "This file"
    } else {
        name
    }
}

/// `Folder: photos` or `Folder: photos · 12 items`. The count is omitted when
/// the directory could not be listed. Above [`DIRECTORY_COUNT_CAP`] the count
/// is `10,000+`.
pub fn format_directory_message(name: &str, count: Option<DirectoryCount>) -> String {
    let name = display_name(name);
    match count {
        None => format!("Folder: {name}"),
        Some(count) => format!("Folder: {name} · {}", format_directory_count(count)),
    }
}

fn format_directory_count(count: DirectoryCount) -> String {
    match count {
        DirectoryCount::Exact(n) => format_item_count(n),
        DirectoryCount::Capped => format!("{}+ items", format_grouped(DIRECTORY_COUNT_CAP)),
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

#[derive(Clone, Copy)]
enum IoClass {
    Sharing,
    NotFound,
    Denied,
    Other,
}

fn io_class(err: &std::io::Error) -> IoClass {
    // Windows codes, compared on the raw value so a constructed error is
    // classified the same on every host. Kind is the fallback for errors that
    // `std` built without a raw code.
    match err.raw_os_error() {
        Some(32 | 33) => return IoClass::Sharing,
        Some(2 | 3) => return IoClass::NotFound,
        Some(5) => return IoClass::Denied,
        _ => {}
    }
    match err.kind() {
        std::io::ErrorKind::NotFound => IoClass::NotFound,
        std::io::ErrorKind::PermissionDenied => IoClass::Denied,
        _ => IoClass::Other,
    }
}

fn io_user_message(name: &str, err: &std::io::Error) -> String {
    match io_class(err) {
        IoClass::Sharing => format!("{name} is open in another program and can't be read"),
        IoClass::NotFound => format!("{name} no longer exists"),
        IoClass::Denied => format!("Access to {name} was denied"),
        IoClass::Other => format!("{name} can't be read"),
    }
}

fn io_header_status(err: &std::io::Error) -> &'static str {
    match io_class(err) {
        IoClass::Sharing => "In use",
        IoClass::NotFound => "Missing",
        IoClass::Denied => "Access denied",
        IoClass::Other => "Can't read",
    }
}

impl std::fmt::Display for DeniedKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DeniedKind::Image => write!(f, "image file"),
            DeniedKind::Binary => write!(f, "unsupported file type"),
        }
    }
}

impl From<std::io::Error> for PreviewError {
    fn from(e: std::io::Error) -> Self {
        PreviewError::Io(e)
    }
}

/// How a preview was shortened. Absent when the whole file is shown unchanged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Truncation {
    /// File bytes represented by the preview, after backing off a split character.
    /// Includes a leading BOM when the file has one.
    pub bytes_shown: u64,
    pub total_bytes: u64,
    pub lines_shown: u64,
    /// Line count of the whole file. `None` when the byte budget stopped the read,
    /// because the rest of the file was never counted.
    pub total_lines: Option<u64>,
    /// Some decoded lines were dropped because of the line cap.
    pub lines_omitted: bool,
    /// At least one shown line was cut to [`MAX_LINE_UTF16`] and marked with `…`.
    pub lines_shortened: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Preview {
    /// Text for the EDIT control: CRLF endings, long lines already capped.
    pub content: String,
    pub truncated: bool,
    pub line_count: usize,
    pub truncation: Option<Truncation>,
    /// File size in bytes, including a leading BOM. The header uses this.
    pub total_bytes: u64,
    /// Decoded image pixels. `None` for a text preview.
    pub image: Option<Arc<DecodedImage>>,
    /// RTF for a Markdown preview, built on the loader thread. `None` for
    /// plain text (including `.html` / `.htm` source), images, or a Markdown
    /// file that fell back to the EDIT path.
    pub markdown_rtf: Option<Arc<str>>,
    /// Page count for a rendered PDF. Zero for every other preview.
    pub pdf_pages: u32,
    /// Header details for a folder or zip list, such as `12 items · Folder`.
    /// `None` for text, image, Markdown, and PDF.
    pub listing_details: Option<String>,
}

/// Default file-byte budget for the EDIT control.
pub const DEFAULT_MAX_BYTES: usize = 64 * 1024;
/// Default cap on the number of lines placed in the control.
pub const DEFAULT_MAX_LINES: usize = 2_000;
/// UTF-16 code units kept from one source line, before the `…` marker.
///
/// The multiline EDIT control stores UTF-16 and breaks one displayed row at
/// about 1,024 code units even with `ES_AUTOHSCROLL` and word wrap off. A
/// non-BMP scalar is two units. U+2026 is one unit, so a cut line is at most
/// [`MAX_LINE_UTF16`] + 1 units, under that split.
pub const MAX_LINE_UTF16: usize = 1_000;
/// U+2026 HORIZONTAL ELLIPSIS. One UTF-16 code unit, so it never splits a pair.
const LINE_ELLIPSIS: char = '\u{2026}';
/// Longest UTF-16 sequence the EDIT control keeps on one row, marker included.
///
/// The assertion below and the unit tests reference this. rustc 1.85 does not
/// count a `const _: () = assert!(...)` reference as a use of the constant.
#[cfg_attr(not(test), allow(dead_code))]
const EDIT_LINE_UTF16_LIMIT: usize = 1_023;
const _: () = assert!(MAX_LINE_UTF16 + LINE_ELLIPSIS.len_utf16() <= EDIT_LINE_UTF16_LIMIT);
/// How many leading bytes the text sniff inspects.
pub const BINARY_SNIFF_BYTES: usize = 8192;

#[derive(Debug, Clone)]
pub struct PreviewLimits {
    pub max_bytes: usize,
    pub max_lines: usize,
    pub image: ImageLimits,
    pub svg: SvgLimits,
    pub pdf: PdfLimits,
}

impl Default for PreviewLimits {
    fn default() -> Self {
        Self {
            max_bytes: DEFAULT_MAX_BYTES,
            max_lines: DEFAULT_MAX_LINES,
            image: ImageLimits::default(),
            svg: SvgLimits::default(),
            pdf: PdfLimits::default(),
        }
    }
}

impl PreviewLimits {
    pub fn new(max_bytes: usize, max_lines: usize) -> Self {
        Self {
            max_bytes,
            max_lines,
            image: ImageLimits::default(),
            svg: SvgLimits::default(),
            pdf: PdfLimits::default(),
        }
    }
}

/// Known non-text extensions refused before the byte sniff.
/// PNG, JPEG, BMP, GIF, ICO, and WebP are identified by magic bytes instead.
const DENIED_EXTENSIONS: &[(&str, DeniedKind)] = &[
    ("exe", DeniedKind::Binary),
    ("dll", DeniedKind::Binary),
    ("sys", DeniedKind::Binary),
    ("com", DeniedKind::Binary),
    ("scr", DeniedKind::Binary),
    ("ocx", DeniedKind::Binary),
    ("msi", DeniedKind::Binary),
    ("7z", DeniedKind::Binary),
    ("rar", DeniedKind::Binary),
    ("gz", DeniedKind::Binary),
    ("tgz", DeniedKind::Binary),
    ("bz2", DeniedKind::Binary),
    ("xz", DeniedKind::Binary),
    ("tar", DeniedKind::Binary),
    ("cab", DeniedKind::Binary),
    ("iso", DeniedKind::Binary),
    ("jar", DeniedKind::Binary),
    ("wasm", DeniedKind::Binary),
    ("docx", DeniedKind::Binary),
    ("xlsx", DeniedKind::Binary),
    ("pptx", DeniedKind::Binary),
    ("doc", DeniedKind::Binary),
    ("xls", DeniedKind::Binary),
    ("ppt", DeniedKind::Binary),
    ("mp3", DeniedKind::Binary),
    ("mp4", DeniedKind::Binary),
    ("m4a", DeniedKind::Binary),
    ("aac", DeniedKind::Binary),
    ("wav", DeniedKind::Binary),
    ("flac", DeniedKind::Binary),
    ("ogg", DeniedKind::Binary),
    ("avi", DeniedKind::Binary),
    ("mkv", DeniedKind::Binary),
    ("mov", DeniedKind::Binary),
    ("webm", DeniedKind::Binary),
];

/// Trailing header status for `.html` and `.htm` shown as source text.
///
/// The body is the existing text preview. This word only labels the header.
pub const HTML_SOURCE_STATUS: &str = "HTML source";

/// True for `.zip` and `.ZIP`. `.zipx` and other archives are not zip.
///
/// A file whose whole name is `.zip` counts. [`Path::extension`] does not
/// see that leading dot.
pub fn is_zip_path(path: &Path) -> bool {
    if let Some(ext) = path.extension().and_then(|ext| ext.to_str()) {
        return ext.eq_ignore_ascii_case("zip");
    }
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.eq_ignore_ascii_case(".zip"))
}

/// True for `.html` and `.htm`, any case.
///
/// `.htmlx`, `.xhtml`, and any other extension are not HTML. A file whose
/// whole name is `.html` or `.htm` counts; [`Path::extension`] does not see
/// that leading dot.
pub fn is_html_path(path: &Path) -> bool {
    if let Some(ext) = path.extension().and_then(|ext| ext.to_str()) {
        return ext.eq_ignore_ascii_case("html") || ext.eq_ignore_ascii_case("htm");
    }
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.eq_ignore_ascii_case(".html") || name.eq_ignore_ascii_case(".htm"))
}

/// Deny-list hit for `path`, if any. Comparison is case-insensitive.
/// Extensionless names and dotfiles (`.gitignore`) are not denied.
pub fn denied_kind(path: &Path) -> Option<DeniedKind> {
    let ext = path.extension()?.to_str()?;
    DENIED_EXTENSIONS.iter().find_map(|(name, kind)| {
        if name.eq_ignore_ascii_case(ext) {
            Some(*kind)
        } else {
            None
        }
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Generation {
    pub value: u64,
}

impl Generation {
    pub fn new(value: u64) -> Self {
        Self { value }
    }
}

#[derive(Debug, Clone)]
pub struct CancelToken {
    next_gen: Arc<AtomicU64>,
}

impl CancelToken {
    pub fn new() -> Self {
        Self {
            next_gen: Arc::new(AtomicU64::new(0)),
        }
    }

    pub fn generate(&self) -> Generation {
        Generation {
            value: self.next_gen.fetch_add(1, Ordering::SeqCst),
        }
    }

    pub fn current_generation(&self) -> Generation {
        Generation {
            value: self.next_gen.load(Ordering::SeqCst).saturating_sub(1),
        }
    }

    pub fn is_cancelled(&self, gen: &Generation) -> bool {
        self.next_gen.load(Ordering::SeqCst) > gen.value.saturating_add(1)
    }
}

impl Default for CancelToken {
    fn default() -> Self {
        Self::new()
    }
}

pub fn load_text_preview<P: AsRef<Path>>(
    path: P,
    limits: PreviewLimits,
    cancel: &CancelToken,
    gen: Generation,
) -> Result<Preview, PreviewError> {
    let path = path.as_ref();
    if path.is_dir() {
        return load_folder_preview(path, cancel, gen);
    }
    // Shortcuts are refused before the byte sniff. The stored target, when one
    // can be read cheaply, is filled in by the Windows caller.
    if is_shortcut(path) {
        return Err(PreviewError::Shortcut { target: None });
    }
    // Named zip files never enter the text, raster, Markdown, or SVG paths.
    // The central directory is the only bytes read.
    if is_zip_path(path) {
        return load_zip_preview(path, cancel, gen);
    }
    if let Some(kind) = denied_kind(path) {
        return Err(PreviewError::denied(kind));
    }
    // Named `.pdf` files never enter the text, raster, Markdown, or SVG
    // paths. The placeholder returns before any WinRT work; the page is a
    // later result from the PDF worker.
    if is_pdf_path(path) {
        return pdf_named_outcome(path, &limits.pdf, cancel, gen);
    }
    if cancel.is_cancelled(&gen) {
        return Err(PreviewError::Cancelled);
    }

    let mut file = File::open(path).map_err(PreviewError::Io)?;
    let mut total_bytes = file.metadata().map_err(PreviewError::Io)?.len();
    if total_bytes == 0 {
        return Err(PreviewError::Empty);
    }
    // Magic bytes, not the extension. The prefix is rewound so the text path
    // below still sees the whole file.
    if cancel.is_cancelled(&gen) {
        return Err(PreviewError::Cancelled);
    }
    let mut prefix = [0u8; IMAGE_HEADER_BYTES];
    let prefix_len = read_prefix(&mut file, &mut prefix)?;
    file.seek(SeekFrom::Start(0))?;
    if let Some(format) = sniff_image(&prefix[..prefix_len]) {
        return load_image_preview(file, total_bytes, format, &limits.image, cancel, gen);
    }
    // SVG is chosen by extension (or a cheap prefix sniff for extensionless
    // files). Named text and raster files never pay for usvg or fontdb.
    if let Some(gzip) = svg_load_kind(path, &mut file, &prefix[..prefix_len])? {
        return load_svg_preview(file, total_bytes, gzip, &limits.svg, cancel, gen);
    }
    // Extensionless only, and only the bytes already read for the image
    // sniff. A `.txt` or `.png` that happens to start with `%PDF` stays on
    // its own path.
    if extensionless_pdf(path, &prefix[..prefix_len]) {
        return Err(pdf_gate_error(total_bytes, &limits.pdf));
    }
    let mut reader = BufReader::new(&mut file);
    let mut buffer: Vec<u8> = Vec::new();
    let mut chunk = [0u8; 8192];

    loop {
        if cancel.is_cancelled(&gen) {
            return Err(PreviewError::Cancelled);
        }
        if buffer.len() >= limits.max_bytes {
            break;
        }
        let remaining = (limits.max_bytes - buffer.len()).min(chunk.len());
        let n = reader.read(&mut chunk[..remaining])?;
        if n == 0 {
            break;
        }
        buffer.extend_from_slice(&chunk[..n]);
    }
    if (buffer.len() as u64) > total_bytes {
        total_bytes = buffer.len() as u64;
    }
    let hit_byte_cap = (buffer.len() as u64) < total_bytes;

    // UTF-16 BOM must be recognised before the NUL sniff: ASCII in UTF-16 is
    // full of 0x00 bytes. UTF-32LE is FF FE 00 00; we do not support UTF-32
    // and decode that prefix as UTF-16LE.
    let (text, bytes_shown) = if buffer.starts_with(&[0xFF, 0xFE]) {
        decode_utf16_prefix(&buffer[2..], true, hit_byte_cap, 2)
    } else if buffer.starts_with(&[0xFE, 0xFF]) {
        decode_utf16_prefix(&buffer[2..], false, hit_byte_cap, 2)
    } else if !passes_text_sniff(&buffer, total_bytes) {
        return Err(PreviewError::binary());
    } else {
        decode_utf8_prefix(&buffer, hit_byte_cap)
    };

    let prepared = prepare_edit_text(&text, limits.max_lines);
    let fully_read = bytes_shown >= total_bytes;
    let total_lines = if fully_read {
        Some(prepared.lines_in_source as u64)
    } else {
        None
    };
    let byte_cut = bytes_shown < total_bytes;
    let truncated = byte_cut || prepared.lines_omitted || prepared.lines_shortened;
    let truncation = if truncated {
        Some(Truncation {
            bytes_shown,
            total_bytes,
            lines_shown: prepared.lines_shown as u64,
            total_lines,
            lines_omitted: prepared.lines_omitted,
            lines_shortened: prepared.lines_shortened,
        })
    } else {
        None
    };

    let mut preview = Preview {
        content: prepared.content,
        truncated,
        line_count: prepared.lines_shown,
        truncation,
        total_bytes,
        image: None,
        markdown_rtf: None,
        pdf_pages: 0,
        listing_details: None,
    };

    // Extension check after the text sniff, so a `.md` PNG still uses the
    // image path and a `.txt` file never pays for Markdown parsing.
    // `.html` and `.htm` stay on this text path: no Markdown parse, no HTML
    // renderer, and no extra read. The header label is applied in chrome.
    if is_markdown_path(path) && should_render_markdown(text.len(), prepared.lines_in_source) {
        if cancel.is_cancelled(&gen) {
            return Err(PreviewError::Cancelled);
        }
        let notice = preview
            .truncation
            .as_ref()
            .and_then(format_truncation_notice);
        preview.markdown_rtf = Some(Arc::from(render_markdown(&text, notice.as_deref())));
        if cancel.is_cancelled(&gen) {
            return Err(PreviewError::Cancelled);
        }
    }

    Ok(preview)
}

/// How many leading bytes [`sniff_image`] needs.
///
/// WebP's signature is 12 bytes (`RIFF` at 0, `WEBP` at 8). A BMP check also
/// reads the 14-byte file header and the 4-byte DIB header size, so the prefix
/// is 18 bytes. A shorter file is sniffed from however many bytes were read.
const IMAGE_HEADER_BYTES: usize = 18;

fn read_prefix(file: &mut File, buf: &mut [u8]) -> Result<usize, PreviewError> {
    let mut filled = 0;
    while filled < buf.len() {
        match file.read(&mut buf[filled..]) {
            Ok(0) => break,
            Ok(n) => filled += n,
            Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(err) => return Err(PreviewError::Io(err)),
        }
    }
    Ok(filled)
}

fn load_image_preview(
    mut file: File,
    mut total_bytes: u64,
    format: ImageFormat,
    limits: &ImageLimits,
    cancel: &CancelToken,
    gen: Generation,
) -> Result<Preview, PreviewError> {
    if total_bytes > limits.max_file_bytes {
        return Err(PreviewError::Image(ImageError::FileTooLarge {
            bytes: total_bytes,
        }));
    }
    if cancel.is_cancelled(&gen) {
        return Err(PreviewError::Cancelled);
    }
    let bytes = read_whole_image(&mut file, limits.max_file_bytes, cancel, gen)?;
    if cancel.is_cancelled(&gen) {
        return Err(PreviewError::Cancelled);
    }
    let read_len = bytes.len() as u64;
    if read_len > total_bytes {
        total_bytes = read_len;
    }
    let decoded = decode_image(&bytes, format, limits).map_err(PreviewError::Image)?;
    if cancel.is_cancelled(&gen) {
        return Err(PreviewError::Cancelled);
    }
    Ok(Preview {
        content: String::new(),
        truncated: false,
        line_count: 0,
        truncation: None,
        total_bytes,
        image: Some(Arc::new(decoded)),
        markdown_rtf: None,
        pdf_pages: 0,
        listing_details: None,
    })
}

/// Read until EOF, stopping if the file grows past `max_file_bytes`.
fn read_whole_image(
    file: &mut File,
    max_file_bytes: u64,
    cancel: &CancelToken,
    gen: Generation,
) -> Result<Vec<u8>, PreviewError> {
    let mut bytes = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        if cancel.is_cancelled(&gen) {
            return Err(PreviewError::Cancelled);
        }
        let n = match file.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => n,
            Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(err) => return Err(PreviewError::Io(err)),
        };
        let next = (bytes.len() as u64).saturating_add(n as u64);
        if next > max_file_bytes {
            return Err(PreviewError::Image(ImageError::FileTooLarge {
                bytes: next,
            }));
        }
        bytes.extend_from_slice(&chunk[..n]);
    }
    Ok(bytes)
}

/// `Some(gzip)` when this file should take the SVG path.
///
/// `.svg` / `.svgz` (any case) always do. Extensionless files pay a 512-byte
/// prefix sniff only after the raster magic has already failed. A named
/// `.txt` / `.md` is never sniffed as SVG.
fn svg_load_kind(
    path: &Path,
    file: &mut File,
    image_prefix: &[u8],
) -> Result<Option<bool>, PreviewError> {
    if is_svg_path(path) {
        return Ok(Some(image_prefix.starts_with(&[0x1f, 0x8b])));
    }
    if path.extension().is_some() {
        return Ok(None);
    }
    let mut sniff = [0u8; SVG_SNIFF_BYTES];
    let n = read_prefix(file, &mut sniff)?;
    file.seek(SeekFrom::Start(0))?;
    if sniff_svg(&sniff[..n]) {
        Ok(Some(sniff.starts_with(&[0x1f, 0x8b])))
    } else {
        Ok(None)
    }
}

fn load_svg_preview(
    mut file: File,
    mut total_bytes: u64,
    gzip: bool,
    limits: &SvgLimits,
    cancel: &CancelToken,
    gen: Generation,
) -> Result<Preview, PreviewError> {
    if total_bytes > limits.max_file_bytes {
        return Err(PreviewError::svg(SvgError::FileTooLarge {
            bytes: total_bytes,
        }));
    }
    if cancel.is_cancelled(&gen) {
        return Err(PreviewError::Cancelled);
    }
    let bytes =
        read_whole_image(&mut file, limits.max_file_bytes, cancel, gen).map_err(
            |err| match err {
                PreviewError::Image(ImageError::FileTooLarge { bytes }) => {
                    PreviewError::svg(SvgError::FileTooLarge { bytes })
                }
                other => other,
            },
        )?;
    if cancel.is_cancelled(&gen) {
        return Err(PreviewError::Cancelled);
    }
    let read_len = bytes.len() as u64;
    if read_len > total_bytes {
        total_bytes = read_len;
    }
    let decoded = match render_svg(&bytes, gzip, limits, cancel, gen) {
        Ok(image) => image,
        Err(SvgError::Cancelled) => return Err(PreviewError::Cancelled),
        Err(err) => return Err(PreviewError::svg(err)),
    };
    if cancel.is_cancelled(&gen) {
        return Err(PreviewError::Cancelled);
    }
    Ok(Preview {
        content: String::new(),
        truncated: false,
        line_count: 0,
        truncation: None,
        total_bytes,
        image: Some(Arc::new(decoded)),
        markdown_rtf: None,
        pdf_pages: 0,
        listing_details: None,
    })
}

/// One directory level, on the loader thread. Symlinks are rows, not walks.
fn load_folder_preview(
    path: &Path,
    cancel: &CancelToken,
    gen: Generation,
) -> Result<Preview, PreviewError> {
    match list_directory(
        path,
        cancel,
        gen,
        &ElapsedClock::start(),
        &ListLimits::default(),
    ) {
        Ok(outcome) => Ok(preview_from_listing(path, outcome)),
        Err(ListError::Cancelled) => Err(PreviewError::Cancelled),
        Err(ListError::Unreadable) | Err(ListError::Zip(_)) => {
            Err(PreviewError::Directory { count: None })
        }
    }
}

/// Central directory only. A failure with no rows keeps the icon and a reason.
fn load_zip_preview(
    path: &Path,
    cancel: &CancelToken,
    gen: Generation,
) -> Result<Preview, PreviewError> {
    if cancel.is_cancelled(&gen) {
        return Err(PreviewError::Cancelled);
    }
    let mut file = File::open(path).map_err(PreviewError::Io)?;
    match list_zip(
        &mut file,
        cancel,
        gen,
        &ElapsedClock::start(),
        &ListLimits::default(),
    ) {
        Ok(outcome) => Ok(preview_from_listing(path, outcome)),
        Err(ListError::Cancelled) => Err(PreviewError::Cancelled),
        Err(ListError::Unreadable) => Err(PreviewError::zip_list(ZipListFail::Unreadable)),
        Err(ListError::Zip(fail)) => Err(zip_list_error(fail)),
    }
}

fn zip_list_error(fail: ZipFail) -> PreviewError {
    match fail {
        ZipFail::Cancelled => PreviewError::Cancelled,
        ZipFail::TimedOut => PreviewError::zip_list(ZipListFail::TimedOut),
        ZipFail::Io => PreviewError::zip_list(ZipListFail::Unreadable),
        ZipFail::Invalid | ZipFail::Truncated => PreviewError::zip_list(ZipListFail::Damaged),
    }
}

fn preview_from_listing(path: &Path, outcome: ListOutcome) -> Preview {
    let content = format_listing_text(&outcome);
    let line_count = content.lines().count();
    let total_bytes = std::fs::metadata(path).map(|meta| meta.len()).unwrap_or(0);
    Preview {
        content,
        truncated: false,
        line_count,
        truncation: None,
        total_bytes,
        image: None,
        markdown_rtf: None,
        pdf_pages: 0,
        listing_details: Some(format_listing_details(&listing_header(&outcome))),
    }
}

fn pdf_named_outcome(
    path: &Path,
    limits: &PdfLimits,
    cancel: &CancelToken,
    gen: Generation,
) -> Result<Preview, PreviewError> {
    if cancel.is_cancelled(&gen) {
        return Err(PreviewError::Cancelled);
    }
    let len = std::fs::metadata(path).map_err(PreviewError::Io)?.len();
    Err(pdf_gate_error(len, limits))
}

/// Worker failure as a preview error. IO codes use [`PreviewError::Io`] so
/// the sentence, header, and icon match every other file. A damaged or
/// password-protected PDF stays a PDF error and keeps the shell icon.
pub fn preview_error_from_pdf(error: PdfError) -> PreviewError {
    match error {
        PdfError::Io(code) => PreviewError::Io(std::io::Error::from_raw_os_error(code)),
        other => PreviewError::pdf(other),
    }
}

fn pdf_gate_error(len: u64, limits: &PdfLimits) -> PreviewError {
    match gate_pdf_file(len, limits) {
        PdfGate::Empty => PreviewError::Empty,
        PdfGate::TooLarge { bytes } => PreviewError::pdf(PdfError::FileTooLarge { bytes }),
        PdfGate::Render => PreviewError::pdf(PdfError::Rendering),
    }
}

fn is_shortcut(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("lnk"))
}

/// `read_dir` does not yield `.` or `..`. A listing error on one entry still
/// counts, because something is there. `None` means the directory itself
/// could not be opened. Kept for the folder-message cap tests; the preview
/// itself lists names through [`load_folder_preview`].
#[cfg(test)]
fn directory_count(path: &Path) -> Option<DirectoryCount> {
    directory_count_capped(path, DIRECTORY_COUNT_CAP)
}

#[cfg(test)]
fn directory_count_capped(path: &Path, cap: u64) -> Option<DirectoryCount> {
    let entries = std::fs::read_dir(path).ok()?;
    let mut seen = 0u64;
    for _entry in entries {
        seen = seen.saturating_add(1);
        if seen > cap {
            return Some(DirectoryCount::Capped);
        }
    }
    Some(DirectoryCount::Exact(seen))
}

/// Text placed in the preview control, with the truncation notice at the top.
///
/// Every line, including the notice, stays within [`EDIT_LINE_UTF16_LIMIT`]
/// UTF-16 code units. Source lines are already capped; the notice is capped
/// here so a long counts line cannot be split by the EDIT control either.
pub fn preview_text(preview: &Preview) -> String {
    let Some(info) = preview.truncation.as_ref() else {
        return preview.content.clone();
    };
    let Some(notice) = format_truncation_notice(info) else {
        return preview.content.clone();
    };
    if preview.content.is_empty() {
        let mut out = String::new();
        push_capped_line(&mut out, &notice);
        return out;
    }
    let mut body = String::with_capacity(notice.len() + 4 + preview.content.len());
    push_capped_line(&mut body, &notice);
    body.push_str("\r\n\r\n");
    body.push_str(&preview.content);
    body
}

/// Human-readable truncation line, such as `Showing the first 64 KB of 1.2 MB`.
///
/// Sizes use binary units (1024). An exact multiple prints as `64 KB`; anything
/// else prints one decimal digit (`1.2 MB`). When those two labels are the same
/// text, the notice uses grouped byte counts instead
/// (`Showing the first 65,536 of 65,537 bytes`). Returns `None` when nothing was cut.
pub fn format_truncation_notice(info: &Truncation) -> Option<String> {
    let byte_cut = info.bytes_shown < info.total_bytes;
    let known_lines = info.total_lines.filter(|total| *total > info.lines_shown);

    let mut notice = String::new();
    if byte_cut {
        notice.push_str("Showing the first ");
        notice.push_str(&format_shown_of_total(info.bytes_shown, info.total_bytes));
        if info.lines_omitted {
            notice.push_str(" (");
            notice.push_str(&format_grouped(info.lines_shown));
            if let Some(total) = known_lines {
                notice.push_str(" of ");
                notice.push_str(&format_grouped(total));
            }
            notice.push_str(" lines)");
        }
    } else if let Some(total) = known_lines {
        notice.push_str("Showing the first ");
        notice.push_str(&format_grouped(info.lines_shown));
        notice.push_str(" of ");
        notice.push_str(&format_grouped(total));
        notice.push_str(" lines");
    }

    if info.lines_shortened {
        if notice.is_empty() {
            notice.push_str("Some lines were shortened.");
        } else {
            notice.push_str(". Some lines were shortened.");
        }
    }

    if notice.is_empty() {
        None
    } else {
        Some(notice)
    }
}

/// `64 KB of 1.2 MB`, or exact bytes when the rounded labels would match.
fn format_shown_of_total(shown: u64, total: u64) -> String {
    let shown_label = format_byte_size(shown);
    let total_label = format_byte_size(total);
    if shown_label == total_label {
        format!(
            "{} of {} bytes",
            format_grouped(shown),
            format_grouped(total)
        )
    } else {
        format!("{shown_label} of {total_label}")
    }
}

/// Binary-unit size. `1` is `1 byte`; values under 1024 are `N bytes`.
pub fn format_byte_size(bytes: u64) -> String {
    if bytes < 1024 {
        return if bytes == 1 {
            "1 byte".to_string()
        } else {
            format!("{bytes} bytes")
        };
    }
    let kb = 1024u64;
    let mb = kb * 1024;
    let gb = mb * 1024;
    let tb = gb * 1024;
    let (unit, name) = if bytes < mb {
        (kb, "KB")
    } else if bytes < gb {
        (mb, "MB")
    } else if bytes < tb {
        (gb, "GB")
    } else {
        (tb, "TB")
    };
    format_scaled(bytes, unit, name)
}

/// Compact binary size for the header: `512 B`, `12 KB`, `1.5 MB`.
///
/// Same half-up tenths rounding as [`format_byte_size`]. Values under 1024 use
/// `B` so the header line stays short.
pub fn format_compact_size(bytes: u64) -> String {
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let kb = 1024u64;
    let mb = kb * 1024;
    let gb = mb * 1024;
    let tb = gb * 1024;
    let (unit, name) = if bytes < mb {
        (kb, "KB")
    } else if bytes < gb {
        (mb, "MB")
    } else if bytes < tb {
        (gb, "GB")
    } else {
        (tb, "TB")
    };
    format_scaled(bytes, unit, name)
}

fn format_scaled(bytes: u64, unit: u64, name: &str) -> String {
    let tenths = (u128::from(bytes) * 10 + u128::from(unit) / 2) / u128::from(unit);
    let whole = tenths / 10;
    let frac = tenths % 10;
    if frac == 0 {
        format!("{whole} {name}")
    } else {
        format!("{whole}.{frac} {name}")
    }
}

pub(crate) fn format_grouped(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

/// Edit-control text: each source line capped on a scalar boundary, joined with CRLF.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreparedText {
    pub content: String,
    pub lines_shown: usize,
    pub lines_in_source: usize,
    pub lines_omitted: bool,
    pub lines_shortened: bool,
}

pub fn prepare_edit_text(text: &str, max_lines: usize) -> PreparedText {
    // Reserve one capped line, not the source length. A 300 KB one-line file
    // then copies only the kept prefix; further lines grow this buffer
    // geometrically up to the line cap, which stays linear in the output.
    let per_line = MAX_LINE_UTF16.saturating_mul(3).saturating_add(8);
    let mut content = String::with_capacity(per_line.min(text.len().saturating_add(per_line)));
    let mut lines_in_source = 0usize;
    let mut lines_shown = 0usize;
    let mut lines_shortened = false;

    for line in text.lines() {
        lines_in_source += 1;
        if lines_shown >= max_lines {
            continue;
        }
        if lines_shown > 0 {
            content.push_str("\r\n");
        }
        if push_capped_line(&mut content, line) {
            lines_shortened = true;
        }
        lines_shown += 1;
    }

    PreparedText {
        content,
        lines_shown,
        lines_in_source,
        lines_omitted: lines_in_source > lines_shown,
        lines_shortened,
    }
}

/// Append up to [`MAX_LINE_UTF16`] UTF-16 code units from `line`.
///
/// Returns true when `line` was cut. The walk stops at the first scalar that
/// would pass the cap, so the discarded tail of a long line is not copied.
/// A scalar is kept whole: a non-BMP character is two units and is never
/// emitted as a lone surrogate. A line that lands exactly on the cap is not cut.
fn push_capped_line(out: &mut String, line: &str) -> bool {
    let mut units = 0usize;
    let mut end = 0usize;
    for (idx, ch) in line.char_indices() {
        let width = ch.len_utf16();
        if units + width > MAX_LINE_UTF16 {
            out.push_str(&line[..end]);
            out.push(LINE_ELLIPSIS);
            return true;
        }
        units += width;
        end = idx + ch.len_utf8();
    }
    out.push_str(&line[..end]);
    false
}

/// Text sniff. A partial UTF-8 sequence is allowed only at the end of the
/// inspected prefix when the file continues past it (the 8 KB sniff edge, or a
/// byte-budget cut). The same partial sequence at EOF is not text.
fn passes_text_sniff(buffer: &[u8], total_bytes: u64) -> bool {
    let sniff_len = buffer.len().min(BINARY_SNIFF_BYTES);
    let sniff = &buffer[..sniff_len];
    if sniff.contains(&0) {
        return false;
    }
    match std::str::from_utf8(sniff) {
        Ok(_) => true,
        Err(err) => err.error_len().is_none() && (sniff_len as u64) < total_bytes,
    }
}

fn decode_utf8_prefix(bytes: &[u8], cap_cut: bool) -> (String, u64) {
    let bom = if bytes.starts_with(b"\xEF\xBB\xBF") {
        3
    } else {
        0
    };
    let mut body = &bytes[bom..];
    if cap_cut {
        body = trim_incomplete_utf8(body);
    }
    let text = match std::str::from_utf8(body) {
        Ok(text) => text.to_string(),
        Err(_) => String::from_utf8_lossy(body).into_owned(),
    };
    (text, (bom + body.len()) as u64)
}

/// Drop a trailing incomplete UTF-8 sequence so a budget cut does not become U+FFFD.
fn trim_incomplete_utf8(bytes: &[u8]) -> &[u8] {
    if bytes.is_empty() {
        return bytes;
    }
    match std::str::from_utf8(bytes) {
        Ok(_) => bytes,
        Err(err) if err.error_len().is_none() => &bytes[..err.valid_up_to()],
        Err(_) => match trailing_incomplete_len(bytes) {
            Some(n) if n > 0 && n <= bytes.len() => &bytes[..bytes.len() - n],
            _ => bytes,
        },
    }
}

fn trailing_incomplete_len(bytes: &[u8]) -> Option<usize> {
    let len = bytes.len();
    if len == 0 {
        return None;
    }
    let mut i = len - 1;
    let mut walked = 0usize;
    while walked < 3 && bytes[i] & 0b1100_0000 == 0b1000_0000 {
        walked += 1;
        if i == 0 {
            return None;
        }
        i -= 1;
    }
    if bytes[i] & 0b1100_0000 == 0b1000_0000 {
        return None;
    }
    let width = match bytes[i] {
        0x00..=0x7F => 1,
        0xC0..=0xDF => 2,
        0xE0..=0xEF => 3,
        0xF0..=0xF7 => 4,
        _ => return None,
    };
    let have = len - i;
    if have < width {
        Some(have)
    } else {
        None
    }
}

fn decode_utf16_prefix(
    payload: &[u8],
    little_endian: bool,
    cap_cut: bool,
    bom_len: u64,
) -> (String, u64) {
    let mut end = payload.len() - (payload.len() % 2);
    let mut units = Vec::with_capacity(end / 2);
    for pair in payload[..end].chunks_exact(2) {
        let unit = if little_endian {
            u16::from_le_bytes([pair[0], pair[1]])
        } else {
            u16::from_be_bytes([pair[0], pair[1]])
        };
        units.push(unit);
    }
    // A budget cut can leave the high half of a surrogate pair. Drop it so the
    // preview does not end with U+FFFD that our read introduced. A file that
    // itself ends on a lone surrogate still goes through the lossy path.
    if cap_cut {
        if let Some(&last) = units.last() {
            if (0xD800..=0xDBFF).contains(&last) {
                units.pop();
                end = end.saturating_sub(2);
            }
        }
    }
    let text = String::from_utf16_lossy(&units);
    (text, bom_len + end as u64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::image_preview::ImageError;
    use image::codecs::bmp::BmpEncoder;
    use image::codecs::jpeg::JpegEncoder;
    use image::codecs::png::PngEncoder;
    use image::codecs::webp::WebPEncoder;
    use image::{ExtendedColorType, ImageEncoder};
    use std::fs;
    use std::path::PathBuf;

    fn write_file(dir: &tempfile::TempDir, name: &str, bytes: &[u8]) -> PathBuf {
        let p = dir.path().join(name);
        fs::write(&p, bytes).unwrap();
        p
    }

    fn encode_utf16(s: &str, little_endian: bool) -> Vec<u8> {
        let mut out = if little_endian {
            vec![0xFF, 0xFE]
        } else {
            vec![0xFE, 0xFF]
        };
        for unit in s.encode_utf16() {
            if little_endian {
                out.extend_from_slice(&unit.to_le_bytes());
            } else {
                out.extend_from_slice(&unit.to_be_bytes());
            }
        }
        out
    }

    fn live_token() -> (CancelToken, Generation) {
        let token = CancelToken::new();
        let gen = token.generate();
        (token, gen)
    }

    fn load(path: &Path, limits: PreviewLimits) -> Result<Preview, PreviewError> {
        let (token, gen) = live_token();
        load_text_preview(path, limits, &token, gen)
    }

    /// 262,143 ASCII `a`s then 100 × `é`, the #31 fixture.
    fn utf8_boundary_fixture() -> Vec<u8> {
        let mut data = vec![b'a'; 262_143];
        for _ in 0..100 {
            data.extend_from_slice("é".as_bytes());
        }
        data
    }

    #[test]
    fn default_budget_is_64_kib() {
        let limits = PreviewLimits::default();
        assert_eq!(limits.max_bytes, 64 * 1024);
        assert_eq!(limits.max_lines, 2_000);
        assert_eq!(MAX_LINE_UTF16, 1_000);
        assert!(MAX_LINE_UTF16 + LINE_ELLIPSIS.len_utf16() <= EDIT_LINE_UTF16_LIMIT);
        assert_eq!(limits.svg.max_file_bytes, 8 * 1024 * 1024);
        assert_eq!(limits.svg.max_nodes, 200_000);
    }

    #[test]
    fn bounded_read_truncates_oversized_file() {
        let dir = tempfile::tempdir().unwrap();
        let big = vec![b'a'; 300];
        let p = write_file(&dir, "trunc.txt", &big);
        let preview = load(&p, PreviewLimits::new(64, 10)).unwrap();
        assert_eq!(preview.content.len(), 64);
        assert!(preview.truncated);
        assert_eq!(preview.line_count, 1);
        let info = preview.truncation.as_ref().unwrap();
        assert_eq!(info.bytes_shown, 64);
        assert_eq!(info.total_bytes, 300);
        assert!(!preview.content.contains('\u{FFFD}'));
        assert_eq!(
            preview_text(&preview),
            format!(
                "Showing the first 64 bytes of 300 bytes\r\n\r\n{}",
                preview.content
            )
        );
        assert!(!preview_text(&preview).contains("[preview truncated]"));
    }

    #[test]
    fn file_that_fits_the_budget_is_not_truncated() {
        let dir = tempfile::tempdir().unwrap();
        let data = vec![b'a'; 128];
        let p = write_file(&dir, "exact.txt", &data);
        let preview = load(&p, PreviewLimits::new(128, 10)).unwrap();
        assert!(!preview.truncated);
        assert!(preview.truncation.is_none());
        assert_eq!(preview.content, "a".repeat(128));
        assert_eq!(preview_text(&preview), preview.content);
    }

    #[test]
    fn binary_file_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let p = write_file(&dir, "bin.txt", b"ok\x00binary");
        assert_eq!(
            load(&p, PreviewLimits::default()),
            Err(PreviewError::binary())
        );
    }

    #[test]
    fn nul_byte_rejects_extensionless_file() {
        let dir = tempfile::tempdir().unwrap();
        let p = write_file(&dir, "Makefile", b"hello\0world");
        assert_eq!(
            load(&p, PreviewLimits::default()),
            Err(PreviewError::binary())
        );
    }

    #[test]
    fn short_invalid_utf8_is_binary() {
        let dir = tempfile::tempdir().unwrap();
        let p = write_file(&dir, "lossy.txt", b"hello \xFF world");
        assert_eq!(
            load(&p, PreviewLimits::default()),
            Err(PreviewError::binary())
        );
        let partial = write_file(&dir, "partial.txt", b"hello \xC3");
        assert_eq!(
            load(&partial, PreviewLimits::default()),
            Err(PreviewError::binary())
        );
    }

    #[test]
    fn invalid_utf8_after_sniff_window_is_lossy() {
        let dir = tempfile::tempdir().unwrap();
        // Lines are long enough that the bad byte sits past 8 KB and still
        // inside the 2,000-line cap, so the replacement character stays visible.
        let mut data = Vec::new();
        while data.len() < BINARY_SNIFF_BYTES {
            data.extend_from_slice(b"abcd\n");
        }
        data.extend_from_slice(b"bad \xFF here\n");
        let p = write_file(&dir, "later.txt", &data);
        let preview = load(&p, PreviewLimits::default()).unwrap();
        assert!(preview.content.contains('\u{FFFD}'));
    }

    #[test]
    fn sniff_rules() {
        assert!(passes_text_sniff(b"hello", 5));
        assert!(passes_text_sniff(b"", 0));
        assert!(!passes_text_sniff(b"abc\0def", 7));
        assert!(!passes_text_sniff(b"hello \xFF world", 13));
        // Incomplete sequence at EOF is not text.
        assert!(!passes_text_sniff(b"hello \xC3", 7));
        // The same prefix is text when the file continues past the sniff slice.
        assert!(passes_text_sniff(b"hello \xC3", 9));

        let mut window = vec![b'a'; BINARY_SNIFF_BYTES - 1];
        window.push(0xC3);
        assert_eq!(window.len(), BINARY_SNIFF_BYTES);
        assert!(passes_text_sniff(&window, (BINARY_SNIFF_BYTES as u64) + 1));
        assert!(!passes_text_sniff(&window, window.len() as u64));
    }

    #[test]
    fn partial_utf8_at_sniff_boundary_is_text() {
        let line = b"abcd\n";
        let mut data = Vec::new();
        for _ in 0..(8190 / line.len()) {
            data.extend_from_slice(line);
        }
        assert_eq!(data.len(), 8190);
        data.push(b'z');
        data.push(0xC3);
        assert_eq!(data.len(), BINARY_SNIFF_BYTES);
        data.push(0xA9);
        data.extend_from_slice(b"\nend\n");

        let dir = tempfile::tempdir().unwrap();
        let p = write_file(&dir, "sniff-boundary", &data);
        let preview = load(&p, PreviewLimits::default()).unwrap();
        assert!(preview.content.contains('é'), "{}", preview.content);
        assert!(preview.content.contains("end"));
        assert!(!preview.content.contains('\u{FFFD}'));
        assert!(!preview.truncated);
    }

    #[test]
    fn extensionless_and_dotfiles_are_text_when_content_is() {
        let dir = tempfile::tempdir().unwrap();
        let names = [
            "Makefile",
            "Dockerfile",
            "LICENSE",
            "README",
            ".gitignore",
            ".editorconfig",
            "script.go",
            "Main.java",
            "query.sql",
            "comp.tsx",
            "app.config",
        ];
        for name in names {
            let p = write_file(&dir, name, b"hello\nworld");
            let preview = load(&p, PreviewLimits::default()).unwrap();
            assert_eq!(preview.content, "hello\r\nworld", "{name}");
            assert!(!preview.truncated, "{name}");
        }
    }

    #[test]
    fn utf16_extensionless_file_is_text() {
        let dir = tempfile::tempdir().unwrap();
        let p = write_file(&dir, "Makefile", &encode_utf16("all:\n\ttrue\n", true));
        let preview = load(&p, PreviewLimits::default()).unwrap();
        assert_eq!(preview.content, "all:\r\n\ttrue");
        assert!(!preview.truncated);
    }

    #[test]
    fn denied_extensions_use_their_own_kind() {
        let dir = tempfile::tempdir().unwrap();
        for name in [
            "app.EXE",
            "lib.Dll",
            "notes.docx",
            "sheet.xlsx",
            "deck.pptx",
            "song.mp3",
            "clip.mp4",
            "pack.7z",
            "old.rar",
            "disk.iso",
            "setup.msi",
        ] {
            let p = write_file(&dir, name, b"hello");
            assert_eq!(
                load(&p, PreviewLimits::default()),
                Err(PreviewError::denied(DeniedKind::Binary)),
                "{name}"
            );
        }
    }

    #[test]
    fn pdf_io_failures_use_the_same_sentences_as_other_files() {
        use crate::pdf::PdfError;

        for code in [32, 33, 5, 2, 3] {
            let io = PreviewError::Io(std::io::Error::from_raw_os_error(code));
            let as_pdf = PreviewError::pdf(PdfError::Io(code));
            assert_eq!(
                as_pdf.user_message("notes.pdf"),
                io.user_message("notes.pdf"),
                "{code}"
            );
            assert_eq!(as_pdf.header_status(), io.header_status(), "{code}");
            let mapped = preview_error_from_pdf(PdfError::Io(code));
            assert_eq!(
                mapped.user_message("notes.pdf"),
                io.user_message("notes.pdf")
            );
            assert!(matches!(mapped, PreviewError::Io(_)));
            assert!(!mapped.is_pdf());
        }
        assert!(matches!(
            preview_error_from_pdf(PdfError::Damaged),
            PreviewError::Pdf {
                error: PdfError::Damaged,
                ..
            }
        ));
        assert!(matches!(
            preview_error_from_pdf(PdfError::PasswordProtected),
            PreviewError::Pdf {
                error: PdfError::PasswordProtected,
                ..
            }
        ));
    }

    #[test]
    fn pdf_files_take_the_placeholder_path_and_other_formats_do_not() {
        use crate::pdf::PdfError;

        let dir = tempfile::tempdir().unwrap();
        for name in ["notes.pdf", "Notes.PDF", ".pdf"] {
            let path = write_file(&dir, name, b"%PDF-1.4\n%%EOF\n");
            let err = load(&path, PreviewLimits::default()).unwrap_err();
            assert!(err.is_pdf_placeholder(), "{name}");
            assert!(err.is_pdf(), "{name}");
            assert_eq!(err.header_status(), "PDF");
            assert_eq!(err.user_message(name), "");
            assert!(err.wants_quick_info());
            assert_eq!(denied_kind(&path), None, "{name}");
        }

        let empty = write_file(&dir, "empty.pdf", b"");
        assert_eq!(
            load(&empty, PreviewLimits::default()),
            Err(PreviewError::Empty)
        );

        let big = write_file(&dir, "big.PDF", b"%PDF-1.1\n");
        let mut limits = PreviewLimits::default();
        limits.pdf.max_file_bytes = 3;
        let err = load(&big, limits).unwrap_err();
        assert!(matches!(
            err,
            PreviewError::Pdf {
                error: PdfError::FileTooLarge { bytes: 9 },
                ..
            }
        ));
        assert_eq!(err.header_status(), "Too large");
        assert!(err.user_message("big.PDF").contains("too large"));

        let pdfx = write_file(&dir, "notes.pdfx", b"hello\n");
        let preview = load(&pdfx, PreviewLimits::default()).unwrap();
        assert!(preview.image.is_none());
        assert_eq!(preview.pdf_pages, 0);
        assert!(preview.content.contains("hello"));

        let txt = write_file(&dir, "notes.txt", b"%PDF-1.4 this stays text\n");
        let preview = load(&txt, PreviewLimits::default()).unwrap();
        assert!(preview.image.is_none());
        assert!(preview.content.contains("%PDF"));

        let mut bom = vec![0xEF, 0xBB, 0xBF];
        bom.extend_from_slice(b"%PDF-1.4\n");
        let sniff = write_file(&dir, "scan", &bom);
        let err = load(&sniff, PreviewLimits::default()).unwrap_err();
        assert!(err.is_pdf_placeholder());

        let plain = write_file(&dir, "Makefile", b"all:\n\ttrue\n");
        let preview = load(&plain, PreviewLimits::default()).unwrap();
        assert!(preview.image.is_none());
        assert!(preview.content.contains("all:"));

        let png = rgba_png(1, 1, &[1, 2, 3, 255]);
        let photo = write_file(&dir, "photo.png", &png);
        let preview = load(&photo, PreviewLimits::default()).unwrap();
        assert_eq!(
            preview.image.as_ref().unwrap().format,
            crate::image_preview::ImageFormat::Png
        );
        assert_eq!(preview.pdf_pages, 0);

        let disguised = write_file(&dir, "photo.pdf", &png);
        let err = load(&disguised, PreviewLimits::default()).unwrap_err();
        assert!(err.is_pdf_placeholder());

        let token = CancelToken::new();
        let stale = token.generate();
        let _live = token.generate();
        let current = write_file(&dir, "current.pdf", b"%PDF-1.4\n");
        assert_eq!(
            load_text_preview(&current, PreviewLimits::default(), &token, stale),
            Err(PreviewError::Cancelled)
        );
    }

    #[test]
    fn denied_kind_matches_case_insensitively() {
        assert_eq!(denied_kind(Path::new("A.GIF")), None);
        assert_eq!(denied_kind(Path::new("pic.bmp")), None);
        assert_eq!(denied_kind(Path::new("pic.BmP")), None);
        assert_eq!(denied_kind(Path::new("pic.webp")), None);
        assert_eq!(denied_kind(Path::new("pic.ICO")), None);
        assert_eq!(denied_kind(Path::new("A.PnG")), None);
        assert_eq!(denied_kind(Path::new("photo.jpg")), None);
        assert_eq!(denied_kind(Path::new("photo.JPEG")), None);
        assert_eq!(denied_kind(Path::new("photo.jpe")), None);
        assert_eq!(denied_kind(Path::new("photo.jfif")), None);
        assert_eq!(
            denied_kind(Path::new(r"C:\temp\app.EXE")),
            Some(DeniedKind::Binary)
        );
        assert_eq!(denied_kind(Path::new("Makefile")), None);
        assert_eq!(denied_kind(Path::new(".gitignore")), None);
        assert_eq!(denied_kind(Path::new("README")), None);
        assert_eq!(denied_kind(Path::new("notes.TXT")), None);
        assert_eq!(denied_kind(Path::new("picture.svg")), None);
    }

    #[test]
    fn case_insensitive_extensions_still_load() {
        let dir = tempfile::tempdir().unwrap();
        let p1 = write_file(&dir, "README.TXT", b"readme content");
        let p2 = write_file(&dir, "notes.Md", b"notes content");
        let p3 = write_file(&dir, "SETUP.LOG", b"setup log");
        assert_eq!(
            load(&p1, PreviewLimits::default()).unwrap().content,
            "readme content"
        );
        assert_eq!(
            load(&p2, PreviewLimits::default()).unwrap().content,
            "notes content"
        );
        assert_eq!(
            load(&p3, PreviewLimits::default()).unwrap().content,
            "setup log"
        );
    }

    #[test]
    fn bom_is_stripped() {
        let dir = tempfile::tempdir().unwrap();
        let p = write_file(&dir, "bom.txt", b"\xEF\xBB\xBFhello world");
        let preview = load(&p, PreviewLimits::default()).unwrap();
        assert_eq!(preview.content, "hello world");
        assert!(!preview.truncated);
    }

    #[test]
    fn utf16le_bom_is_decoded() {
        let dir = tempfile::tempdir().unwrap();
        let text = "hello world é\nsecond line";
        let p = write_file(&dir, "utf16le.txt", &encode_utf16(text, true));
        let preview = load(&p, PreviewLimits::default()).unwrap();
        assert_eq!(preview.content, "hello world é\r\nsecond line");
        assert!(!preview.truncated);
        assert_eq!(preview.line_count, 2);
    }

    #[test]
    fn utf16be_bom_is_decoded() {
        let dir = tempfile::tempdir().unwrap();
        let text = "hello world é";
        let p = write_file(&dir, "utf16be.txt", &encode_utf16(text, false));
        let preview = load(&p, PreviewLimits::default()).unwrap();
        assert_eq!(preview.content, text);
        assert!(!preview.truncated);
    }

    #[test]
    fn utf16_odd_byte_cap_is_truncated_prefix() {
        let dir = tempfile::tempdir().unwrap();
        let encoded = encode_utf16("hello world", true);
        let p = write_file(&dir, "utf16odd.txt", &encoded);
        // BOM (2) + 'h' (2) + first byte of 'e' = 5, so the last code unit is cut.
        let preview = load(&p, PreviewLimits::new(5, 10)).unwrap();
        assert!(preview.truncated);
        assert_eq!(preview.content, "h");
        assert!(!preview.content.contains('\u{FFFD}'));
        let info = preview.truncation.as_ref().unwrap();
        assert_eq!(info.bytes_shown, 4);
        assert_eq!(info.total_bytes, encoded.len() as u64);
    }

    #[test]
    fn utf16_surrogate_pair_roundtrips() {
        let text = "A\u{1F600}B";
        let dir = tempfile::tempdir().unwrap();
        for little in [true, false] {
            let name = if little {
                "emoji-le.txt"
            } else {
                "emoji-be.txt"
            };
            let p = write_file(&dir, name, &encode_utf16(text, little));
            let preview = load(&p, PreviewLimits::default()).unwrap();
            assert_eq!(preview.content, text, "le={little}");
            assert!(!preview.truncated, "le={little}");
            assert!(!preview.content.contains('\u{FFFD}'));
        }
    }

    #[test]
    fn utf16_surrogate_cut_drops_dangling_high_surrogate() {
        let text = "A\u{1F600}B";
        let dir = tempfile::tempdir().unwrap();
        for little in [true, false] {
            let encoded = encode_utf16(text, little);
            let name = if little { "cut-le.txt" } else { "cut-be.txt" };
            let p = write_file(&dir, name, &encoded);
            // BOM + 'A' + high surrogate, and one extra byte into the low surrogate.
            for budget in [6usize, 7] {
                let preview = load(&p, PreviewLimits::new(budget, 10)).unwrap();
                assert_eq!(preview.content, "A", "le={little} budget={budget}");
                assert!(!preview.content.contains('\u{FFFD}'));
                let info = preview.truncation.as_ref().unwrap();
                assert_eq!(info.bytes_shown, 4, "le={little} budget={budget}");
                assert_eq!(info.total_bytes, encoded.len() as u64);
            }
            // Budget that includes the whole pair but not the final 'B'.
            let preview = load(&p, PreviewLimits::new(8, 10)).unwrap();
            assert_eq!(preview.content, "A\u{1F600}", "le={little}");
            assert!(!preview.content.contains('\u{FFFD}'));
            assert_eq!(preview.truncation.as_ref().unwrap().bytes_shown, 8);
        }
    }

    #[test]
    fn utf8_budget_cut_does_not_split_char() {
        let data = utf8_boundary_fixture();
        assert_eq!(data[256 * 1024 - 1], 0xC3);
        let (text, shown) = decode_utf8_prefix(&data[..256 * 1024], true);
        assert_eq!(shown, 262_143);
        assert_eq!(text.len(), 262_143);
        assert!(text.bytes().all(|b| b == b'a'));
        assert!(!text.contains('\u{FFFD}'));

        let (text, shown) = decode_utf8_prefix(&data[..64 * 1024], true);
        assert_eq!(shown, 64 * 1024);
        assert_eq!(text.len(), 64 * 1024);
        assert!(!text.contains('\u{FFFD}'));

        // The new budget also backs off when the cut lands inside `é`.
        let mut at_budget = vec![b'a'; 64 * 1024 - 1];
        at_budget.extend_from_slice("é".as_bytes());
        assert_eq!(at_budget[64 * 1024 - 1], 0xC3);
        let (text, shown) = decode_utf8_prefix(&at_budget[..64 * 1024], true);
        assert_eq!(shown, 64 * 1024 - 1);
        assert!(text.bytes().all(|b| b == b'a'));
        assert!(!text.contains('\u{FFFD}'));
    }

    #[test]
    fn utf8_boundary_file_at_both_budgets() {
        let data = utf8_boundary_fixture();
        let dir = tempfile::tempdir().unwrap();
        let p = write_file(&dir, "utf8-boundary.txt", &data);
        let cases = [
            (256 * 1024, 262_143u64, "256 KB"),
            (64 * 1024, 64 * 1024, "64 KB"),
        ];
        for (budget, shown, shown_label) in cases {
            let preview = load(&p, PreviewLimits::new(budget, 10_000)).unwrap();
            assert!(preview.truncated, "budget {budget}");
            assert!(!preview.content.contains('\u{FFFD}'), "budget {budget}");
            assert!(preview.content.ends_with('\u{2026}'), "budget {budget}");
            let shown_line = preview.content.trim_end_matches('\u{2026}');
            assert!(shown_line.chars().all(|c| c == 'a'), "budget {budget}");
            assert!(
                preview.content.encode_utf16().count() <= EDIT_LINE_UTF16_LIMIT,
                "budget {budget}"
            );
            let info = preview.truncation.as_ref().unwrap();
            assert_eq!(info.bytes_shown, shown, "budget {budget}");
            assert_eq!(info.total_bytes, data.len() as u64);
            assert!(info.lines_shortened);
            let notice = format_truncation_notice(info).unwrap();
            assert!(
                notice.starts_with(&format!("Showing the first {shown_label} of ")),
                "{notice}"
            );
            assert!(notice.contains("Some lines were shortened."));
            let body = preview_text(&preview);
            assert!(body.starts_with(&notice));
            assert!(!body.contains("[preview truncated]"));
        }
    }

    #[test]
    fn load_utf8_cut_is_visible_inside_the_line_cap() {
        let mut data = vec![b'a'; 10];
        data.extend_from_slice("é".as_bytes());
        data.extend_from_slice("é".as_bytes());
        let dir = tempfile::tempdir().unwrap();
        let p = write_file(&dir, "small-cut.txt", &data);
        let preview = load(&p, PreviewLimits::new(11, 10)).unwrap();
        assert_eq!(preview.content, "a".repeat(10));
        assert!(!preview.content.contains('\u{FFFD}'));
        assert!(!preview.content.contains('é'));
        let info = preview.truncation.as_ref().unwrap();
        assert_eq!(info.bytes_shown, 10);
        assert_eq!(info.total_bytes, data.len() as u64);
        assert!(!info.lines_shortened);
    }

    #[test]
    fn line_cap_applied() {
        let dir = tempfile::tempdir().unwrap();
        let mut data = String::new();
        for i in 0..3000 {
            data.push_str(&format!("line{i}\n"));
        }
        let p = write_file(&dir, "lines.txt", data.as_bytes());
        let preview = load(&p, PreviewLimits::default()).unwrap();
        assert_eq!(preview.line_count, 2000);
        assert!(preview.truncated);
        assert!(preview.content.starts_with("line0\r\nline1\r\n"));
        assert!(preview.content.contains("line1999"));
        assert!(!preview.content.contains("line2000"));
        let info = preview.truncation.as_ref().unwrap();
        assert_eq!(info.lines_shown, 2000);
        assert_eq!(info.total_lines, Some(3000));
        assert!(info.lines_omitted);
        assert!(!info.lines_shortened);
        assert_eq!(
            format_truncation_notice(info).as_deref(),
            Some("Showing the first 2,000 of 3,000 lines")
        );
        assert!(
            preview_text(&preview).starts_with("Showing the first 2,000 of 3,000 lines\r\n\r\n")
        );
    }

    fn utf16_units(text: &str) -> usize {
        text.encode_utf16().count()
    }

    fn assert_whole_scalars(text: &str) {
        let units: Vec<u16> = text.encode_utf16().collect();
        let mut i = 0;
        while i < units.len() {
            let unit = units[i];
            if (0xD800..=0xDBFF).contains(&unit) {
                assert!(i + 1 < units.len(), "lone high surrogate");
                assert!(
                    (0xDC00..=0xDFFF).contains(&units[i + 1]),
                    "high surrogate not followed by a low surrogate"
                );
                i += 2;
            } else {
                assert!(!(0xDC00..=0xDFFF).contains(&unit), "lone low surrogate");
                i += 1;
            }
        }
        assert!(!text.contains('\u{FFFD}'));
    }

    #[test]
    fn long_lines_are_capped_on_utf16_boundary() {
        // 999 ASCII units, then é (1 unit) fills the cap. The rest is cut.
        let mut line = "a".repeat(MAX_LINE_UTF16 - 1);
        line.push('é');
        line.push('b');
        line.push('é');
        let prepared = prepare_edit_text(&line, 10);
        let expected = format!("{}é…", "a".repeat(MAX_LINE_UTF16 - 1));
        assert_eq!(prepared.content, expected);
        assert!(prepared.lines_shortened);
        assert_eq!(utf16_units(&prepared.content), MAX_LINE_UTF16 + 1);
        assert!(utf16_units(&prepared.content) <= EDIT_LINE_UTF16_LIMIT);
        assert_whole_scalars(&prepared.content);
        assert!(!prepared.content.contains('b'));

        let exact = "é".repeat(MAX_LINE_UTF16);
        let prepared = prepare_edit_text(&exact, 10);
        assert_eq!(prepared.content, exact);
        assert!(!prepared.lines_shortened);
        assert_eq!(utf16_units(&prepared.content), MAX_LINE_UTF16);

        // One past the cap: still one scalar boundary, not a split `é`.
        let over = "é".repeat(MAX_LINE_UTF16 + 40);
        let prepared = prepare_edit_text(&over, 10);
        assert!(prepared.lines_shortened);
        assert!(prepared.content.ends_with('\u{2026}'));
        assert_eq!(
            prepared.content.chars().filter(|c| *c == 'é').count(),
            MAX_LINE_UTF16
        );
        assert_eq!(utf16_units(&prepared.content), MAX_LINE_UTF16 + 1);
        assert_whole_scalars(&prepared.content);

        let mixed = format!("short\r\n{line}\n");
        let prepared = prepare_edit_text(&mixed, 10);
        assert_eq!(prepared.content, format!("short\r\n{expected}"));
        assert!(prepared.lines_shortened);
        assert_eq!(prepared.lines_shown, 2);
    }

    #[test]
    fn emoji_and_accented_lines_stay_within_one_edit_row() {
        let emoji = "\u{1F600}";
        assert_eq!(utf16_units(emoji), 2);
        let exact_count = MAX_LINE_UTF16 / 2;
        let exact = emoji.repeat(exact_count);
        let prepared = prepare_edit_text(&exact, 10);
        assert_eq!(prepared.content, exact);
        assert!(!prepared.lines_shortened);
        assert_eq!(utf16_units(&prepared.content), MAX_LINE_UTF16);

        let over = emoji.repeat(exact_count + 30);
        let prepared = prepare_edit_text(&over, 10);
        assert!(prepared.lines_shortened);
        assert!(prepared.content.ends_with('\u{2026}'));
        assert_eq!(
            prepared
                .content
                .chars()
                .filter(|c| *c == '\u{1F600}')
                .count(),
            exact_count
        );
        assert_eq!(utf16_units(&prepared.content), MAX_LINE_UTF16 + 1);
        assert!(utf16_units(&prepared.content) <= EDIT_LINE_UTF16_LIMIT);
        assert_whole_scalars(&prepared.content);

        // 999 ASCII units leave room for one more unit, not an emoji.
        let mut odd = "a".repeat(MAX_LINE_UTF16 - 1);
        odd.push('\u{1F600}');
        odd.push('b');
        let prepared = prepare_edit_text(&odd, 10);
        assert_eq!(
            prepared.content,
            format!("{}…", "a".repeat(MAX_LINE_UTF16 - 1))
        );
        assert!(prepared.lines_shortened);
        assert!(!prepared.content.contains('\u{1F600}'));
        assert_eq!(utf16_units(&prepared.content), MAX_LINE_UTF16);
        assert_whole_scalars(&prepared.content);

        // 998 units leave room for the emoji, then the marker.
        let mut fit = "a".repeat(MAX_LINE_UTF16 - 2);
        fit.push('\u{1F600}');
        fit.push('b');
        let prepared = prepare_edit_text(&fit, 10);
        let mut expected = "a".repeat(MAX_LINE_UTF16 - 2);
        expected.push('\u{1F600}');
        expected.push('\u{2026}');
        assert_eq!(prepared.content, expected);
        assert_eq!(utf16_units(&prepared.content), MAX_LINE_UTF16 + 1);
        assert_whole_scalars(&prepared.content);
    }

    #[test]
    fn single_line_json_is_one_edit_line() {
        const BYTES: usize = 300_030;
        let prefix = "{\"items\":[";
        let suffix = "]}";
        let mut json = String::with_capacity(BYTES);
        json.push_str(prefix);
        json.extend(std::iter::repeat_n(
            'a',
            BYTES - prefix.len() - suffix.len(),
        ));
        json.push_str(suffix);
        assert_eq!(json.len(), BYTES);
        assert!(!json.contains('\n'));
        assert!(!json.contains('\r'));

        let prepared = prepare_edit_text(&json, DEFAULT_MAX_LINES);
        assert_eq!(prepared.lines_shown, 1);
        assert_eq!(prepared.lines_in_source, 1);
        assert!(prepared.lines_shortened);
        assert!(!prepared.content.contains('\n'));
        assert!(!prepared.content.contains('\r'));
        assert!(prepared.content.ends_with('\u{2026}'));
        assert!(utf16_units(&prepared.content) <= EDIT_LINE_UTF16_LIMIT);
        assert!(prepared.content.len() < 8 * 1024);

        let dir = tempfile::tempdir().unwrap();
        let p = write_file(&dir, "oneline-300k.json", json.as_bytes());
        let preview = load(&p, PreviewLimits::default()).unwrap();
        assert_eq!(preview.line_count, 1);
        assert!(preview.truncated);
        assert!(!preview.content.contains('\n'));
        assert!(!preview.content.contains('\r'));
        assert!(utf16_units(&preview.content) <= EDIT_LINE_UTF16_LIMIT);
        let body = preview_text(&preview);
        for (i, line) in body.split("\r\n").enumerate() {
            let units = utf16_units(line);
            assert!(
                units <= EDIT_LINE_UTF16_LIMIT,
                "edit line {i} is {units} UTF-16 units"
            );
        }
        assert_eq!(
            body.matches("\r\n").count(),
            2,
            "notice, blank line, and one content line"
        );
    }

    #[test]
    fn prepare_normalises_line_endings_to_crlf() {
        // `\n` and `\r\n` become CRLF. A lone `\r` stays in the line, matching
        // the previous EDIT-control conversion.
        let prepared = prepare_edit_text("a\nb\r\nc\rd", 10);
        assert_eq!(prepared.content, "a\r\nb\r\nc\rd");
        assert!(!prepared.lines_shortened);
        assert_eq!(prepared.lines_shown, 3);
        let already = prepare_edit_text("a\r\nb\r\nc", 10);
        assert_eq!(already.content, "a\r\nb\r\nc");

        let capped = prepare_edit_text("a\nb\nc\n", 2);
        assert_eq!(capped.content, "a\r\nb");
        assert!(capped.lines_omitted);
        assert_eq!(capped.lines_in_source, 3);
        assert_eq!(capped.lines_shown, 2);
    }

    #[test]
    fn load_records_shortened_lines() {
        let dir = tempfile::tempdir().unwrap();
        let p = write_file(&dir, "long.txt", "a".repeat(2001).as_bytes());
        let preview = load(&p, PreviewLimits::default()).unwrap();
        assert!(preview.truncated);
        assert_eq!(utf16_units(&preview.content), MAX_LINE_UTF16 + 1);
        assert!(preview.content.ends_with('\u{2026}'));
        assert!(!preview.content.contains('\u{FFFD}'));
        let info = preview.truncation.as_ref().unwrap();
        assert!(info.lines_shortened);
        assert_eq!(info.bytes_shown, info.total_bytes);
        assert_eq!(
            format_truncation_notice(info).as_deref(),
            Some("Some lines were shortened.")
        );
        assert_eq!(
            preview_text(&preview),
            format!("Some lines were shortened.\r\n\r\n{}", preview.content)
        );
    }

    #[test]
    fn truncation_notice_formats_sizes_and_lines() {
        assert_eq!(format_byte_size(0), "0 bytes");
        assert_eq!(format_byte_size(1), "1 byte");
        assert_eq!(format_byte_size(512), "512 bytes");
        assert_eq!(format_byte_size(1023), "1023 bytes");
        assert_eq!(format_byte_size(1024), "1 KB");
        assert_eq!(format_byte_size(1536), "1.5 KB");
        assert_eq!(format_byte_size(64 * 1024), "64 KB");
        assert_eq!(format_byte_size(256 * 1024), "256 KB");
        assert_eq!(format_byte_size(262_143), "256 KB");
        assert_eq!(format_byte_size(1024 * 1024), "1 MB");
        assert_eq!(format_byte_size(1_258_291), "1.2 MB");
        assert_eq!(format_byte_size(1024 * 1024 * 1024), "1 GB");

        let bytes_only = Truncation {
            bytes_shown: 64 * 1024,
            total_bytes: 1_258_291,
            lines_shown: 10,
            total_lines: None,
            lines_omitted: false,
            lines_shortened: false,
        };
        assert_eq!(
            format_truncation_notice(&bytes_only).as_deref(),
            Some("Showing the first 64 KB of 1.2 MB")
        );

        let lines_only = Truncation {
            bytes_shown: 100,
            total_bytes: 100,
            lines_shown: 2_000,
            total_lines: Some(48_113),
            lines_omitted: true,
            lines_shortened: false,
        };
        assert_eq!(
            format_truncation_notice(&lines_only).as_deref(),
            Some("Showing the first 2,000 of 48,113 lines")
        );

        let both = Truncation {
            bytes_shown: 256 * 1024,
            total_bytes: 5 * 1024 * 1024,
            lines_shown: 2_000,
            total_lines: None,
            lines_omitted: true,
            lines_shortened: true,
        };
        assert_eq!(
            format_truncation_notice(&both).as_deref(),
            Some("Showing the first 256 KB of 5 MB (2,000 lines). Some lines were shortened.")
        );

        let untouched = Truncation {
            bytes_shown: 10,
            total_bytes: 10,
            lines_shown: 1,
            total_lines: Some(1),
            lines_omitted: false,
            lines_shortened: false,
        };
        assert_eq!(format_truncation_notice(&untouched), None);
    }

    fn byte_notice(shown: u64, total: u64) -> Option<String> {
        format_truncation_notice(&Truncation {
            bytes_shown: shown,
            total_bytes: total,
            lines_shown: 1,
            total_lines: None,
            lines_omitted: false,
            lines_shortened: false,
        })
    }

    #[test]
    fn truncation_notice_uses_exact_bytes_when_rounded_sizes_match() {
        assert_eq!(format_byte_size(65_536), "64 KB");
        assert_eq!(format_byte_size(65_537), "64 KB");
        assert_eq!(
            byte_notice(65_536, 65_537).as_deref(),
            Some("Showing the first 65,536 of 65,537 bytes")
        );

        // 65,600 is 64.1 KB, so it does not read as 64 KB. Keep the compact form.
        assert_eq!(format_byte_size(65_600), "64.1 KB");
        assert_eq!(
            byte_notice(65_536, 65_600).as_deref(),
            Some("Showing the first 64 KB of 64.1 KB")
        );

        assert_eq!(
            byte_notice(64 * 1024, 1_258_291).as_deref(),
            Some("Showing the first 64 KB of 1.2 MB")
        );

        let with_lines = Truncation {
            bytes_shown: 65_536,
            total_bytes: 65_537,
            lines_shown: 2_000,
            total_lines: None,
            lines_omitted: true,
            lines_shortened: true,
        };
        assert_eq!(
            format_truncation_notice(&with_lines).as_deref(),
            Some(
                "Showing the first 65,536 of 65,537 bytes (2,000 lines). Some lines were shortened."
            )
        );
    }

    #[test]
    fn stale_generation_returns_cancelled() {
        let token = CancelToken::new();
        let stale = token.generate();
        let _live = token.generate();
        assert!(token.is_cancelled(&stale));

        let dir = tempfile::tempdir().unwrap();
        let p = write_file(&dir, "cancelled.txt", b"hello");
        assert_eq!(
            load_text_preview(&p, PreviewLimits::default(), &token, stale),
            Err(PreviewError::Cancelled)
        );
    }

    #[test]
    fn directory_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let sub_dir = dir.path().join("spacepeek_test_dir");
        std::fs::create_dir_all(&sub_dir).unwrap();
        let preview = load(&sub_dir, PreviewLimits::default()).unwrap();
        assert_eq!(preview.listing_details.as_deref(), Some("0 items · Folder"));
        assert_eq!(preview.content, "0 items");
        assert!(preview.image.is_none());
    }

    #[test]
    fn directory_message_names_the_folder_and_caps_the_count() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("写真");
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join("a.txt"), b"a").unwrap();
        fs::write(folder.join("b.txt"), b"b").unwrap();
        let preview = load(&folder, PreviewLimits::default()).unwrap();
        assert_eq!(preview.listing_details.as_deref(), Some("2 items · Folder"));
        assert!(preview.content.starts_with("2 items"));
        assert!(preview.content.contains("a.txt"), "{}", preview.content);
        assert!(preview.content.contains("b.txt"), "{}", preview.content);
        assert_eq!(directory_count(&folder), Some(DirectoryCount::Exact(2)));
        let unread = PreviewError::Directory { count: None };
        assert_eq!(unread.user_message("写真"), "Folder: 写真");
        assert_eq!(unread.header_status(), "Folder");
        assert_eq!(unread.to_string(), "is a directory");

        let counted = dir.path().join("counted");
        fs::create_dir(&counted).unwrap();
        for i in 0..4 {
            fs::write(counted.join(format!("f{i}")), b"x").unwrap();
        }
        assert_eq!(
            directory_count_capped(&counted, 3),
            Some(DirectoryCount::Capped)
        );
        assert_eq!(
            directory_count_capped(&counted, 4),
            Some(DirectoryCount::Exact(4))
        );
        assert_eq!(
            directory_count_capped(&counted, 10),
            Some(DirectoryCount::Exact(4))
        );
        assert_eq!(
            directory_count_capped(&folder, 2),
            Some(DirectoryCount::Exact(2))
        );
        assert_eq!(
            directory_count_capped(&folder, 1),
            Some(DirectoryCount::Capped)
        );

        assert_eq!(format_directory_message("photos", None), "Folder: photos");
        assert_eq!(
            format_directory_message("photos", Some(DirectoryCount::Exact(0))),
            "Folder: photos · 0 items"
        );
        assert_eq!(
            format_directory_message("photos", Some(DirectoryCount::Exact(1))),
            "Folder: photos · 1 item"
        );
        assert_eq!(
            format_directory_message("photos", Some(DirectoryCount::Exact(12))),
            "Folder: photos · 12 items"
        );
        assert_eq!(
            format_directory_message("photos", Some(DirectoryCount::Exact(10_000))),
            "Folder: photos · 10,000 items"
        );
        assert_eq!(
            format_directory_message("photos", Some(DirectoryCount::Capped)),
            "Folder: photos · 10,000+ items"
        );
        assert_eq!(DIRECTORY_COUNT_CAP, 10_000);
        assert_eq!(format_directory_message("", None), "Folder: This file");
    }

    #[test]
    fn empty_file_is_distinct_from_a_blank_preview() {
        let dir = tempfile::tempdir().unwrap();
        let empty = write_file(&dir, "empty.txt", b"");
        let err = load(&empty, PreviewLimits::default()).unwrap_err();
        assert_eq!(err, PreviewError::Empty);
        assert_eq!(err.user_message("empty.txt"), "This file is empty");
        assert_eq!(err.header_status(), "0 B");
        assert_eq!(err.to_string(), "empty file");
        assert_ne!(err.to_string(), err.user_message("empty.txt"));

        // Image extensions are not refused, so an empty file is empty.
        for name in ["photo.png", "anim.gif", "pic.bmp", "pic.webp", "pic.ico"] {
            let path = write_file(&dir, name, b"");
            assert_eq!(
                load(&path, PreviewLimits::default()),
                Err(PreviewError::Empty),
                "{name}"
            );
        }
    }

    #[test]
    fn shortcut_is_not_opened_as_text() {
        let dir = tempfile::tempdir().unwrap();
        let link = write_file(&dir, "Notes.LNK", b"not really a shortcut");
        assert_eq!(
            load(&link, PreviewLimits::default()),
            Err(PreviewError::Shortcut { target: None })
        );
        let err = PreviewError::Shortcut { target: None };
        assert_eq!(
            err.user_message("Notes.LNK"),
            "Shortcut — previewing shortcuts isn't supported yet"
        );
        assert_eq!(err.header_status(), "Shortcut");
        assert_eq!(err.to_string(), "shortcut");
        let with_target = PreviewError::Shortcut {
            target: Some(r"C:\docs\ノート.md".to_string()),
        };
        assert_eq!(
            with_target.user_message("Notes.LNK"),
            "Shortcut to C:\\docs\\ノート.md"
        );
        let blank = PreviewError::Shortcut {
            target: Some("  ".to_string()),
        };
        assert_eq!(
            blank.user_message("Notes.LNK"),
            "Shortcut — previewing shortcuts isn't supported yet"
        );
    }

    #[test]
    fn user_message_covers_each_error_kind() {
        assert_eq!(
            PreviewError::binary().user_message("notes.md"),
            "notes.md doesn't look like text"
        );
        assert_eq!(
            PreviewError::binary().user_message("ノート.md"),
            "ノート.md doesn't look like text"
        );
        assert_eq!(PreviewError::binary().to_string(), "file looks binary");
        assert_eq!(PreviewError::binary().header_status(), "Not text");

        let image = PreviewError::denied(DeniedKind::Image);
        assert_eq!(
            image.user_message("photo.png"),
            "photo.png can't be previewed — this file type isn't supported yet"
        );
        assert_eq!(
            image.user_message("café.png"),
            "café.png can't be previewed — this file type isn't supported yet"
        );
        assert_eq!(image.to_string(), "image file");
        assert_eq!(image.header_status(), "Not supported");

        let binary = PreviewError::denied(DeniedKind::Binary);
        assert_eq!(
            binary.user_message("archive.zip"),
            "archive.zip can't be previewed — this file type isn't supported yet"
        );
        assert_eq!(binary.to_string(), "unsupported file type");

        let missing = PreviewError::Io(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "The system cannot find the file specified. (os error 2)",
        ));
        assert_eq!(
            missing.user_message("notes.md"),
            "notes.md no longer exists"
        );
        assert_eq!(
            missing.user_message("ノート.md"),
            "ノート.md no longer exists"
        );
        assert!(missing.to_string().contains("io error"));
        assert!(!missing.user_message("notes.md").contains("os error"));
        assert!(!missing.user_message("notes.md").contains("io error"));
        assert_eq!(missing.header_status(), "Missing");

        let raw_missing = PreviewError::Io(std::io::Error::from_raw_os_error(2));
        assert_eq!(
            raw_missing.user_message("notes.md"),
            "notes.md no longer exists"
        );
        let raw_path = PreviewError::Io(std::io::Error::from_raw_os_error(3));
        assert_eq!(
            raw_path.user_message("notes.md"),
            "notes.md no longer exists"
        );

        let sharing = PreviewError::Io(std::io::Error::from_raw_os_error(32));
        assert_eq!(
            sharing.user_message("notes.md"),
            "notes.md is open in another program and can't be read"
        );
        assert_eq!(
            sharing.user_message("café.txt"),
            "café.txt is open in another program and can't be read"
        );
        assert!(sharing.to_string().contains("io error"));
        assert!(!sharing.user_message("notes.md").contains("os error"));
        assert!(!sharing.user_message("notes.md").contains("32"));
        assert_eq!(sharing.header_status(), "In use");

        let locked = PreviewError::Io(std::io::Error::from_raw_os_error(33));
        assert_eq!(
            locked.user_message("notes.md"),
            "notes.md is open in another program and can't be read"
        );

        let denied = PreviewError::Io(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "Access is denied. (os error 5)",
        ));
        assert_eq!(
            denied.user_message("notes.md"),
            "Access to notes.md was denied"
        );
        assert_eq!(
            denied.user_message("ノート.md"),
            "Access to ノート.md was denied"
        );
        assert!(!denied.user_message("notes.md").contains("os error"));
        assert_eq!(denied.header_status(), "Access denied");

        let raw_denied = PreviewError::Io(std::io::Error::from_raw_os_error(5));
        assert_eq!(
            raw_denied.user_message("secret.txt"),
            "Access to secret.txt was denied"
        );

        let other = PreviewError::Io(std::io::Error::other("could not start preview load"));
        assert_eq!(other.user_message("notes.md"), "notes.md can't be read");
        assert_eq!(other.user_message(""), "This file can't be read");
        assert!(!other.user_message("notes.md").contains("could not start"));
        assert_eq!(other.header_status(), "Can't read");

        assert_eq!(
            PreviewError::Cancelled.user_message("notes.md"),
            "Preview cancelled"
        );
        assert_eq!(format_compact_size(0), "0 B");
        assert_eq!(format_compact_size(1), "1 B");
        assert_eq!(format_compact_size(512), "512 B");
        assert_eq!(format_compact_size(12 * 1024), "12 KB");
        assert_eq!(format_compact_size(1536), "1.5 KB");
        assert_eq!(format_compact_size(1024 * 1024), "1 MB");
        assert_eq!(format_compact_size(1_258_291), "1.2 MB");
        assert_eq!(format_compact_size(1024 * 1024 * 1024), "1 GB");

        let too_big = PreviewError::Image(ImageError::TooLarge {
            width: 12_000,
            height: 9_000,
        });
        assert_eq!(
            too_big.user_message("photo.png"),
            "This image is too large to preview (12,000 × 9,000 pixels)."
        );
        assert_eq!(too_big.header_status(), "Too large");
        assert_eq!(too_big, too_big);
        assert_ne!(
            too_big,
            PreviewError::Image(ImageError::FileTooLarge { bytes: 10 })
        );
        let damaged = PreviewError::Image(ImageError::Corrupt);
        assert_eq!(
            damaged.user_message("notes.png"),
            ImageError::Corrupt.user_message()
        );
        assert_eq!(damaged.header_status(), ImageError::Corrupt.header_status());
        assert_eq!(damaged.to_string(), "corrupt image");
        assert_ne!(damaged, PreviewError::Image(ImageError::Unsupported));
    }

    #[test]
    fn quick_info_formats_size_and_omits_missing_fields() {
        assert_eq!(format_size_line(0), "0 B (0 bytes)");
        assert_eq!(format_size_line(1), "1 B (1 byte)");
        assert_eq!(format_size_line(1536), "1.5 KB (1,536 bytes)");
        assert_eq!(format_size_line(1_234_567), "1.2 MB (1,234,567 bytes)");
        assert_eq!(fallback_type_name("zip"), Some("ZIP file".to_string()));
        assert_eq!(fallback_type_name(".Zip"), Some("ZIP file".to_string()));
        assert_eq!(fallback_type_name("7z"), Some("7Z file".to_string()));
        assert_eq!(fallback_type_name(""), None);
        assert_eq!(fallback_type_name("   "), None);
        assert_eq!(fallback_type_name("."), None);

        let full = QuickInfo {
            type_name: Some("Compressed (zipped) Folder".to_string()),
            size_bytes: Some(1_234_567),
            modified: Some("12 November 2026 15:04".to_string()),
        };
        assert_eq!(
            format_quick_info(&full),
            "Type: Compressed (zipped) Folder\r\nSize: 1.2 MB (1,234,567 bytes)\r\nModified: 12 November 2026 15:04"
        );
        assert_eq!(
            message_with_quick_info(
                "archive.zip can't be previewed — this file type isn't supported yet",
                &full
            ),
            "archive.zip can't be previewed — this file type isn't supported yet\r\n\r\nType: Compressed (zipped) Folder\r\nSize: 1.2 MB (1,234,567 bytes)\r\nModified: 12 November 2026 15:04"
        );

        let size_only = QuickInfo {
            type_name: None,
            size_bytes: Some(1),
            modified: None,
        };
        assert_eq!(format_quick_info(&size_only), "Size: 1 B (1 byte)");
        let type_only = QuickInfo {
            type_name: Some("  ZIP file  ".to_string()),
            size_bytes: None,
            modified: Some("   ".to_string()),
        };
        assert_eq!(format_quick_info(&type_only), "Type: ZIP file");
        assert_eq!(format_quick_info(&QuickInfo::default()), "");
        assert_eq!(
            message_with_quick_info("notes.md doesn't look like text", &QuickInfo::default()),
            "notes.md doesn't look like text"
        );

        let denied = PreviewError::denied(DeniedKind::Binary).with_quick_info(size_only);
        assert!(denied.wants_quick_info());
        assert_eq!(
            denied.quick_info().and_then(|info| info.size_bytes),
            Some(1)
        );
        let io = PreviewError::Io(std::io::Error::from_raw_os_error(5));
        assert!(!io.wants_quick_info());
        assert!(io.quick_info().is_none());
        assert!(matches!(io.with_quick_info(full), PreviewError::Io(_)));
        assert!(PreviewError::binary().wants_quick_info());
        assert!(PreviewError::denied(DeniedKind::Image).wants_quick_info());
        assert!(PreviewError::binary()
            .quick_info()
            .unwrap()
            .size_bytes
            .is_none());
    }

    fn rgba_png(width: u32, height: u32, rgba: &[u8]) -> Vec<u8> {
        let mut buf = Vec::new();
        PngEncoder::new(&mut buf)
            .write_image(rgba, width, height, ExtendedColorType::Rgba8)
            .unwrap();
        buf
    }

    fn rgb_jpeg(width: u32, height: u32, rgb: &[u8]) -> Vec<u8> {
        let mut buf = Vec::new();
        JpegEncoder::new_with_quality(&mut buf, 100)
            .write_image(rgb, width, height, ExtendedColorType::Rgb8)
            .unwrap();
        buf
    }

    #[test]
    fn magic_bytes_win_over_the_extension() {
        let dir = tempfile::tempdir().unwrap();
        let png = rgba_png(2, 1, &[10, 20, 30, 255, 10, 20, 30, 255]);
        let as_text = write_file(&dir, "foo.txt", &png);
        let preview = load(&as_text, PreviewLimits::default()).unwrap();
        let image = preview.image.as_ref().expect("png bytes are an image");
        assert_eq!(image.format, crate::image_preview::ImageFormat::Png);
        assert_eq!((image.source_width, image.source_height), (2, 1));
        assert_eq!((image.width, image.height), (2, 1));
        assert_eq!(image.bgra, vec![30, 20, 10, 255, 30, 20, 10, 255]);
        assert!(preview.content.is_empty());
        assert_eq!(preview.total_bytes, png.len() as u64);

        let named = write_file(&dir, "photo.PNG", &png);
        let preview = load(&named, PreviewLimits::default()).unwrap();
        assert_eq!(
            preview.image.as_ref().map(|img| img.format),
            Some(crate::image_preview::ImageFormat::Png)
        );

        let jpeg = rgb_jpeg(8, 8, &[30u8, 40, 50].repeat(64));
        let as_text = write_file(&dir, "scan.txt", &jpeg);
        let preview = load(&as_text, PreviewLimits::default()).unwrap();
        let image = preview.image.expect("jpeg bytes are an image");
        assert_eq!(image.format, crate::image_preview::ImageFormat::Jpeg);
        assert_eq!((image.width, image.height), (8, 8));

        let jfif = write_file(&dir, "photo.jfif", &jpeg);
        assert!(load(&jfif, PreviewLimits::default())
            .unwrap()
            .image
            .is_some());
        let jpe = write_file(&dir, "photo.jpe", &jpeg);
        assert!(load(&jpe, PreviewLimits::default())
            .unwrap()
            .image
            .is_some());

        let text_png = write_file(&dir, "foo.png", b"hello\nworld");
        let preview = load(&text_png, PreviewLimits::default()).unwrap();
        assert!(preview.image.is_none());
        assert_eq!(preview.content, "hello\r\nworld");

        let text_jpg = write_file(&dir, "photo.JpEg", b"hello");
        let preview = load(&text_jpg, PreviewLimits::default()).unwrap();
        assert!(preview.image.is_none());
        assert_eq!(preview.content, "hello");

        // A NUL in a `.png` is not text, and it is not an image either.
        let binary = write_file(&dir, "pic.PNG", b"not really a png\x00");
        assert_eq!(
            load(&binary, PreviewLimits::default()),
            Err(PreviewError::binary())
        );

        // The extension is not a deny-list. PNG bytes in a `.gif` are a PNG.
        let disguised = write_file(&dir, "anim.gif", &png);
        let preview = load(&disguised, PreviewLimits::default()).unwrap();
        assert_eq!(
            preview.image.as_ref().map(|img| img.format),
            Some(crate::image_preview::ImageFormat::Png)
        );
    }

    fn rgb_bmp(width: u32, height: u32, rgb: &[u8]) -> Vec<u8> {
        let mut buf = Vec::new();
        BmpEncoder::new(&mut buf)
            .encode(rgb, width, height, ExtendedColorType::Rgb8)
            .unwrap();
        buf
    }

    fn rgba_webp(width: u32, height: u32, rgba: &[u8]) -> Vec<u8> {
        let mut buf = Vec::new();
        WebPEncoder::new_lossless(&mut buf)
            .encode(rgba, width, height, ExtendedColorType::Rgba8)
            .unwrap();
        buf
    }

    #[test]
    fn bmp_gif_ico_and_webp_follow_magic_bytes_not_the_extension() {
        let dir = tempfile::tempdir().unwrap();

        // No matching magic: text stays text. A NUL is binary, not a denied image.
        let gif_text = write_file(&dir, "notes.gif", b"hello\nworld");
        let preview = load(&gif_text, PreviewLimits::default()).unwrap();
        assert!(preview.image.is_none());
        assert_eq!(preview.content, "hello\r\nworld");

        for name in ["pic.BmP", "pic.webp", "pic.ICO"] {
            let path = write_file(&dir, name, b"hello");
            let preview = load(&path, PreviewLimits::default()).unwrap();
            assert!(preview.image.is_none(), "{name}");
            assert_eq!(preview.content, "hello", "{name}");
        }

        let binary = write_file(&dir, "anim.GIF", b"not really a gif\x00");
        assert_eq!(
            load(&binary, PreviewLimits::default()),
            Err(PreviewError::binary())
        );

        let webp = rgba_webp(1, 1, &[10, 20, 30, 255]);
        let as_text = write_file(&dir, "foo.txt", &webp);
        let preview = load(&as_text, PreviewLimits::default()).unwrap();
        let image = preview.image.expect("webp bytes are an image");
        assert_eq!(image.format, crate::image_preview::ImageFormat::WebP);
        assert_eq!((image.width, image.height), (1, 1));
        assert_eq!(image.bgra, vec![30, 20, 10, 255]);

        let bmp = rgb_bmp(1, 1, &[1, 2, 3]);
        let as_gif = write_file(&dir, "anim.gif", &bmp);
        let preview = load(&as_gif, PreviewLimits::default()).unwrap();
        let image = preview.image.expect("bmp bytes are an image");
        assert_eq!(image.format, crate::image_preview::ImageFormat::Bmp);
        assert_eq!(image.bgra, vec![3, 2, 1, 255]);
    }

    #[test]
    fn image_file_over_the_byte_budget_is_not_decoded() {
        let dir = tempfile::tempdir().unwrap();
        let pixels = [1u8, 2, 3, 255].repeat(4);
        let png = rgba_png(2, 2, &pixels);
        let path = write_file(&dir, "big.png", &png);
        let mut limits = PreviewLimits::default();
        limits.image.max_file_bytes = png.len() as u64 - 1;
        let err = load(&path, limits).unwrap_err();
        assert_eq!(
            err,
            PreviewError::Image(ImageError::FileTooLarge {
                bytes: png.len() as u64
            })
        );
        assert_eq!(
            err.user_message("big.png"),
            format!(
                "This image is too large to preview ({}).",
                format_compact_size(png.len() as u64)
            )
        );
        assert_eq!(err.header_status(), "Too large");

        let mut limits = PreviewLimits::default();
        limits.image.max_file_bytes = png.len() as u64;
        let preview = load(&path, limits).unwrap();
        assert!(preview.image.is_some());

        let bmp = rgb_bmp(2, 2, &[4, 5, 6].repeat(4));
        let path = write_file(&dir, "big.bmp", &bmp);
        let mut limits = PreviewLimits::default();
        limits.image.max_file_bytes = bmp.len() as u64 - 1;
        assert_eq!(
            load(&path, limits).unwrap_err(),
            PreviewError::Image(ImageError::FileTooLarge {
                bytes: bmp.len() as u64
            })
        );

        // The image cap does not apply to text, which keeps its own byte budget.
        let mut limits = PreviewLimits::new(64, 10);
        limits.image.max_file_bytes = 4;
        let notes = write_file(&dir, "notes.txt", b"hello world, more than four bytes");
        let preview = load(&notes, limits).unwrap();
        assert!(preview.image.is_none());
        assert!(preview.content.starts_with("hello"));
    }

    #[test]
    fn cancelled_image_load_matches_the_text_path() {
        let token = CancelToken::new();
        let stale = token.generate();
        let _live = token.generate();
        assert!(token.is_cancelled(&stale));

        let dir = tempfile::tempdir().unwrap();
        let png = rgba_png(1, 1, &[9, 8, 7, 255]);
        let image = write_file(&dir, "pic.png", &png);
        let text = write_file(&dir, "note.txt", b"hello");
        assert_eq!(
            load_text_preview(&image, PreviewLimits::default(), &token, stale),
            Err(PreviewError::Cancelled)
        );
        assert_eq!(
            load_text_preview(&text, PreviewLimits::default(), &token, stale),
            Err(PreviewError::Cancelled)
        );
    }

    #[test]
    fn markdown_extension_gets_rtf_after_the_text_sniff() {
        let dir = tempfile::tempdir().unwrap();
        let src = b"# Title\n\nHello **world**.\n";
        for name in ["notes.md", "notes.MD", "notes.markdown"] {
            let path = write_file(&dir, name, src);
            let preview = load(&path, PreviewLimits::default()).unwrap();
            assert!(preview.image.is_none(), "{name}");
            assert!(!preview.truncated, "{name}");
            let rtf = preview.markdown_rtf.as_deref().expect(name);
            assert!(rtf.starts_with(r"{\rtf1"), "{name}");
            assert!(rtf.contains("Title"), "{name}");
            assert!(rtf.contains("\\b"), "{name}");
        }

        let txt = write_file(&dir, "notes.txt", src);
        let preview = load(&txt, PreviewLimits::default()).unwrap();
        assert!(preview.markdown_rtf.is_none());
        assert!(preview.content.contains("Hello"));

        let mdx = write_file(&dir, "notes.mdx", src);
        let preview = load(&mdx, PreviewLimits::default()).unwrap();
        assert!(preview.markdown_rtf.is_none());
    }

    #[test]
    fn markdown_over_the_line_cap_falls_back_to_plain_text() {
        let dir = tempfile::tempdir().unwrap();
        let mut src = String::new();
        for i in 0..2_001 {
            src.push_str("line ");
            src.push_str(&i.to_string());
            src.push('\n');
        }
        let path = write_file(&dir, "huge.md", src.as_bytes());
        let preview = load(&path, PreviewLimits::default()).unwrap();
        assert!(preview.markdown_rtf.is_none());
        assert!(preview.truncated);
        assert_eq!(preview.line_count, 2_000);
        assert!(preview.content.starts_with("line 0"));
    }

    #[test]
    fn markdown_truncation_notice_is_in_the_rtf() {
        let dir = tempfile::tempdir().unwrap();
        let src = format!("# Title\n\n{}\n", "word ".repeat(20_000));
        assert!(src.len() > 64 * 1024);
        let path = write_file(&dir, "long.md", src.as_bytes());
        let preview = load(&path, PreviewLimits::default()).unwrap();
        assert!(preview.truncated);
        let rtf = preview
            .markdown_rtf
            .as_deref()
            .expect("prefix still fits the line cap");
        assert!(rtf.contains("Showing the first"));
        assert!(rtf.contains("Title"));
    }

    #[test]
    fn crlf_markdown_file_renders() {
        let dir = tempfile::tempdir().unwrap();
        let path = write_file(&dir, "win.md", b"# Title\r\n\r\nA **bold** line\r\n");
        let preview = load(&path, PreviewLimits::default()).unwrap();
        let rtf = preview.markdown_rtf.as_deref().unwrap();
        assert!(rtf.contains("Title"));
        assert!(rtf.contains("\\b"));
        assert!(rtf.contains("bold"));
    }

    fn blue_svg() -> &'static [u8] {
        br#"<svg xmlns="http://www.w3.org/2000/svg" width="8" height="8"><rect width="8" height="8" fill="blue"/></svg>"#
    }

    #[test]
    fn svg_extension_previews_as_an_image_not_text() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["icon.svg", "icon.SVG", "icon.svgz"] {
            let bytes: Vec<u8> = if name.ends_with('z') || name.ends_with('Z') {
                use flate2::write::GzEncoder;
                use flate2::Compression;
                use std::io::Write;
                let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
                encoder.write_all(blue_svg()).unwrap();
                encoder.finish().unwrap()
            } else {
                blue_svg().to_vec()
            };
            let path = write_file(&dir, name, &bytes);
            let preview = load(&path, PreviewLimits::default()).unwrap();
            let image = preview.image.as_ref().expect(name);
            assert_eq!(
                image.format,
                crate::image_preview::ImageFormat::Svg,
                "{name}"
            );
            assert!(preview.content.is_empty(), "{name}");
            assert!(preview.markdown_rtf.is_none(), "{name}");
        }

        let gz = {
            use flate2::write::GzEncoder;
            use flate2::Compression;
            use std::io::Write;
            let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
            encoder.write_all(blue_svg()).unwrap();
            encoder.finish().unwrap()
        };
        let gzip_svg = write_file(&dir, "gzip.svg", &gz);
        let preview = load(&gzip_svg, PreviewLimits::default()).unwrap();
        assert_eq!(
            preview.image.as_ref().unwrap().format,
            crate::image_preview::ImageFormat::Svg
        );
        assert!(preview.content.is_empty());

        let png = rgba_png(1, 1, &[9, 8, 7, 255]);
        let disguised = write_file(&dir, "pic.svg", &png);
        let preview = load(&disguised, PreviewLimits::default()).unwrap();
        assert_eq!(
            preview.image.as_ref().unwrap().format,
            crate::image_preview::ImageFormat::Png
        );
    }

    #[test]
    fn svg_file_over_the_byte_budget_is_not_parsed() {
        let dir = tempfile::tempdir().unwrap();
        let path = write_file(&dir, "big.svg", blue_svg());
        let mut limits = PreviewLimits::default();
        limits.svg.max_file_bytes = (blue_svg().len() as u64) - 1;
        let err = load(&path, limits).unwrap_err();
        assert!(matches!(
            err,
            PreviewError::Svg {
                error: SvgError::FileTooLarge { .. },
                ..
            }
        ));
        assert_eq!(err.header_status(), "Too large");
        assert!(err.wants_quick_info());
        assert!(err.user_message("big.svg").contains("too large"));
    }

    #[test]
    fn text_and_markdown_paths_ignore_svg_markup() {
        let dir = tempfile::tempdir().unwrap();
        let src = b"<svg xmlns='http://www.w3.org/2000/svg'><rect/></svg>\n# Title\n";
        let txt = write_file(&dir, "notes.txt", src);
        let preview = load(&txt, PreviewLimits::default()).unwrap();
        assert!(preview.image.is_none());
        assert!(preview.content.contains("<svg"));

        let md = write_file(&dir, "notes.md", b"# Title\n\nhello\n");
        let preview = load(&md, PreviewLimits::default()).unwrap();
        assert!(preview.image.is_none());
        assert!(preview.markdown_rtf.is_some());
    }

    #[test]
    fn extensionless_svg_sniff_does_not_steal_named_text() {
        let dir = tempfile::tempdir().unwrap();
        let path = write_file(&dir, "logo", blue_svg());
        let preview = load(&path, PreviewLimits::default()).unwrap();
        assert_eq!(
            preview.image.as_ref().unwrap().format,
            crate::image_preview::ImageFormat::Svg
        );

        let named = write_file(&dir, "logo.txt", blue_svg());
        let preview = load(&named, PreviewLimits::default()).unwrap();
        assert!(preview.image.is_none());
        assert!(preview.content.contains("<svg"));
    }

    #[test]
    fn cancelled_svg_load_matches_the_text_path() {
        let token = CancelToken::new();
        let stale = token.generate();
        let _live = token.generate();
        let dir = tempfile::tempdir().unwrap();
        let path = write_file(&dir, "icon.svg", blue_svg());
        assert_eq!(
            load_text_preview(&path, PreviewLimits::default(), &token, stale),
            Err(PreviewError::Cancelled)
        );
    }

    #[test]
    fn svg_error_uses_the_unsupported_view() {
        let err = PreviewError::svg(SvgError::Malformed);
        assert!(err.wants_quick_info());
        assert_eq!(err.header_status(), "Damaged");
        assert_eq!(
            err.user_message("icon.svg"),
            "icon.svg can't be previewed — this SVG looks damaged or isn't valid SVG"
        );
        let with_info = err.with_quick_info(QuickInfo {
            type_name: Some("SVG File".to_string()),
            size_bytes: Some(12),
            modified: None,
        });
        assert_eq!(
            with_info.quick_info().unwrap().type_name.as_deref(),
            Some("SVG File")
        );
    }

    #[test]
    fn html_extension_detection_is_only_html_and_htm() {
        assert!(is_html_path(Path::new("page.html")));
        assert!(is_html_path(Path::new("page.HTML")));
        assert!(is_html_path(Path::new("page.Html")));
        assert!(is_html_path(Path::new("page.htm")));
        assert!(is_html_path(Path::new("page.HTM")));
        assert!(is_html_path(Path::new("page.Htm")));
        assert!(is_html_path(&PathBuf::from("dir").join("file.html")));
        assert!(is_html_path(&PathBuf::from("dir").join("file.HTM")));
        assert!(is_html_path(Path::new(r"C:\docs\page.HTML")));
        assert!(is_html_path(Path::new(r"C:\docs\page.htm")));
        // A leading dot is the whole name. Path::extension does not see it.
        assert!(is_html_path(Path::new(".html")));
        assert!(is_html_path(Path::new(".HTML")));
        assert!(is_html_path(Path::new(".htm")));
        assert!(is_html_path(Path::new(".HTM")));
        assert!(is_html_path(&PathBuf::from("dir").join(".html")));

        assert!(!is_html_path(Path::new("page.htmlx")));
        assert!(!is_html_path(Path::new("page.HTMLX")));
        assert!(!is_html_path(Path::new("page.xhtml")));
        assert!(!is_html_path(Path::new("page.XHTML")));
        assert!(!is_html_path(Path::new(".htmlx")));
        assert!(!is_html_path(Path::new(".xhtml")));
        assert!(!is_html_path(Path::new("page.html.txt")));
        assert!(!is_html_path(Path::new("page.html.bak")));
        assert!(!is_html_path(Path::new("html")));
        assert!(!is_html_path(Path::new("htm")));
        assert!(!is_html_path(Path::new("notes.md")));
        assert!(!is_html_path(Path::new("notes.markdown")));
        assert!(!is_html_path(Path::new("notes.txt")));
        assert!(!is_html_path(Path::new("icon.svg")));
        assert!(!is_html_path(Path::new("icon.svgz")));
        assert!(!is_html_path(Path::new("doc.pdf")));
        assert!(!is_html_path(Path::new("photo.png")));
        assert!(!is_html_path(Path::new(".gitignore")));
        assert_eq!(denied_kind(Path::new("page.html")), None);
        assert_eq!(denied_kind(Path::new("page.HTM")), None);
        assert_eq!(HTML_SOURCE_STATUS, "HTML source");
    }

    fn sample_html() -> &'static [u8] {
        b"<!DOCTYPE html>\n<html>\n<body><p>Hello <b>world</b></p></body>\n</html>\n"
    }

    #[test]
    fn html_file_previews_as_source_text() {
        let dir = tempfile::tempdir().unwrap();
        let src = sample_html();
        for name in ["page.html", "page.HTML", "page.htm", "page.HTM"] {
            let path = write_file(&dir, name, src);
            let preview = load(&path, PreviewLimits::default()).unwrap();
            assert!(preview.image.is_none(), "{name}");
            assert!(preview.markdown_rtf.is_none(), "{name}");
            assert_eq!(preview.pdf_pages, 0, "{name}");
            assert!(!preview.truncated, "{name}");
            assert!(preview.content.contains("<!DOCTYPE html>"), "{name}");
            assert!(preview.content.contains("<html>"), "{name}");
            assert!(preview.content.contains("<b>world</b>"), "{name}");
            assert!(preview.content.contains("</html>"), "{name}");
            assert!(!preview.content.contains(r"\b"), "{name}");

            let same = write_file(&dir, "same.txt", src);
            let text = load(&same, PreviewLimits::default()).unwrap();
            assert_eq!(preview.content, text.content, "{name}");
            assert_eq!(preview.line_count, text.line_count, "{name}");
            assert_eq!(preview.total_bytes, text.total_bytes, "{name}");
            assert_eq!(preview.truncation, text.truncation, "{name}");
            assert_eq!(preview_text(&preview), preview_text(&text), "{name}");

            let presented = crate::chrome::chrome_for_text(&path, &preview);
            assert_eq!(
                presented.kind(),
                crate::chrome::WindowKind::Content,
                "{name}"
            );
            assert!(
                presented.header().details.ends_with(" · HTML source"),
                "{name}: {}",
                presented.header().details
            );
            match &presented {
                crate::chrome::Presented::Text { body, .. } => {
                    assert!(body.contains("<b>world</b>"), "{name}");
                    assert_eq!(body, &preview_text(&preview), "{name}");
                }
                _ => panic!("expected the EDIT text chrome for {name}"),
            }
        }

        let crlf = write_file(&dir, "win.html", b"<p>Hello</p>\r\n<p>Again</p>\r\n");
        let preview = load(&crlf, PreviewLimits::default()).unwrap();
        assert_eq!(preview.content, "<p>Hello</p>\r\n<p>Again</p>");
        assert!(preview.markdown_rtf.is_none());
        assert!(preview.content.contains("<p>"));
    }

    #[test]
    fn html_over_the_text_caps_truncates_like_text() {
        let dir = tempfile::tempdir().unwrap();
        let mut big = Vec::new();
        big.extend_from_slice(b"<html><body>");
        big.resize(big.len() + 80 * 1024, b'a');
        big.extend_from_slice(b"</body></html>");
        let html = write_file(&dir, "big.html", &big);
        let txt = write_file(&dir, "big.txt", &big);
        let html_preview = load(&html, PreviewLimits::default()).unwrap();
        let text_preview = load(&txt, PreviewLimits::default()).unwrap();
        assert!(html_preview.truncated);
        assert!(html_preview.markdown_rtf.is_none());
        assert!(html_preview.image.is_none());
        assert_eq!(html_preview.content, text_preview.content);
        assert_eq!(html_preview.truncation, text_preview.truncation);
        assert_eq!(html_preview.line_count, text_preview.line_count);
        assert_eq!(html_preview.total_bytes, text_preview.total_bytes);
        assert_eq!(
            html_preview.truncation.as_ref().unwrap().bytes_shown,
            DEFAULT_MAX_BYTES as u64
        );
        assert!(html_preview.content.starts_with("<html><body>"));
        assert!(!html_preview.content.contains("</body></html>"));
        let notice = preview_text(&html_preview);
        assert_eq!(notice, preview_text(&text_preview));
        assert!(notice.starts_with("Showing the first 64 KB"));
        let presented = crate::chrome::chrome_for_text(&html, &html_preview);
        assert!(presented.header().details.contains("(truncated)"));
        assert!(presented.header().details.ends_with(" · HTML source"));
        assert_eq!(presented.kind(), crate::chrome::WindowKind::Content);

        let mut lines = String::from("<ul>\n");
        for i in 0..2_500 {
            lines.push_str("<li>");
            lines.push_str(&i.to_string());
            lines.push_str("</li>\n");
        }
        lines.push_str("</ul>\n");
        assert!(
            lines.len() < DEFAULT_MAX_BYTES,
            "line-cap fixture must stay inside the byte cap"
        );
        let html = write_file(&dir, "lines.html", lines.as_bytes());
        let txt = write_file(&dir, "lines.txt", lines.as_bytes());
        let html_preview = load(&html, PreviewLimits::default()).unwrap();
        let text_preview = load(&txt, PreviewLimits::default()).unwrap();
        assert!(html_preview.truncated);
        assert_eq!(html_preview.line_count, DEFAULT_MAX_LINES);
        assert_eq!(html_preview.line_count, text_preview.line_count);
        assert_eq!(html_preview.content, text_preview.content);
        assert_eq!(html_preview.truncation, text_preview.truncation);
        assert!(html_preview.content.starts_with("<ul>\r\n<li>0</li>"));
        assert!(html_preview.content.contains("<li>1998</li>"));
        assert!(!html_preview.content.contains("<li>1999</li>"));
        assert!(!html_preview.content.contains("</ul>"));
        assert_eq!(preview_text(&html_preview), preview_text(&text_preview));
        assert!(preview_text(&html_preview).starts_with("Showing the first 2,000 of "));
        let presented = crate::chrome::chrome_for_text(&html, &html_preview);
        assert_eq!(
            presented.header().details,
            format!(
                "{} · HTML source",
                crate::chrome::format_header_details(
                    html_preview.total_bytes,
                    html_preview.line_count as u64,
                    true
                )
            )
        );
    }

    #[test]
    fn html_binary_sniff_fails_like_other_text() {
        let dir = tempfile::tempdir().unwrap();
        let cases: &[(&str, &[u8])] = &[
            ("page.html", b"<html>\x00binary"),
            ("page.HTM", b"<html>\x00"),
            ("page.htm", b"<p>\xFF</p>"),
            ("PAGE.HTML", b"\x00<html>"),
        ];
        for (name, bytes) in cases {
            let path = write_file(&dir, name, bytes);
            let err = load(&path, PreviewLimits::default()).unwrap_err();
            let txt = write_file(&dir, "same.txt", bytes);
            let text_err = load(&txt, PreviewLimits::default()).unwrap_err();
            assert_eq!(err, PreviewError::binary(), "{name}");
            assert_eq!(err, text_err, "{name}");
            assert!(err.wants_quick_info(), "{name}");
            assert_eq!(err.header_status(), "Not text", "{name}");
            assert_eq!(
                err.user_message(name),
                format!("{name} doesn't look like text"),
                "{name}"
            );
            let presented = crate::chrome::chrome_for_error(&path, &err);
            assert_eq!(presented.kind(), crate::chrome::WindowKind::Message);
            assert_eq!(presented.header().details, "Not text");
            let message = presented.message().unwrap();
            assert_eq!(message, format!("{name} doesn't look like text"));
        }

        let html = write_file(&dir, "empty.html", b"");
        let txt = write_file(&dir, "empty.txt", b"");
        assert_eq!(
            load(&html, PreviewLimits::default()).unwrap_err(),
            PreviewError::Empty
        );
        assert_eq!(
            load(&txt, PreviewLimits::default()).unwrap_err(),
            PreviewError::Empty
        );
    }

    #[test]
    fn html_does_not_take_markdown_pdf_or_svg() {
        let dir = tempfile::tempdir().unwrap();
        let src = b"# Title\n\n<html><script>alert(1)</script><b>bold</b></html>\n";
        let html = write_file(&dir, "page.html", src);
        let md = write_file(&dir, "page.md", src);
        let html_preview = load(&html, PreviewLimits::default()).unwrap();
        let md_preview = load(&md, PreviewLimits::default()).unwrap();
        assert!(html_preview.markdown_rtf.is_none());
        assert!(html_preview.image.is_none());
        assert!(html_preview.content.contains("<script>alert(1)</script>"));
        assert!(html_preview.content.contains("# Title"));
        assert!(html_preview.content.contains("<b>bold</b>"));
        assert!(md_preview.markdown_rtf.is_some());
        assert!(md_preview.image.is_none());

        let pdf_bytes = b"%PDF-1.4\n<html></html>\n";
        let html = write_file(&dir, "page.htm", pdf_bytes);
        let pdf = write_file(&dir, "page.pdf", pdf_bytes);
        let html_preview = load(&html, PreviewLimits::default()).unwrap();
        assert!(html_preview.image.is_none());
        assert!(html_preview.markdown_rtf.is_none());
        assert!(html_preview.content.contains("%PDF-1.4"));
        assert!(html_preview.content.contains("<html></html>"));
        let pdf_err = load(&pdf, PreviewLimits::default()).unwrap_err();
        assert!(pdf_err.is_pdf());
        assert!(pdf_err.is_pdf_placeholder());

        let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="8" height="8"><rect width="8" height="8" fill="blue"/></svg>"#;
        let html = write_file(&dir, "icon.html", svg);
        let icon = write_file(&dir, "icon.svg", svg);
        let html_preview = load(&html, PreviewLimits::default()).unwrap();
        assert!(html_preview.image.is_none());
        assert!(html_preview.markdown_rtf.is_none());
        assert!(html_preview.content.contains("<svg"));
        assert!(html_preview.content.contains("fill=\"blue\""));
        assert!(html_preview.content.contains("</svg>"));
        let icon_preview = load(&icon, PreviewLimits::default()).unwrap();
        assert_eq!(
            icon_preview.image.as_ref().unwrap().format,
            crate::image_preview::ImageFormat::Svg
        );

        let png = rgba_png(1, 1, &[9, 8, 7, 255]);
        let as_html = write_file(&dir, "pic.html", &png);
        let as_txt = write_file(&dir, "pic.txt", &png);
        let html_img = load(&as_html, PreviewLimits::default()).unwrap();
        let txt_img = load(&as_txt, PreviewLimits::default()).unwrap();
        assert_eq!(
            html_img.image.as_ref().unwrap().format,
            crate::image_preview::ImageFormat::Png
        );
        assert_eq!(
            txt_img.image.as_ref().unwrap().format,
            crate::image_preview::ImageFormat::Png
        );
        assert!(html_img.content.is_empty());
        assert!(html_img.markdown_rtf.is_none());
        assert_eq!(html_img.pdf_pages, 0);

        for name in ["page.htmlx", "page.xhtml", "page.HTMLX", "page.XHTML"] {
            let path = write_file(&dir, name, sample_html());
            let preview = load(&path, PreviewLimits::default()).unwrap();
            assert!(preview.content.contains("<b>world</b>"), "{name}");
            assert!(preview.markdown_rtf.is_none(), "{name}");
            assert!(preview.image.is_none(), "{name}");
            let presented = crate::chrome::chrome_for_text(&path, &preview);
            assert_eq!(
                presented.kind(),
                crate::chrome::WindowKind::Content,
                "{name}"
            );
            assert!(
                !presented.header().details.contains("HTML"),
                "{name}: {}",
                presented.header().details
            );
        }
    }

    #[test]
    fn cancelled_html_load_matches_text() {
        let token = CancelToken::new();
        let stale = token.generate();
        let live = token.generate();
        assert!(token.is_cancelled(&stale));
        assert!(!token.is_cancelled(&live));

        let dir = tempfile::tempdir().unwrap();
        let html = write_file(&dir, "page.html", sample_html());
        let txt = write_file(&dir, "page.txt", sample_html());
        assert_eq!(
            load_text_preview(&html, PreviewLimits::default(), &token, stale),
            Err(PreviewError::Cancelled)
        );
        assert_eq!(
            load_text_preview(&txt, PreviewLimits::default(), &token, stale),
            Err(PreviewError::Cancelled)
        );
        let preview = load_text_preview(&html, PreviewLimits::default(), &token, live).unwrap();
        assert!(preview.content.contains("<b>world</b>"));
        assert!(preview.markdown_rtf.is_none());
        assert_eq!(preview.line_count, 4);
    }

    fn stored_zip(members: &[(&str, &[u8])]) -> Vec<u8> {
        let mut local = Vec::new();
        let mut cd = Vec::new();
        for (name, data) in members {
            let offset = u32::try_from(local.len()).unwrap();
            let name_b = name.as_bytes();
            let size = u32::try_from(data.len()).unwrap();
            local.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
            local.extend_from_slice(&20u16.to_le_bytes());
            local.extend_from_slice(&0u16.to_le_bytes());
            local.extend_from_slice(&0u16.to_le_bytes());
            local.extend_from_slice(&0u16.to_le_bytes());
            local.extend_from_slice(&0u16.to_le_bytes());
            local.extend_from_slice(&0u32.to_le_bytes());
            local.extend_from_slice(&size.to_le_bytes());
            local.extend_from_slice(&size.to_le_bytes());
            local.extend_from_slice(&u16::try_from(name_b.len()).unwrap().to_le_bytes());
            local.extend_from_slice(&0u16.to_le_bytes());
            local.extend_from_slice(name_b);
            local.extend_from_slice(data);
            cd.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
            cd.extend_from_slice(&20u16.to_le_bytes());
            cd.extend_from_slice(&20u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u32.to_le_bytes());
            cd.extend_from_slice(&size.to_le_bytes());
            cd.extend_from_slice(&size.to_le_bytes());
            cd.extend_from_slice(&u16::try_from(name_b.len()).unwrap().to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u32.to_le_bytes());
            cd.extend_from_slice(&offset.to_le_bytes());
            cd.extend_from_slice(name_b);
        }
        let cd_off = u32::try_from(local.len()).unwrap();
        let cd_size = u32::try_from(cd.len()).unwrap();
        let count = u16::try_from(members.len()).unwrap();
        let mut out = local;
        out.extend(cd);
        out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&count.to_le_bytes());
        out.extend_from_slice(&count.to_le_bytes());
        out.extend_from_slice(&cd_size.to_le_bytes());
        out.extend_from_slice(&cd_off.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out
    }

    #[test]
    fn zip_extension_is_detected_and_other_archives_stay_denied() {
        assert!(is_zip_path(Path::new("archive.zip")));
        assert!(is_zip_path(Path::new("archive.ZIP")));
        assert!(is_zip_path(Path::new(r"C:\temp\photos.Zip")));
        assert!(is_zip_path(Path::new(".zip")));
        assert!(!is_zip_path(Path::new("archive.zipx")));
        assert!(!is_zip_path(Path::new("notes.txt")));
        assert!(!is_zip_path(Path::new("pack.7z")));
        assert!(!is_zip_path(Path::new("old.rar")));
        assert!(!is_zip_path(Path::new("files.tar")));
        assert!(!is_zip_path(Path::new("files.gz")));
        assert_eq!(denied_kind(Path::new("archive.zip")), None);
        assert_eq!(denied_kind(Path::new("archive.ZIP")), None);
        assert_eq!(denied_kind(Path::new("pack.7z")), Some(DeniedKind::Binary));
        assert_eq!(denied_kind(Path::new("old.RAR")), Some(DeniedKind::Binary));
        assert_eq!(
            denied_kind(Path::new("files.tar")),
            Some(DeniedKind::Binary)
        );
        assert_eq!(denied_kind(Path::new("ball.gz")), Some(DeniedKind::Binary));
        assert_eq!(denied_kind(Path::new("app.exe")), Some(DeniedKind::Binary));
    }

    #[test]
    fn folder_load_lists_folders_first_and_a_zip_uses_the_same_view() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("photos");
        fs::create_dir(&folder).unwrap();
        fs::create_dir(folder.join("Sub")).unwrap();
        fs::write(folder.join("b.txt"), b"hello").unwrap();
        fs::write(folder.join("A.TXT"), b"x").unwrap();
        let preview = load(&folder, PreviewLimits::default()).unwrap();
        assert_eq!(preview.listing_details.as_deref(), Some("3 items · Folder"));
        let sub_at = preview.content.find("Sub").unwrap();
        let a_at = preview.content.find("A.TXT").unwrap();
        let b_at = preview.content.find("b.txt").unwrap();
        assert!(sub_at < a_at && a_at < b_at, "{}", preview.content);
        assert!(preview.content.contains('\u{2014}'), "{}", preview.content);
        let presented = crate::chrome::chrome_for_text(&folder, &preview);
        assert_eq!(presented.kind(), crate::chrome::WindowKind::Content);
        assert_eq!(presented.header().details, "3 items · Folder");

        let bytes = stored_zip(&[("b.txt", b"hi"), ("Sub/", b""), ("A.TXT", b"x")]);
        for name in ["pack.zip", "pack.ZIP"] {
            let path = write_file(&dir, name, &bytes);
            let preview = load(&path, PreviewLimits::default()).unwrap();
            assert_eq!(
                preview.listing_details.as_deref(),
                Some("3 items · ZIP"),
                "{name}"
            );
            assert!(preview.content.contains("Sub"), "{name}");
            assert!(preview.image.is_none(), "{name}");
            let presented = crate::chrome::chrome_for_text(&path, &preview);
            assert_eq!(presented.header().details, "3 items · ZIP");
        }

        let empty = write_file(&dir, "empty.zip", &stored_zip(&[]));
        let preview = load(&empty, PreviewLimits::default()).unwrap();
        assert_eq!(preview.listing_details.as_deref(), Some("0 items · ZIP"));
        assert_eq!(preview.content, "0 items");

        let broken = write_file(&dir, "broken.ZIP", b"not a zip");
        let err = load(&broken, PreviewLimits::default()).unwrap_err();
        assert_eq!(err, PreviewError::zip_list(ZipListFail::Damaged));
        assert!(err.wants_quick_info());
        assert_eq!(err.header_status(), "Not a ZIP");
        assert!(err.user_message("broken.ZIP").contains("isn't a valid ZIP"));

        let seven = write_file(&dir, "pack.7z", b"hello");
        assert_eq!(
            load(&seven, PreviewLimits::default()),
            Err(PreviewError::denied(DeniedKind::Binary))
        );

        let (token, stale) = live_token();
        let _live = token.generate();
        assert_eq!(
            load_text_preview(&folder, PreviewLimits::default(), &token, stale),
            Err(PreviewError::Cancelled)
        );
        assert_eq!(
            load_text_preview(&empty, PreviewLimits::default(), &token, stale),
            Err(PreviewError::Cancelled)
        );
    }

    #[test]
    fn folder_load_does_not_descend_into_a_symlink() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("root");
        fs::create_dir(&root).unwrap();
        let real = root.join("real");
        fs::create_dir(&real).unwrap();
        fs::write(real.join("secret-child.txt"), b"x").unwrap();
        let link = root.join("link");
        #[cfg(unix)]
        std::os::unix::fs::symlink(&real, &link).unwrap();
        #[cfg(windows)]
        {
            if std::os::windows::fs::symlink_dir(&real, &link).is_err() {
                return;
            }
        }
        let preview = load(&root, PreviewLimits::default()).unwrap();
        assert!(preview.content.contains("link"), "{}", preview.content);
        assert!(
            !preview.content.contains("secret-child"),
            "{}",
            preview.content
        );
        let link_at = preview.content.find("link").unwrap();
        let real_at = preview.content.find("real").unwrap();
        assert!(
            real_at < link_at,
            "real dir sorts as a folder: {}",
            preview.content
        );
    }
}
