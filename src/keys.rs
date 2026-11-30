//! Keyboard policy for the low-level hook.
//!
//! The hook thread collects booleans, a tick, and the desktop icon
//! selection count when that list is focused. [`decide_hook_key`] turns
//! that into an action. Timing helpers take the tick as an input so
//! wraparound can be tested without a clock.

/// Explorer's top-level window class (`CabinetWClass`).
pub const CLASS_CABINET: &str = "CabinetWClass";
/// Common file dialog top-level class (`#32770`).
pub const CLASS_DIALOG: &str = "#32770";
/// Explorer's file list (`DirectUIHWND`).
pub const CLASS_EXPLORER_LIST: &str = "DirectUIHWND";
/// Desktop host. Holds `SHELLDLL_DefView` until a slideshow or Win+Tab moves it.
pub const CLASS_PROGMAN: &str = "Progman";
/// Alternate desktop host after the wallpaper engine re-parents `SHELLDLL_DefView`.
pub const CLASS_WORKERW: &str = "WorkerW";
/// Shell folder view that parents the desktop icon list.
pub const CLASS_DEF_VIEW: &str = "SHELLDLL_DefView";
/// Desktop icon list. Window text is [`DESKTOP_LIST_TITLE`].
pub const CLASS_DESKTOP_LIST: &str = "SysListView32";
/// Label-edit / rename box. Space must type a space, not open a preview.
pub const CLASS_EDIT: &str = "Edit";
/// Taskbar. Space is never taken.
pub const CLASS_TASKBAR: &str = "Shell_TrayWnd";
/// Preview window class. Space toggles while it is in front.
pub const CLASS_PREVIEW: &str = "SpacepeekPreview";
/// `GetWindowText` of the desktop `SysListView32`.
pub const DESKTOP_LIST_TITLE: &str = "FolderView";

/// Where the focused control sits for Space-to-preview.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShellSurface {
    /// File Explorer list: `CabinetWClass` with `DirectUIHWND` focused.
    Explorer,
    /// Desktop icon list: `Progman` or `WorkerW`, `SysListView32` FolderView focused.
    Desktop,
    /// Common file dialog list: `#32770`, `DirectUIHWND` focused, parent
    /// `SHELLDLL_DefView`. The filename box, search box, address bar, and
    /// folder tree are [`ShellSurface::Other`].
    Dialog,
    /// Anything else, including a rename Edit, the taskbar, and an empty Progman.
    Other,
}

impl ShellSurface {
    /// True when the item list is focused. Arrows and type-ahead use that.
    /// Space does too, unless the desktop selection count is known to be zero.
    pub const fn list_focused(self) -> bool {
        matches!(self, Self::Explorer | Self::Desktop | Self::Dialog)
    }
}

/// `Progman`, or `WorkerW` after the desktop view has been re-parented.
pub fn is_desktop_host_class(class: &str) -> bool {
    class == CLASS_PROGMAN || class == CLASS_WORKERW
}

/// Top-level class that may keep a desktop-origin preview alive.
pub fn is_desktop_foreground_class(class: &str) -> bool {
    is_desktop_host_class(class)
}

/// Classify a focused control from window class names.
///
/// `focus_title` is the focused window's text. The desktop list is titled
/// [`DESKTOP_LIST_TITLE`]. `None` means the title was not read: a matching
/// class triple is still [`ShellSurface::Desktop`]. A title that is not
/// `FolderView` is [`ShellSurface::Other`], so a stray `SysListView32` is not
/// treated as the desktop.
///
/// A common file dialog is `#32770` with `DirectUIHWND` focused and parent
/// `SHELLDLL_DefView`. An empty or unread parent class stays
/// [`ShellSurface::Other`]. Explorer and desktop do not consult that rule.
pub fn classify_shell_surface(
    foreground_class: &str,
    focus_class: &str,
    focus_parent_class: &str,
    focus_title: Option<&str>,
) -> ShellSurface {
    if foreground_class == CLASS_CABINET && focus_class == CLASS_EXPLORER_LIST {
        return ShellSurface::Explorer;
    }
    if is_desktop_host_class(foreground_class)
        && focus_class == CLASS_DESKTOP_LIST
        && focus_parent_class == CLASS_DEF_VIEW
        && focus_title
            .map(|title| title == DESKTOP_LIST_TITLE)
            .unwrap_or(true)
    {
        return ShellSurface::Desktop;
    }
    if foreground_class == CLASS_DIALOG
        && focus_class == CLASS_EXPLORER_LIST
        && focus_parent_class == CLASS_DEF_VIEW
    {
        return ShellSurface::Dialog;
    }
    ShellSurface::Other
}

#[derive(Debug, Clone)]
pub struct FocusContext {
    pub foreground_class: String,
    pub focus_class: String,
    /// Parent of the focused control. Empty when it was not read.
    /// Desktop classification uses this (`SHELLDLL_DefView`).
    pub focus_parent_class: String,
    /// Window text of the focused control. Empty when it was not read.
    pub focus_title: String,
    /// A preview session is active (loading, pending show, or on screen).
    pub preview_visible: bool,
    pub modifiers_down: bool,
    /// Explorer type-ahead still owns the next Space.
    pub typeahead_active: bool,
}

/// How visible the preview session is to the keyboard hook.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum SessionPhase {
    Hidden = 0,
    /// Load in flight, or content ready, and the window is not on screen.
    Pending = 1,
    /// The preview window is on screen, including while a new file reloads.
    Visible = 2,
}

impl SessionPhase {
    pub const fn from_code(code: u8) -> Self {
        match code {
            1 => SessionPhase::Pending,
            2 => SessionPhase::Visible,
            _ => SessionPhase::Hidden,
        }
    }

    pub const fn is_hidden(self) -> bool {
        matches!(self, SessionPhase::Hidden)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Modifiers {
    pub ctrl: bool,
    pub alt: bool,
    pub win: bool,
    pub shift: bool,
}

impl Modifiers {
    pub const NONE: Self = Self {
        ctrl: false,
        alt: false,
        win: false,
        shift: false,
    };

    /// Shift is included. Space and Esc with any of these modifiers pass through.
    pub const fn blocks_preview_toggle(self) -> bool {
        self.ctrl || self.alt || self.win || self.shift
    }

    /// Ctrl, Alt, or the Windows key. Shift still produces a typed character.
    pub const fn command(self) -> bool {
        self.ctrl || self.alt || self.win
    }
}

impl Default for Modifiers {
    fn default() -> Self {
        Self::NONE
    }
}

/// How many icons the desktop `SysListView32` reports as selected.
///
/// Explorer never sets [`DesktopSelection::Known`]. Its list is not a
/// cross-process list view, and the hook does not send it
/// `LVM_GETSELECTEDCOUNT`. [`DesktopSelection::Unknown`] means the desktop
/// query timed out or failed: Space is taken, which is the previous behaviour.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DesktopSelection {
    /// `LVM_GETSELECTEDCOUNT` succeeded. Zero means no icon is selected.
    Known(u32),
    /// Not the desktop, or the call timed out or failed.
    #[default]
    Unknown,
}

/// Milliseconds `SendMessageTimeoutW` may block while reading that count.
/// A timeout is [`DesktopSelection::Unknown`], and Space is taken.
pub const DESKTOP_SELECTION_TIMEOUT_MS: u32 = 30;

/// Everything the hook knows when a key goes down, without Win32 types.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HookContext {
    pub phase: SessionPhase,
    /// Item list is focused: Explorer, the desktop, or a common file dialog.
    pub explorer_list_focused: bool,
    /// Focused shell surface. [`HookContext::desktop_selection`] changes
    /// Space only when this is [`ShellSurface::Desktop`].
    pub surface: ShellSurface,
    /// Desktop icon selection. Explorer leaves this [`DesktopSelection::Unknown`].
    pub desktop_selection: DesktopSelection,
    pub preview_is_foreground: bool,
    pub origin_is_foreground: bool,
    /// The open session started in a common file dialog. Esc while that
    /// preview is still pending is swallowed: a passed-through Esc would
    /// cancel the dialog. False for Explorer, the desktop, and while no
    /// session is open.
    pub origin_is_dialog: bool,
    pub modifiers: Modifiers,
    pub typeahead_active: bool,
    /// The on-screen preview is a still image. Text, errors, and a hidden
    /// window leave this false. Zoom keys are taken only when it is set and
    /// the session is [`SessionPhase::Visible`].
    pub image_visible: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HookKey {
    Space,
    Esc,
    Nav(NavKey),
    Zoom(ZoomKey),
}

/// Keys that zoom an image. Digits other than `0` and `1` are not here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ZoomKey {
    /// `+`, including the key `VK_OEM_PLUS` and numpad `VK_ADD`.
    In,
    /// `-`, including `VK_OEM_MINUS` and numpad `VK_SUBTRACT`.
    Out,
    /// `0` and numpad `0`. Fit to the window.
    Fit,
    /// `1` and numpad `1`. Actual size.
    Actual,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NavKey {
    Left,
    Right,
    Up,
    Down,
    PageUp,
    PageDown,
    Home,
    End,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScrollOp {
    PageUp,
    PageDown,
    Top,
    Bottom,
}

impl ScrollOp {
    pub const fn code(self) -> u8 {
        match self {
            ScrollOp::PageUp => 1,
            ScrollOp::PageDown => 2,
            ScrollOp::Top => 3,
            ScrollOp::Bottom => 4,
        }
    }

    pub const fn from_code(code: u8) -> Option<Self> {
        match code {
            1 => Some(ScrollOp::PageUp),
            2 => Some(ScrollOp::PageDown),
            3 => Some(ScrollOp::Top),
            4 => Some(ScrollOp::Bottom),
            _ => None,
        }
    }
}

/// Image zoom posted to the UI thread. One keyboard step; the wheel sends its
/// own notch count.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ZoomOp {
    In,
    Out,
    Fit,
    Actual,
}

impl ZoomOp {
    pub const fn code(self) -> u8 {
        match self {
            ZoomOp::In => 1,
            ZoomOp::Out => 2,
            ZoomOp::Fit => 3,
            ZoomOp::Actual => 4,
        }
    }

    pub const fn from_code(code: u8) -> Option<Self> {
        match code {
            1 => Some(ZoomOp::In),
            2 => Some(ZoomOp::Out),
            3 => Some(ZoomOp::Fit),
            4 => Some(ZoomOp::Actual),
            _ => None,
        }
    }
}

/// What the low-level hook should do with one key event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HookDecision {
    /// Deliver the key unchanged.
    Pass,
    /// Open or close the preview. Post Space and swallow the key.
    Space,
    /// Post Esc and swallow the key. Closes a visible preview. Also cancels
    /// a pending preview whose origin is a common file dialog, so Esc cannot
    /// dismiss that dialog.
    Dismiss,
    /// Cancel a preview that is not on screen yet. Post Esc and do not swallow,
    /// so Explorer still sees the key.
    CancelPending,
    /// Explorer keeps the key (it moves the selection). The UI re-reads the
    /// selection after it has been applied.
    FollowSelection,
    /// Swallow the key and scroll the preview text.
    Scroll(ScrollOp),
    /// Swallow the key and zoom the image. Not recorded as type-ahead.
    Zoom(ZoomOp),
}

/// Key to action while a preview is hidden, pending, or visible.
///
/// Arrow keys are not remapped per view. They are delivered to Explorer, and
/// the preview reloads only when the selected path changes. In Details view,
/// Left and Right often leave the file in place.
pub fn decide_hook_key(ctx: &HookContext, key: HookKey) -> HookDecision {
    match key {
        HookKey::Space => decide_space(ctx),
        HookKey::Esc => decide_esc(ctx),
        HookKey::Nav(nav) => decide_nav(ctx, nav),
        HookKey::Zoom(zoom) => decide_zoom(ctx, zoom),
    }
}

/// `+` / `-` / `0` / `1` zoom only while an image is on screen and the key
/// would otherwise hit Explorer's list (or the preview itself has focus).
/// Ctrl, Alt, and the Windows key pass through. Shift does not: the main `+`
/// key is Shift+`VK_OEM_PLUS`.
fn decide_zoom(ctx: &HookContext, key: ZoomKey) -> HookDecision {
    if ctx.modifiers.command() {
        return HookDecision::Pass;
    }
    let in_session = ctx.explorer_list_focused || ctx.preview_is_foreground;
    if ctx.phase == SessionPhase::Visible && ctx.image_visible && in_session {
        HookDecision::Zoom(zoom_op(key))
    } else {
        HookDecision::Pass
    }
}

fn zoom_op(key: ZoomKey) -> ZoomOp {
    match key {
        ZoomKey::In => ZoomOp::In,
        ZoomKey::Out => ZoomOp::Out,
        ZoomKey::Fit => ZoomOp::Fit,
        ZoomKey::Actual => ZoomOp::Actual,
    }
}

fn decide_space(ctx: &HookContext) -> HookDecision {
    if ctx.modifiers.blocks_preview_toggle() {
        return HookDecision::Pass;
    }
    if ctx.phase != SessionPhase::Hidden && ctx.preview_is_foreground {
        return HookDecision::Space;
    }
    if ctx.typeahead_active && ctx.explorer_list_focused {
        return HookDecision::Pass;
    }
    // A confirmed empty desktop selection must reach the icon list. One or
    // more selected icons still take Space. Unknown (timeout or failure)
    // keeps the previous take-Space behaviour. Explorer never matches here.
    if ctx.surface == ShellSurface::Desktop
        && matches!(ctx.desktop_selection, DesktopSelection::Known(0))
    {
        return HookDecision::Pass;
    }
    if ctx.explorer_list_focused {
        HookDecision::Space
    } else {
        HookDecision::Pass
    }
}

fn decide_esc(ctx: &HookContext) -> HookDecision {
    if ctx.modifiers.blocks_preview_toggle() {
        return HookDecision::Pass;
    }
    match ctx.phase {
        SessionPhase::Visible if ctx.origin_is_foreground || ctx.preview_is_foreground => {
            HookDecision::Dismiss
        }
        // Explorer and the desktop still see Esc, which only clears their
        // own state. A file dialog treats that same key as Cancel.
        SessionPhase::Pending if ctx.origin_is_foreground && ctx.origin_is_dialog => {
            HookDecision::Dismiss
        }
        SessionPhase::Pending if ctx.origin_is_foreground => HookDecision::CancelPending,
        _ => HookDecision::Pass,
    }
}

fn decide_nav(ctx: &HookContext, key: NavKey) -> HookDecision {
    if ctx.modifiers.alt || ctx.modifiers.win {
        return HookDecision::Pass;
    }
    let in_session = ctx.explorer_list_focused || ctx.preview_is_foreground;
    if !in_session {
        return HookDecision::Pass;
    }
    match key {
        NavKey::PageUp | NavKey::PageDown | NavKey::Home | NavKey::End
            if ctx.phase == SessionPhase::Visible =>
        {
            // Ctrl+PageUp and Ctrl+PageDown switch Explorer tabs.
            if ctx.modifiers.ctrl && matches!(key, NavKey::PageUp | NavKey::PageDown) {
                return HookDecision::Pass;
            }
            match scroll_op(key) {
                Some(op) => HookDecision::Scroll(op),
                None => HookDecision::Pass,
            }
        }
        NavKey::Left | NavKey::Right | NavKey::Up | NavKey::Down
            if ctx.phase != SessionPhase::Hidden
                && ctx.explorer_list_focused
                && !ctx.modifiers.ctrl =>
        {
            HookDecision::FollowSelection
        }
        _ => HookDecision::Pass,
    }
}

fn scroll_op(key: NavKey) -> Option<ScrollOp> {
    match key {
        NavKey::PageUp => Some(ScrollOp::PageUp),
        NavKey::PageDown => Some(ScrollOp::PageDown),
        NavKey::Home => Some(ScrollOp::Top),
        NavKey::End => Some(ScrollOp::Bottom),
        NavKey::Left | NavKey::Right | NavKey::Up | NavKey::Down => None,
    }
}

pub fn should_intercept_space(ctx: &FocusContext) -> bool {
    matches!(
        decide_hook_key(&hook_context_from_focus(ctx), HookKey::Space),
        HookDecision::Space
    )
}

fn hook_context_from_focus(ctx: &FocusContext) -> HookContext {
    let title = if ctx.focus_title.is_empty() {
        None
    } else {
        Some(ctx.focus_title.as_str())
    };
    let surface = classify_shell_surface(
        &ctx.foreground_class,
        &ctx.focus_class,
        &ctx.focus_parent_class,
        title,
    );
    let explorer_list_focused = surface.list_focused();
    let preview_is_foreground = ctx.foreground_class == CLASS_PREVIEW;
    HookContext {
        // Space does not care whether the window is pending or already visible.
        phase: if ctx.preview_visible {
            SessionPhase::Visible
        } else {
            SessionPhase::Hidden
        },
        explorer_list_focused,
        surface,
        // Class names do not know the icon count. The hook fills this in
        // for [`ShellSurface::Desktop`] only. Tests set it directly.
        desktop_selection: DesktopSelection::Unknown,
        preview_is_foreground,
        origin_is_foreground: explorer_list_focused,
        origin_is_dialog: false,
        modifiers: if ctx.modifiers_down {
            Modifiers {
                ctrl: true,
                alt: true,
                win: true,
                shift: true,
            }
        } else {
            Modifiers::NONE
        },
        typeahead_active: ctx.typeahead_active,
        image_visible: false,
    }
}

/// What the low-level hook should do with an Esc key-down.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EscAction {
    /// Do not post, and do not swallow.
    Ignore,
    /// Post Esc so the in-flight load can cancel, and let Explorer see the key.
    CancelLoad,
    /// Post Esc and swallow it. The preview is on screen.
    Dismiss,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EscQuery {
    pub phase: SessionPhase,
    pub origin_is_foreground: bool,
    pub preview_is_foreground: bool,
    pub modifiers_down: bool,
}

/// Esc dismisses a visible preview when the origin Explorer (or the preview
/// itself) is in front. Esc cancels a not-yet-visible preview when that
/// Explorer is in front. Modifiers always pass the key through.
pub fn esc_action(query: EscQuery) -> EscAction {
    let ctx = HookContext {
        phase: query.phase,
        explorer_list_focused: query.origin_is_foreground,
        // Esc does not read the desktop selection count.
        surface: ShellSurface::Other,
        desktop_selection: DesktopSelection::Unknown,
        preview_is_foreground: query.preview_is_foreground,
        origin_is_foreground: query.origin_is_foreground,
        origin_is_dialog: false,
        modifiers: if query.modifiers_down {
            Modifiers {
                ctrl: true,
                alt: false,
                win: false,
                shift: false,
            }
        } else {
            Modifiers::NONE
        },
        typeahead_active: false,
        image_visible: false,
    };
    match decide_hook_key(&ctx, HookKey::Esc) {
        HookDecision::Dismiss => EscAction::Dismiss,
        HookDecision::CancelPending => EscAction::CancelLoad,
        _ => EscAction::Ignore,
    }
}

/// True when Esc should be swallowed. Cancel-during-load is [`esc_action`]:
/// that posts and does not swallow.
pub fn should_intercept_esc(query: EscQuery) -> bool {
    matches!(esc_action(query), EscAction::Dismiss)
}

/// Virtual-key codes the hook classifies itself. Win32 headers are not
/// available to the platform-independent crate.
const VK_BACK: u16 = 0x08;
const VK_TAB: u16 = 0x09;
const VK_RETURN: u16 = 0x0D;
const VK_ESCAPE: u16 = 0x1B;
const VK_SPACE: u16 = 0x20;
const VK_PRIOR: u16 = 0x21;
const VK_NEXT: u16 = 0x22;
const VK_END: u16 = 0x23;
const VK_HOME: u16 = 0x24;
const VK_LEFT: u16 = 0x25;
const VK_UP: u16 = 0x26;
const VK_RIGHT: u16 = 0x27;
const VK_DOWN: u16 = 0x28;
const VK_DELETE: u16 = 0x2E;
const VK_0: u16 = 0x30;
const VK_1: u16 = 0x31;
const VK_9: u16 = 0x39;
const VK_A: u16 = 0x41;
const VK_Z: u16 = 0x5A;
const VK_NUMPAD0: u16 = 0x60;
const VK_NUMPAD1: u16 = 0x61;
const VK_ADD: u16 = 0x6B;
const VK_SUBTRACT: u16 = 0x6D;
const VK_DIVIDE: u16 = 0x6F;
const VK_F1: u16 = 0x70;
const VK_F24: u16 = 0x87;
const VK_OEM_1: u16 = 0xBA;
const VK_OEM_PLUS: u16 = 0xBB;
const VK_OEM_MINUS: u16 = 0xBD;
const VK_OEM_3: u16 = 0xC0;
const VK_OEM_4: u16 = 0xDB;
const VK_OEM_8: u16 = 0xDF;
const VK_OEM_102: u16 = 0xE2;

pub fn hook_key_from_vk(vk: u16) -> Option<HookKey> {
    match vk {
        VK_SPACE => Some(HookKey::Space),
        VK_ESCAPE => Some(HookKey::Esc),
        VK_PRIOR => Some(HookKey::Nav(NavKey::PageUp)),
        VK_NEXT => Some(HookKey::Nav(NavKey::PageDown)),
        VK_END => Some(HookKey::Nav(NavKey::End)),
        VK_HOME => Some(HookKey::Nav(NavKey::Home)),
        VK_LEFT => Some(HookKey::Nav(NavKey::Left)),
        VK_UP => Some(HookKey::Nav(NavKey::Up)),
        VK_RIGHT => Some(HookKey::Nav(NavKey::Right)),
        VK_DOWN => Some(HookKey::Nav(NavKey::Down)),
        VK_OEM_PLUS | VK_ADD => Some(HookKey::Zoom(ZoomKey::In)),
        VK_OEM_MINUS | VK_SUBTRACT => Some(HookKey::Zoom(ZoomKey::Out)),
        VK_0 | VK_NUMPAD0 => Some(HookKey::Zoom(ZoomKey::Fit)),
        VK_1 | VK_NUMPAD1 => Some(HookKey::Zoom(ZoomKey::Actual)),
        _ => None,
    }
}

/// Type-ahead class for a key the hook has already decided.
///
/// An intercepted zoom key is [`TypeaheadKey::Ignored`], so `0` / `1` / `+` /
/// `-` do not arm Explorer's type-ahead timer while an image is showing.
/// A passed-through zoom key keeps the ordinary classification (those virtual
/// keys are plain characters, except under Ctrl, Alt, or the Windows key).
pub fn typeahead_for_decision(
    vk: u16,
    modifiers: Modifiers,
    decision: HookDecision,
) -> TypeaheadKey {
    if matches!(decision, HookDecision::Zoom(_)) {
        TypeaheadKey::Ignored
    } else {
        classify_typeahead_vk(vk, modifiers)
    }
}

/// How a key that reached the Explorer list affects the type-ahead timer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TypeaheadKey {
    /// Letter, digit, or punctuation. Arms or refreshes the timer.
    PlainChar,
    /// Backspace. Explorer edits the search string, so the timer refreshes.
    SearchEdit,
    /// A Space that was passed through because type-ahead was already active.
    PassedSpace,
    /// Navigation that ends Explorer's search.
    Cancels,
    /// Modifiers, function chords, and anything else. Does not arm or cancel.
    Ignored,
}

/// `GetDoubleClickTime() * 2`, kept inside a one-to-two second window.
/// The usual double-click time is 500 ms, which lands on one second.
pub const TYPEAHEAD_WINDOW_FLOOR_MS: u32 = 1000;
pub const TYPEAHEAD_WINDOW_CAP_MS: u32 = 2000;

pub fn typeahead_window_ms(double_click_ms: u32) -> u32 {
    double_click_ms
        .saturating_mul(2)
        .clamp(TYPEAHEAD_WINDOW_FLOOR_MS, TYPEAHEAD_WINDOW_CAP_MS)
}

/// Milliseconds from `earlier` to `later` on a wrapping 32-bit tick.
pub fn elapsed_ms(earlier: u32, later: u32) -> u32 {
    later.wrapping_sub(earlier)
}

pub fn within_ms(earlier: u32, later: u32, window_ms: u32) -> bool {
    elapsed_ms(earlier, later) < window_ms
}

pub fn classify_typeahead_vk(vk: u16, modifiers: Modifiers) -> TypeaheadKey {
    if modifiers.command() {
        return TypeaheadKey::Ignored;
    }
    if is_plain_char_vk(vk) {
        TypeaheadKey::PlainChar
    } else if vk == VK_BACK {
        TypeaheadKey::SearchEdit
    } else if cancels_typeahead_vk(vk) {
        TypeaheadKey::Cancels
    } else {
        TypeaheadKey::Ignored
    }
}

fn is_plain_char_vk(vk: u16) -> bool {
    (VK_0..=VK_9).contains(&vk)
        || (VK_A..=VK_Z).contains(&vk)
        || (VK_NUMPAD0..=VK_DIVIDE).contains(&vk)
        || (VK_OEM_1..=VK_OEM_3).contains(&vk)
        || (VK_OEM_4..=VK_OEM_8).contains(&vk)
        || vk == VK_OEM_102
}

fn cancels_typeahead_vk(vk: u16) -> bool {
    matches!(
        vk,
        VK_TAB
            | VK_RETURN
            | VK_ESCAPE
            | VK_PRIOR
            | VK_NEXT
            | VK_END
            | VK_HOME
            | VK_LEFT
            | VK_UP
            | VK_RIGHT
            | VK_DOWN
            | VK_DELETE
    ) || (VK_F1..=VK_F24).contains(&vk)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Typeahead {
    last_plain_tick: Option<u32>,
    window_ms: u32,
}

impl Typeahead {
    pub const fn new(window_ms: u32) -> Self {
        Self {
            last_plain_tick: None,
            window_ms,
        }
    }

    pub fn set_window_ms(&mut self, window_ms: u32) {
        self.window_ms = window_ms;
    }

    pub fn clear(&mut self) {
        self.last_plain_tick = None;
    }

    pub fn observe(&mut self, key: TypeaheadKey, tick: u32) {
        match key {
            TypeaheadKey::PlainChar | TypeaheadKey::SearchEdit | TypeaheadKey::PassedSpace => {
                self.last_plain_tick = Some(tick);
            }
            TypeaheadKey::Cancels => self.last_plain_tick = None,
            TypeaheadKey::Ignored => {}
        }
    }

    pub fn active(&self, tick: u32) -> bool {
        self.last_plain_tick
            .is_some_and(|last| within_ms(last, tick, self.window_ms))
    }
}

impl Default for Typeahead {
    fn default() -> Self {
        Self::new(TYPEAHEAD_WINDOW_FLOOR_MS)
    }
}

/// Coalesce arrow auto-repeat before re-reading Explorer's selection.
/// Also gives Explorer time to apply the key. This is a delay, not a measurement.
pub const NAV_RELOAD_DELAY_MS: u32 = 150;

pub fn nav_reload_due(last_nav_tick: Option<u32>, now: u32, delay_ms: u32) -> bool {
    last_nav_tick.is_some_and(|tick| elapsed_ms(tick, now) >= delay_ms)
}

/// Time left until a navigation reload. `None` when nothing is armed.
/// `Some(0)` means the reload is due.
pub fn nav_reload_remaining(last_nav_tick: Option<u32>, now: u32, delay_ms: u32) -> Option<u32> {
    let tick = last_nav_tick?;
    let elapsed = elapsed_ms(tick, now);
    if elapsed >= delay_ms {
        Some(0)
    } else {
        Some(delay_ms - elapsed)
    }
}

/// Positive `wheel_delta` is away from the user and scrolls toward the start.
/// The result is the vertical line count for `EM_LINESCROLL` (positive scrolls down).
pub fn wheel_scroll_dy(wheel_delta: i32, lines_per_notch: i32) -> i32 {
    if lines_per_notch == 0 || wheel_delta == 0 {
        return 0;
    }
    let notches = wheel_delta / 120;
    notches.saturating_mul(lines_per_notch).saturating_neg()
}

/// Page, Home, and End repeats must keep scrolling, and the matching key-up
/// stays swallowed so Explorer does not see an up without a down.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScrollHold {
    held: u8,
}

impl ScrollHold {
    pub const fn new() -> Self {
        Self { held: 0 }
    }

    pub fn observe(&mut self, key: NavKey, phase: KeyPhase, take: bool) -> RepeatDecision {
        let Some(bit) = scroll_bit(key) else {
            return RepeatDecision {
                act: false,
                swallow: false,
            };
        };
        match phase {
            KeyPhase::Down => {
                if take {
                    self.held |= bit;
                    RepeatDecision {
                        act: true,
                        swallow: true,
                    }
                } else if self.held & bit != 0 {
                    // The preview closed mid-gesture. Keep swallowing the rest
                    // of the press, but do not scroll a window that is gone.
                    RepeatDecision {
                        act: false,
                        swallow: true,
                    }
                } else {
                    RepeatDecision {
                        act: false,
                        swallow: false,
                    }
                }
            }
            KeyPhase::Up => {
                let owned = self.held & bit != 0;
                self.held &= !bit;
                RepeatDecision {
                    act: false,
                    swallow: owned,
                }
            }
        }
    }

    pub fn release(&mut self, key: NavKey) {
        if let Some(bit) = scroll_bit(key) {
            self.held &= !bit;
        }
    }

    pub fn clear(&mut self) {
        self.held = 0;
    }
}

impl Default for ScrollHold {
    fn default() -> Self {
        Self::new()
    }
}

fn scroll_bit(key: NavKey) -> Option<u8> {
    match key {
        NavKey::PageUp => Some(1 << 0),
        NavKey::PageDown => Some(1 << 1),
        NavKey::Home => Some(1 << 2),
        NavKey::End => Some(1 << 3),
        NavKey::Left | NavKey::Right | NavKey::Up | NavKey::Down => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrackedKey {
    Space,
    Esc,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyPhase {
    Down,
    Up,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RepeatDecision {
    /// Post the key to the UI thread. True only for the first down that is intercepted.
    pub act: bool,
    /// Drop the event. Repeats and the matching key-up stay swallowed when the first down was.
    pub swallow: bool,
}

#[derive(Debug, Clone, Copy)]
struct KeyLatch {
    down: bool,
    swallowed: bool,
}

impl KeyLatch {
    const fn new() -> Self {
        Self {
            down: false,
            swallowed: false,
        }
    }
}

/// Auto-repeat filter for Space and Esc.
///
/// Low-level hooks deliver auto-repeat as extra key-downs. The first down may
/// act. Later downs do not act, but they are still swallowed when that first
/// down was swallowed, so the focused app never sees a partial press.
///
/// Key-up always clears the latch (a missed up is the only way it can stick,
/// and every delivered up clears it). The key-up is swallowed when its down
/// was swallowed, so the app does not observe a key-up without a key-down.
/// A key-up whose down was passed through is passed through too.
#[derive(Debug, Clone)]
pub struct RepeatFilter {
    space: KeyLatch,
    esc: KeyLatch,
}

impl RepeatFilter {
    pub const fn new() -> Self {
        Self {
            space: KeyLatch::new(),
            esc: KeyLatch::new(),
        }
    }

    /// `intercept` is the hook policy for this key-down. It is ignored for
    /// repeats and for key-up; those follow the latch from the first down.
    pub fn observe(&mut self, key: TrackedKey, phase: KeyPhase, intercept: bool) -> RepeatDecision {
        let latch = self.latch_mut(key);
        match phase {
            KeyPhase::Down => {
                if latch.down {
                    RepeatDecision {
                        act: false,
                        swallow: latch.swallowed,
                    }
                } else {
                    latch.down = true;
                    latch.swallowed = intercept;
                    RepeatDecision {
                        act: intercept,
                        swallow: intercept,
                    }
                }
            }
            KeyPhase::Up => {
                let swallow = latch.down && latch.swallowed;
                *latch = KeyLatch::new();
                RepeatDecision {
                    act: false,
                    swallow,
                }
            }
        }
    }

    /// The first down was not actually taken (the UI post failed). Repeats and
    /// key-up then pass through. No effect once the latch has been cleared.
    pub fn set_swallowed(&mut self, key: TrackedKey, swallowed: bool) {
        let latch = self.latch_mut(key);
        if latch.down {
            latch.swallowed = swallowed;
        }
    }

    fn latch_mut(&mut self, key: TrackedKey) -> &mut KeyLatch {
        match key {
            TrackedKey::Space => &mut self.space,
            TrackedKey::Esc => &mut self.esc,
        }
    }
}

impl Default for RepeatFilter {
    fn default() -> Self {
        Self::new()
    }
}

/// Swallow state for zoom keys.
///
/// `+` and `-` act on every key-down, including auto-repeat. `0` and `1` act
/// on the first down only. Repeats and the matching key-up stay swallowed when
/// the first down was swallowed, so Explorer does not see a partial press.
/// If the image goes away mid-hold, the rest of that press stays swallowed
/// and does not zoom.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ZoomHold {
    held: u8,
}

impl ZoomHold {
    pub const fn new() -> Self {
        Self { held: 0 }
    }

    pub fn observe(&mut self, key: ZoomKey, phase: KeyPhase, take: bool) -> RepeatDecision {
        let bit = zoom_bit(key);
        match phase {
            KeyPhase::Down => {
                if take {
                    let first = self.held & bit == 0;
                    self.held |= bit;
                    RepeatDecision {
                        act: zoom_repeat_acts(key) || first,
                        swallow: true,
                    }
                } else if self.held & bit != 0 {
                    RepeatDecision {
                        act: false,
                        swallow: true,
                    }
                } else {
                    RepeatDecision {
                        act: false,
                        swallow: false,
                    }
                }
            }
            KeyPhase::Up => {
                let owned = self.held & bit != 0;
                self.held &= !bit;
                RepeatDecision {
                    act: false,
                    swallow: owned,
                }
            }
        }
    }

    /// The UI post failed. The rest of this press passes through.
    pub fn release(&mut self, key: ZoomKey) {
        self.held &= !zoom_bit(key);
    }

    pub fn clear(&mut self) {
        self.held = 0;
    }
}

impl Default for ZoomHold {
    fn default() -> Self {
        Self::new()
    }
}

fn zoom_bit(key: ZoomKey) -> u8 {
    match key {
        ZoomKey::In => 1 << 0,
        ZoomKey::Out => 1 << 1,
        ZoomKey::Fit => 1 << 2,
        ZoomKey::Actual => 1 << 3,
    }
}

const fn zoom_repeat_acts(key: ZoomKey) -> bool {
    matches!(key, ZoomKey::In | ZoomKey::Out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx(foreground: &str, focus: &str, visible: bool, modifiers: bool) -> FocusContext {
        FocusContext {
            foreground_class: foreground.to_string(),
            focus_class: focus.to_string(),
            focus_parent_class: String::new(),
            focus_title: String::new(),
            preview_visible: visible,
            modifiers_down: modifiers,
            typeahead_active: false,
        }
    }

    fn ctx_parent(
        foreground: &str,
        focus: &str,
        parent: &str,
        title: &str,
        visible: bool,
        modifiers: bool,
    ) -> FocusContext {
        FocusContext {
            foreground_class: foreground.to_string(),
            focus_class: focus.to_string(),
            focus_parent_class: parent.to_string(),
            focus_title: title.to_string(),
            preview_visible: visible,
            modifiers_down: modifiers,
            typeahead_active: false,
        }
    }

    fn desktop_list_ctx() -> FocusContext {
        ctx_parent(
            CLASS_PROGMAN,
            CLASS_DESKTOP_LIST,
            CLASS_DEF_VIEW,
            DESKTOP_LIST_TITLE,
            false,
            false,
        )
    }

    fn list_ctx(phase: SessionPhase) -> HookContext {
        HookContext {
            phase,
            explorer_list_focused: true,
            surface: ShellSurface::Explorer,
            desktop_selection: DesktopSelection::Unknown,
            preview_is_foreground: false,
            origin_is_foreground: true,
            origin_is_dialog: false,
            modifiers: Modifiers::NONE,
            typeahead_active: false,
            image_visible: false,
        }
    }

    fn image_list() -> HookContext {
        HookContext {
            image_visible: true,
            ..list_ctx(SessionPhase::Visible)
        }
    }

    fn esc_query(
        phase: SessionPhase,
        origin_is_foreground: bool,
        preview_is_foreground: bool,
        modifiers_down: bool,
    ) -> EscQuery {
        EscQuery {
            phase,
            origin_is_foreground,
            preview_is_foreground,
            modifiers_down,
        }
    }

    #[test]
    fn allows_direct_ui_in_explorer() {
        assert!(should_intercept_space(&ctx(
            "CabinetWClass",
            "DirectUIHWND",
            false,
            false
        )));
    }

    #[test]
    fn denies_edit_focus() {
        assert!(!should_intercept_space(&ctx(
            "CabinetWClass",
            "Edit",
            false,
            false
        )));
    }

    #[test]
    fn denies_modifiers() {
        assert!(!should_intercept_space(&ctx(
            "CabinetWClass",
            "DirectUIHWND",
            false,
            true
        )));
    }

    #[test]
    fn denies_non_explorer_foreground() {
        assert!(!should_intercept_space(&ctx(
            "Notepad", "Edit", false, false
        )));
    }

    #[test]
    fn preview_visible_intercepts_when_focused_in_preview() {
        assert!(should_intercept_space(&ctx(
            "SpacepeekPreview",
            "Edit",
            true,
            false
        )));
    }

    #[test]
    fn preview_not_visible_denies_other_foregrounds() {
        assert!(!should_intercept_space(&ctx(
            "SpacepeekPreview",
            "Edit",
            false,
            false
        )));
    }

    #[test]
    fn typeahead_space_passes_through_to_the_list() {
        let mut ctx = list_ctx(SessionPhase::Hidden);
        ctx.typeahead_active = true;
        assert_eq!(decide_hook_key(&ctx, HookKey::Space), HookDecision::Pass);
        ctx.phase = SessionPhase::Visible;
        assert_eq!(decide_hook_key(&ctx, HookKey::Space), HookDecision::Pass);
    }

    #[test]
    fn space_without_typeahead_toggles_from_the_list() {
        assert_eq!(
            decide_hook_key(&list_ctx(SessionPhase::Hidden), HookKey::Space),
            HookDecision::Space
        );
        assert_eq!(
            decide_hook_key(&list_ctx(SessionPhase::Pending), HookKey::Space),
            HookDecision::Space
        );
        assert_eq!(
            decide_hook_key(&list_ctx(SessionPhase::Visible), HookKey::Space),
            HookDecision::Space
        );
    }

    #[test]
    fn esc_action_matrix() {
        assert_eq!(
            esc_action(esc_query(SessionPhase::Hidden, false, false, false)),
            EscAction::Ignore
        );
        assert_eq!(
            esc_action(esc_query(SessionPhase::Hidden, false, false, true)),
            EscAction::Ignore
        );
        assert_eq!(
            esc_action(esc_query(SessionPhase::Pending, true, false, false)),
            EscAction::CancelLoad
        );
        assert_eq!(
            esc_action(esc_query(SessionPhase::Pending, true, false, true)),
            EscAction::Ignore
        );
        assert_eq!(
            esc_action(esc_query(SessionPhase::Pending, false, false, false)),
            EscAction::Ignore
        );
        assert_eq!(
            esc_action(esc_query(SessionPhase::Visible, true, false, false)),
            EscAction::Dismiss
        );
        assert_eq!(
            esc_action(esc_query(SessionPhase::Visible, false, true, false)),
            EscAction::Dismiss
        );
        assert_eq!(
            esc_action(esc_query(SessionPhase::Visible, true, false, true)),
            EscAction::Ignore
        );
        // A visible preview is dismissed even if a load is still marked pending.
        assert_eq!(
            esc_action(esc_query(SessionPhase::Visible, true, true, false)),
            EscAction::Dismiss
        );
        assert_eq!(
            esc_action(esc_query(SessionPhase::Visible, false, false, false)),
            EscAction::Ignore
        );
    }

    #[test]
    fn should_intercept_esc_delegates_to_dismiss() {
        let dismiss = esc_query(SessionPhase::Visible, true, false, false);
        let cancel = esc_query(SessionPhase::Pending, true, false, false);
        assert!(should_intercept_esc(dismiss));
        assert!(!should_intercept_esc(esc_query(
            SessionPhase::Visible,
            true,
            false,
            true
        )));
        assert!(!should_intercept_esc(cancel));
        assert!(!should_intercept_esc(esc_query(
            SessionPhase::Hidden,
            false,
            false,
            false
        )));
        assert!(matches!(esc_action(dismiss), EscAction::Dismiss));
        assert!(!matches!(esc_action(cancel), EscAction::Dismiss));
    }

    #[test]
    fn arrows_follow_selection_only_while_a_session_is_open() {
        for phase in [SessionPhase::Pending, SessionPhase::Visible] {
            let ctx = list_ctx(phase);
            for key in [NavKey::Up, NavKey::Down, NavKey::Left, NavKey::Right] {
                assert_eq!(
                    decide_hook_key(&ctx, HookKey::Nav(key)),
                    HookDecision::FollowSelection,
                    "{phase:?} {key:?}"
                );
            }
        }
        let hidden = list_ctx(SessionPhase::Hidden);
        assert_eq!(
            decide_hook_key(&hidden, HookKey::Nav(NavKey::Down)),
            HookDecision::Pass
        );
    }

    #[test]
    fn page_home_end_scroll_only_while_visible() {
        let visible = list_ctx(SessionPhase::Visible);
        assert_eq!(
            decide_hook_key(&visible, HookKey::Nav(NavKey::PageUp)),
            HookDecision::Scroll(ScrollOp::PageUp)
        );
        assert_eq!(
            decide_hook_key(&visible, HookKey::Nav(NavKey::PageDown)),
            HookDecision::Scroll(ScrollOp::PageDown)
        );
        assert_eq!(
            decide_hook_key(&visible, HookKey::Nav(NavKey::Home)),
            HookDecision::Scroll(ScrollOp::Top)
        );
        assert_eq!(
            decide_hook_key(&visible, HookKey::Nav(NavKey::End)),
            HookDecision::Scroll(ScrollOp::Bottom)
        );
        let mut ctrl_end = visible;
        ctrl_end.modifiers.ctrl = true;
        assert_eq!(
            decide_hook_key(&ctrl_end, HookKey::Nav(NavKey::End)),
            HookDecision::Scroll(ScrollOp::Bottom)
        );
        assert_eq!(
            decide_hook_key(&ctrl_end, HookKey::Nav(NavKey::PageDown)),
            HookDecision::Pass
        );

        for phase in [SessionPhase::Hidden, SessionPhase::Pending] {
            let ctx = list_ctx(phase);
            assert_eq!(
                decide_hook_key(&ctx, HookKey::Nav(NavKey::PageDown)),
                HookDecision::Pass,
                "{phase:?}"
            );
            assert_eq!(
                decide_hook_key(&ctx, HookKey::Nav(NavKey::Home)),
                HookDecision::Pass,
                "{phase:?}"
            );
        }
    }

    #[test]
    fn command_modifiers_do_not_steal_navigation() {
        let mut ctx = list_ctx(SessionPhase::Visible);
        ctx.modifiers.ctrl = true;
        assert_eq!(
            decide_hook_key(&ctx, HookKey::Nav(NavKey::Down)),
            HookDecision::Pass
        );
        ctx.modifiers = Modifiers {
            alt: true,
            ..Modifiers::NONE
        };
        assert_eq!(
            decide_hook_key(&ctx, HookKey::Nav(NavKey::PageDown)),
            HookDecision::Pass
        );
        ctx.modifiers = Modifiers {
            shift: true,
            ..Modifiers::NONE
        };
        assert_eq!(
            decide_hook_key(&ctx, HookKey::Nav(NavKey::Down)),
            HookDecision::FollowSelection
        );
    }

    #[test]
    fn typeahead_window_is_double_click_time_clamped() {
        assert_eq!(typeahead_window_ms(500), 1000);
        assert_eq!(typeahead_window_ms(0), 1000);
        assert_eq!(typeahead_window_ms(800), 1600);
        assert_eq!(typeahead_window_ms(5_000), 2000);
        assert_eq!(typeahead_window_ms(u32::MAX), 2000);
    }

    #[test]
    fn typeahead_inside_outside_and_wraparound() {
        let mut t = Typeahead::new(1000);
        t.observe(TypeaheadKey::PlainChar, 0);
        assert!(t.active(0));
        assert!(t.active(999));
        assert!(!t.active(1000));

        t.observe(TypeaheadKey::PlainChar, u32::MAX - 50);
        // 51 ticks to wrap, plus 100.
        assert!(t.active(100));
        assert!(!t.active(5_000));

        t.observe(TypeaheadKey::Cancels, 5_000);
        assert!(!t.active(5_010));
    }

    #[test]
    fn typeahead_ignores_command_modifiers_and_shift_types() {
        let plain = classify_typeahead_vk(
            b'A' as u16,
            Modifiers {
                shift: true,
                ..Modifiers::NONE
            },
        );
        assert_eq!(plain, TypeaheadKey::PlainChar);
        for modifiers in [
            Modifiers {
                ctrl: true,
                ..Modifiers::NONE
            },
            Modifiers {
                alt: true,
                ..Modifiers::NONE
            },
            Modifiers {
                win: true,
                ..Modifiers::NONE
            },
        ] {
            assert_eq!(
                classify_typeahead_vk(b'A' as u16, modifiers),
                TypeaheadKey::Ignored,
                "{modifiers:?}"
            );
        }
        let mut t = Typeahead::new(1000);
        t.observe(
            classify_typeahead_vk(
                b'A' as u16,
                Modifiers {
                    ctrl: true,
                    ..Modifiers::NONE
                },
            ),
            0,
        );
        assert!(!t.active(10));
        t.observe(plain, 20);
        assert!(t.active(30));
        t.observe(TypeaheadKey::PassedSpace, 40);
        assert!(t.active(50));
        assert!(!t.active(1040));
    }

    #[test]
    fn typeahead_classifies_punctuation_backspace_and_navigation() {
        assert_eq!(
            classify_typeahead_vk(VK_OEM_1, Modifiers::NONE),
            TypeaheadKey::PlainChar
        );
        assert_eq!(
            classify_typeahead_vk(VK_NUMPAD0, Modifiers::NONE),
            TypeaheadKey::PlainChar
        );
        assert_eq!(
            classify_typeahead_vk(VK_BACK, Modifiers::NONE),
            TypeaheadKey::SearchEdit
        );
        assert_eq!(
            classify_typeahead_vk(VK_DOWN, Modifiers::NONE),
            TypeaheadKey::Cancels
        );
        assert_eq!(
            classify_typeahead_vk(VK_SPACE, Modifiers::NONE),
            TypeaheadKey::Ignored
        );
        assert_eq!(
            classify_typeahead_vk(VK_F1, Modifiers::NONE),
            TypeaheadKey::Cancels
        );
        let mut t = Typeahead::new(1000);
        t.observe(TypeaheadKey::SearchEdit, 10);
        assert!(t.active(20));
    }

    #[test]
    fn passed_space_refreshes_the_typeahead_window() {
        let mut t = Typeahead::new(1000);
        t.observe(TypeaheadKey::PlainChar, 0);
        assert!(t.active(800));
        t.observe(TypeaheadKey::PassedSpace, 800);
        assert!(t.active(1_700));
        assert!(!t.active(1_800));
    }

    #[test]
    fn nav_reload_due_waits_and_wraps() {
        assert!(!nav_reload_due(None, 1_000, 150));
        assert!(!nav_reload_due(Some(1_000), 1_149, 150));
        assert!(nav_reload_due(Some(1_000), 1_150, 150));
        assert_eq!(nav_reload_remaining(None, 0, 150), None);
        assert_eq!(nav_reload_remaining(Some(1_000), 1_100, 150), Some(50));
        assert_eq!(nav_reload_remaining(Some(1_000), 1_200, 150), Some(0));
        let earlier = u32::MAX - 10;
        assert!(!nav_reload_due(Some(earlier), 20, 150));
        assert!(nav_reload_due(Some(earlier), 200, 150));
        assert_eq!(nav_reload_remaining(Some(earlier), 20, 150), Some(119));
    }

    #[test]
    fn wheel_delta_becomes_line_scroll() {
        assert_eq!(wheel_scroll_dy(120, 3), -3);
        assert_eq!(wheel_scroll_dy(-240, 3), 6);
        assert_eq!(wheel_scroll_dy(60, 3), 0);
        assert_eq!(wheel_scroll_dy(120, 0), 0);
    }

    #[test]
    fn scroll_codes_round_trip() {
        for op in [
            ScrollOp::PageUp,
            ScrollOp::PageDown,
            ScrollOp::Top,
            ScrollOp::Bottom,
        ] {
            assert_eq!(ScrollOp::from_code(op.code()), Some(op));
        }
        assert_eq!(ScrollOp::from_code(0), None);
    }

    #[test]
    fn scroll_hold_repeats_act_and_up_is_swallowed() {
        let mut hold = ScrollHold::new();
        assert_eq!(
            hold.observe(NavKey::PageDown, KeyPhase::Down, true),
            RepeatDecision {
                act: true,
                swallow: true
            }
        );
        assert_eq!(
            hold.observe(NavKey::PageDown, KeyPhase::Down, true),
            RepeatDecision {
                act: true,
                swallow: true
            }
        );
        assert_eq!(
            hold.observe(NavKey::PageDown, KeyPhase::Up, false),
            RepeatDecision {
                act: false,
                swallow: true
            }
        );
        assert_eq!(
            hold.observe(NavKey::PageDown, KeyPhase::Down, false),
            RepeatDecision {
                act: false,
                swallow: false
            }
        );
        assert_eq!(
            hold.observe(NavKey::Down, KeyPhase::Down, true),
            RepeatDecision {
                act: false,
                swallow: false
            }
        );
    }

    #[test]
    fn scroll_hold_release_lets_the_up_pass() {
        let mut hold = ScrollHold::new();
        let _ = hold.observe(NavKey::Home, KeyPhase::Down, true);
        hold.release(NavKey::Home);
        assert_eq!(
            hold.observe(NavKey::Home, KeyPhase::Up, false),
            RepeatDecision {
                act: false,
                swallow: false
            }
        );
    }

    #[test]
    fn hook_key_from_vk_maps_space_esc_and_nav() {
        assert_eq!(hook_key_from_vk(VK_SPACE), Some(HookKey::Space));
        assert_eq!(hook_key_from_vk(VK_ESCAPE), Some(HookKey::Esc));
        assert_eq!(hook_key_from_vk(VK_DOWN), Some(HookKey::Nav(NavKey::Down)));
        assert_eq!(hook_key_from_vk(b'A' as u16), None);
        assert_eq!(
            hook_key_from_vk(VK_OEM_PLUS),
            Some(HookKey::Zoom(ZoomKey::In))
        );
        assert_eq!(hook_key_from_vk(VK_ADD), Some(HookKey::Zoom(ZoomKey::In)));
        assert_eq!(
            hook_key_from_vk(VK_OEM_MINUS),
            Some(HookKey::Zoom(ZoomKey::Out))
        );
        assert_eq!(
            hook_key_from_vk(VK_SUBTRACT),
            Some(HookKey::Zoom(ZoomKey::Out))
        );
        assert_eq!(hook_key_from_vk(VK_0), Some(HookKey::Zoom(ZoomKey::Fit)));
        assert_eq!(
            hook_key_from_vk(VK_NUMPAD0),
            Some(HookKey::Zoom(ZoomKey::Fit))
        );
        assert_eq!(hook_key_from_vk(VK_1), Some(HookKey::Zoom(ZoomKey::Actual)));
        assert_eq!(
            hook_key_from_vk(VK_NUMPAD1),
            Some(HookKey::Zoom(ZoomKey::Actual))
        );
        // Other digits and the rest of the numpad stay type-ahead, not zoom.
        assert_eq!(hook_key_from_vk(0x32), None);
        assert_eq!(hook_key_from_vk(VK_DIVIDE), None);
    }

    #[test]
    fn zoom_keys_follow_image_text_and_hidden() {
        let image = image_list();
        assert_eq!(
            decide_hook_key(&image, HookKey::Zoom(ZoomKey::In)),
            HookDecision::Zoom(ZoomOp::In)
        );
        assert_eq!(
            decide_hook_key(&image, HookKey::Zoom(ZoomKey::Out)),
            HookDecision::Zoom(ZoomOp::Out)
        );
        assert_eq!(
            decide_hook_key(&image, HookKey::Zoom(ZoomKey::Fit)),
            HookDecision::Zoom(ZoomOp::Fit)
        );
        assert_eq!(
            decide_hook_key(&image, HookKey::Zoom(ZoomKey::Actual)),
            HookDecision::Zoom(ZoomOp::Actual)
        );

        // Text and errors are a visible session with no image.
        let text = list_ctx(SessionPhase::Visible);
        assert!(!text.image_visible);
        for key in [ZoomKey::In, ZoomKey::Out, ZoomKey::Fit, ZoomKey::Actual] {
            assert_eq!(
                decide_hook_key(&text, HookKey::Zoom(key)),
                HookDecision::Pass,
                "{key:?}"
            );
        }

        for phase in [SessionPhase::Hidden, SessionPhase::Pending] {
            let mut ctx = image_list();
            ctx.phase = phase;
            assert_eq!(
                decide_hook_key(&ctx, HookKey::Zoom(ZoomKey::In)),
                HookDecision::Pass,
                "{phase:?}"
            );
        }

        // The preview window itself is in front, the list is not.
        let mut preview = image_list();
        preview.explorer_list_focused = false;
        preview.preview_is_foreground = true;
        assert_eq!(
            decide_hook_key(&preview, HookKey::Zoom(ZoomKey::Actual)),
            HookDecision::Zoom(ZoomOp::Actual)
        );

        // Address bar and other apps: the list is not focused.
        let mut elsewhere = image_list();
        elsewhere.explorer_list_focused = false;
        elsewhere.preview_is_foreground = false;
        assert_eq!(
            decide_hook_key(&elsewhere, HookKey::Zoom(ZoomKey::Fit)),
            HookDecision::Pass
        );
    }

    #[test]
    fn zoom_keys_pass_command_modifiers_and_keep_shift() {
        for modifiers in [
            Modifiers {
                ctrl: true,
                ..Modifiers::NONE
            },
            Modifiers {
                alt: true,
                ..Modifiers::NONE
            },
            Modifiers {
                win: true,
                ..Modifiers::NONE
            },
        ] {
            let mut ctx = image_list();
            ctx.modifiers = modifiers;
            assert_eq!(
                decide_hook_key(&ctx, HookKey::Zoom(ZoomKey::In)),
                HookDecision::Pass,
                "{modifiers:?}"
            );
            assert_eq!(
                typeahead_for_decision(VK_OEM_PLUS, modifiers, HookDecision::Pass),
                TypeaheadKey::Ignored
            );
        }
        let mut shifted = image_list();
        shifted.modifiers.shift = true;
        assert_eq!(
            decide_hook_key(&shifted, HookKey::Zoom(ZoomKey::In)),
            HookDecision::Zoom(ZoomOp::In)
        );
        assert_eq!(
            decide_hook_key(&shifted, HookKey::Zoom(ZoomKey::Fit)),
            HookDecision::Zoom(ZoomOp::Fit)
        );
    }

    #[test]
    fn numpad_and_main_zoom_keys_share_a_decision() {
        let image = image_list();
        let pairs = [
            (VK_OEM_PLUS, VK_ADD, ZoomOp::In),
            (VK_OEM_MINUS, VK_SUBTRACT, ZoomOp::Out),
            (VK_0, VK_NUMPAD0, ZoomOp::Fit),
            (VK_1, VK_NUMPAD1, ZoomOp::Actual),
        ];
        for (main, numpad, op) in pairs {
            let main_key = hook_key_from_vk(main).unwrap();
            let numpad_key = hook_key_from_vk(numpad).unwrap();
            assert_eq!(decide_hook_key(&image, main_key), HookDecision::Zoom(op));
            assert_eq!(decide_hook_key(&image, numpad_key), HookDecision::Zoom(op));
        }
    }

    #[test]
    fn intercepted_zoom_key_does_not_arm_typeahead() {
        let image = image_list();
        let decision = decide_hook_key(&image, HookKey::Zoom(ZoomKey::Fit));
        assert_eq!(decision, HookDecision::Zoom(ZoomOp::Fit));
        let kind = typeahead_for_decision(VK_0, Modifiers::NONE, decision);
        assert_eq!(kind, TypeaheadKey::Ignored);
        let mut timer = Typeahead::new(1000);
        timer.observe(kind, 10);
        assert!(!timer.active(10));
        // Space still toggles. Recording `0` as a plain character would block it.
        assert_eq!(decide_hook_key(&image, HookKey::Space), HookDecision::Space);

        for vk in [
            VK_0,
            VK_1,
            VK_NUMPAD0,
            VK_NUMPAD1,
            VK_OEM_PLUS,
            VK_OEM_MINUS,
            VK_ADD,
            VK_SUBTRACT,
        ] {
            let passed = decide_hook_key(
                &list_ctx(SessionPhase::Visible),
                hook_key_from_vk(vk).unwrap(),
            );
            assert_eq!(passed, HookDecision::Pass);
            assert_eq!(
                typeahead_for_decision(vk, Modifiers::NONE, passed),
                TypeaheadKey::PlainChar,
                "{vk}"
            );
        }

        let armed = typeahead_for_decision(VK_0, Modifiers::NONE, HookDecision::Pass);
        timer.observe(armed, 20);
        assert!(timer.active(20));
        let mut blocked = image;
        blocked.typeahead_active = true;
        assert_eq!(
            decide_hook_key(&blocked, HookKey::Space),
            HookDecision::Pass
        );

        // A zoom key does not extend a timer that a letter already started.
        let mut ongoing = Typeahead::new(1000);
        ongoing.observe(TypeaheadKey::PlainChar, 0);
        ongoing.observe(
            typeahead_for_decision(VK_ADD, Modifiers::NONE, HookDecision::Zoom(ZoomOp::In)),
            500,
        );
        assert!(ongoing.active(999));
        assert!(!ongoing.active(1000));
    }

    #[test]
    fn arrows_still_follow_the_selection_while_an_image_is_visible() {
        let image = image_list();
        for key in [NavKey::Up, NavKey::Down, NavKey::Left, NavKey::Right] {
            assert_eq!(
                decide_hook_key(&image, HookKey::Nav(key)),
                HookDecision::FollowSelection,
                "{key:?}"
            );
        }
        assert_eq!(
            decide_hook_key(&image, HookKey::Nav(NavKey::PageDown)),
            HookDecision::Scroll(ScrollOp::PageDown)
        );
    }

    #[test]
    fn zoom_hold_repeats_plus_and_acts_once_for_zero() {
        let mut hold = ZoomHold::new();
        assert_eq!(
            hold.observe(ZoomKey::In, KeyPhase::Down, true),
            RepeatDecision {
                act: true,
                swallow: true
            }
        );
        assert_eq!(
            hold.observe(ZoomKey::In, KeyPhase::Down, true),
            RepeatDecision {
                act: true,
                swallow: true
            }
        );
        assert_eq!(
            hold.observe(ZoomKey::In, KeyPhase::Up, false),
            RepeatDecision {
                act: false,
                swallow: true
            }
        );

        assert_eq!(
            hold.observe(ZoomKey::Fit, KeyPhase::Down, true),
            RepeatDecision {
                act: true,
                swallow: true
            }
        );
        assert_eq!(
            hold.observe(ZoomKey::Fit, KeyPhase::Down, true),
            RepeatDecision {
                act: false,
                swallow: true
            }
        );
        // The image closed mid-press. Keep swallowing, do not zoom again.
        assert_eq!(
            hold.observe(ZoomKey::Fit, KeyPhase::Down, false),
            RepeatDecision {
                act: false,
                swallow: true
            }
        );
        assert_eq!(
            hold.observe(ZoomKey::Fit, KeyPhase::Up, false),
            RepeatDecision {
                act: false,
                swallow: true
            }
        );

        // A passed-through `1` does not stick.
        assert_eq!(
            hold.observe(ZoomKey::Actual, KeyPhase::Down, false),
            RepeatDecision {
                act: false,
                swallow: false
            }
        );
        assert_eq!(
            hold.observe(ZoomKey::Actual, KeyPhase::Up, true),
            RepeatDecision {
                act: false,
                swallow: false
            }
        );
    }

    #[test]
    fn zoom_hold_release_lets_a_failed_post_pass() {
        let mut hold = ZoomHold::new();
        let _ = hold.observe(ZoomKey::Out, KeyPhase::Down, true);
        hold.release(ZoomKey::Out);
        assert_eq!(
            hold.observe(ZoomKey::Out, KeyPhase::Down, true),
            RepeatDecision {
                act: true,
                swallow: true
            }
        );
        hold.release(ZoomKey::Out);
        assert_eq!(
            hold.observe(ZoomKey::Out, KeyPhase::Up, false),
            RepeatDecision {
                act: false,
                swallow: false
            }
        );
    }

    #[test]
    fn zoom_op_codes_round_trip() {
        for op in [ZoomOp::In, ZoomOp::Out, ZoomOp::Fit, ZoomOp::Actual] {
            assert_eq!(ZoomOp::from_code(op.code()), Some(op));
        }
        assert_eq!(ZoomOp::from_code(0), None);
    }

    #[test]
    fn repeat_filter_first_down_acts_repeats_swallowed_up_resets() {
        let mut filter = RepeatFilter::new();
        assert_eq!(
            filter.observe(TrackedKey::Space, KeyPhase::Down, true),
            RepeatDecision {
                act: true,
                swallow: true
            }
        );
        assert_eq!(
            filter.observe(TrackedKey::Space, KeyPhase::Down, true),
            RepeatDecision {
                act: false,
                swallow: true
            }
        );
        // A repeat keeps the original swallow decision even if the policy flipped.
        assert_eq!(
            filter.observe(TrackedKey::Space, KeyPhase::Down, false),
            RepeatDecision {
                act: false,
                swallow: true
            }
        );
        assert_eq!(
            filter.observe(TrackedKey::Space, KeyPhase::Up, true),
            RepeatDecision {
                act: false,
                swallow: true
            }
        );
        assert_eq!(
            filter.observe(TrackedKey::Space, KeyPhase::Down, true),
            RepeatDecision {
                act: true,
                swallow: true
            }
        );
    }

    #[test]
    fn repeat_filter_passes_through_when_first_down_is_not_intercepted() {
        let mut filter = RepeatFilter::new();
        assert_eq!(
            filter.observe(TrackedKey::Esc, KeyPhase::Down, false),
            RepeatDecision {
                act: false,
                swallow: false
            }
        );
        assert_eq!(
            filter.observe(TrackedKey::Esc, KeyPhase::Down, true),
            RepeatDecision {
                act: false,
                swallow: false
            }
        );
        assert_eq!(
            filter.observe(TrackedKey::Esc, KeyPhase::Up, true),
            RepeatDecision {
                act: false,
                swallow: false
            }
        );
        assert_eq!(
            filter.observe(TrackedKey::Esc, KeyPhase::Down, true),
            RepeatDecision {
                act: true,
                swallow: true
            }
        );
    }

    #[test]
    fn repeat_filter_keys_are_independent_and_up_without_down_does_not_stick() {
        let mut filter = RepeatFilter::new();
        assert_eq!(
            filter.observe(TrackedKey::Space, KeyPhase::Up, true),
            RepeatDecision {
                act: false,
                swallow: false
            }
        );
        assert_eq!(
            filter.observe(TrackedKey::Space, KeyPhase::Down, true),
            RepeatDecision {
                act: true,
                swallow: true
            }
        );
        assert_eq!(
            filter.observe(TrackedKey::Esc, KeyPhase::Down, true),
            RepeatDecision {
                act: true,
                swallow: true
            }
        );
        assert_eq!(
            filter.observe(TrackedKey::Space, KeyPhase::Down, true),
            RepeatDecision {
                act: false,
                swallow: true
            }
        );
        assert_eq!(
            filter.observe(TrackedKey::Esc, KeyPhase::Up, false),
            RepeatDecision {
                act: false,
                swallow: true
            }
        );
        assert_eq!(
            filter.observe(TrackedKey::Space, KeyPhase::Up, false),
            RepeatDecision {
                act: false,
                swallow: true
            }
        );
        assert_eq!(
            filter.observe(TrackedKey::Space, KeyPhase::Down, false),
            RepeatDecision {
                act: false,
                swallow: false
            }
        );
    }

    #[test]
    fn repeat_filter_failed_swallow_lets_the_rest_of_the_press_pass() {
        let mut filter = RepeatFilter::new();
        assert_eq!(
            filter.observe(TrackedKey::Space, KeyPhase::Down, true),
            RepeatDecision {
                act: true,
                swallow: true
            }
        );
        filter.set_swallowed(TrackedKey::Space, false);
        assert_eq!(
            filter.observe(TrackedKey::Space, KeyPhase::Down, true),
            RepeatDecision {
                act: false,
                swallow: false
            }
        );
        assert_eq!(
            filter.observe(TrackedKey::Space, KeyPhase::Up, false),
            RepeatDecision {
                act: false,
                swallow: false
            }
        );
    }

    #[test]
    fn classifies_explorer_list_from_cabinet_and_direct_ui() {
        assert_eq!(
            classify_shell_surface(CLASS_CABINET, CLASS_EXPLORER_LIST, "", None),
            ShellSurface::Explorer
        );
        // Parent and title are unused for Explorer. An address-bar parent
        // must not hide the list when DirectUIHWND itself has focus.
        assert_eq!(
            classify_shell_surface(CLASS_CABINET, CLASS_EXPLORER_LIST, CLASS_EDIT, Some("x")),
            ShellSurface::Explorer
        );
        assert!(
            classify_shell_surface(CLASS_CABINET, CLASS_EXPLORER_LIST, "", None).list_focused()
        );
    }

    #[test]
    fn classifies_desktop_list_from_progman_or_workerw() {
        for host in [CLASS_PROGMAN, CLASS_WORKERW] {
            assert_eq!(
                classify_shell_surface(host, CLASS_DESKTOP_LIST, CLASS_DEF_VIEW, None),
                ShellSurface::Desktop,
                "{host}"
            );
            assert_eq!(
                classify_shell_surface(
                    host,
                    CLASS_DESKTOP_LIST,
                    CLASS_DEF_VIEW,
                    Some(DESKTOP_LIST_TITLE)
                ),
                ShellSurface::Desktop,
                "{host}"
            );
            assert!(is_desktop_host_class(host));
            assert!(is_desktop_foreground_class(host));
        }
        assert!(!is_desktop_host_class(CLASS_CABINET));
        assert!(!is_desktop_foreground_class(CLASS_TASKBAR));
    }

    #[test]
    fn desktop_rename_edit_is_other() {
        assert_eq!(
            classify_shell_surface(
                CLASS_PROGMAN,
                CLASS_EDIT,
                CLASS_DESKTOP_LIST,
                Some("notes.txt")
            ),
            ShellSurface::Other
        );
        let rename = ctx_parent(
            CLASS_PROGMAN,
            CLASS_EDIT,
            CLASS_DESKTOP_LIST,
            "notes.txt",
            false,
            false,
        );
        assert!(!should_intercept_space(&rename));
        let mut hook = hook_context_from_focus(&rename);
        assert_eq!(hook.surface, ShellSurface::Other);
        for selection in [
            DesktopSelection::Known(0),
            DesktopSelection::Known(2),
            DesktopSelection::Unknown,
        ] {
            hook.desktop_selection = selection;
            assert_eq!(
                decide_hook_key(&hook, HookKey::Space),
                HookDecision::Pass,
                "{selection:?}"
            );
        }
    }

    #[test]
    fn desktop_without_the_list_focused_is_other() {
        assert_eq!(
            classify_shell_surface(CLASS_PROGMAN, CLASS_PROGMAN, "", None),
            ShellSurface::Other
        );
        assert_eq!(
            classify_shell_surface(CLASS_WORKERW, CLASS_WORKERW, "", None),
            ShellSurface::Other
        );
        assert_eq!(
            classify_shell_surface(CLASS_PROGMAN, CLASS_DESKTOP_LIST, CLASS_PROGMAN, None),
            ShellSurface::Other
        );
        assert_eq!(
            classify_shell_surface(
                CLASS_PROGMAN,
                CLASS_DESKTOP_LIST,
                CLASS_DEF_VIEW,
                Some("NotFolderView")
            ),
            ShellSurface::Other
        );
        assert!(!should_intercept_space(&ctx(
            CLASS_PROGMAN,
            CLASS_PROGMAN,
            false,
            false
        )));
    }

    #[test]
    fn taskbar_and_other_apps_are_other() {
        assert_eq!(
            classify_shell_surface(CLASS_TASKBAR, "ToolbarWindow32", "", None),
            ShellSurface::Other
        );
        assert_eq!(
            classify_shell_surface("Notepad", CLASS_EDIT, "", None),
            ShellSurface::Other
        );
        assert!(!should_intercept_space(&ctx(
            CLASS_TASKBAR,
            "ToolbarWindow32",
            false,
            false
        )));
        assert!(!should_intercept_space(&ctx(
            CLASS_CABINET,
            CLASS_EDIT,
            false,
            false
        )));
    }

    #[test]
    fn desktop_list_space_is_taken() {
        assert!(should_intercept_space(&desktop_list_ctx()));
        assert_eq!(
            decide_hook_key(
                &hook_context_from_focus(&desktop_list_ctx()),
                HookKey::Space
            ),
            HookDecision::Space
        );
        let mut worker = desktop_list_ctx();
        worker.foreground_class = CLASS_WORKERW.to_string();
        assert!(should_intercept_space(&worker));
    }

    #[test]
    fn desktop_space_follows_the_icon_selection_count() {
        for host in [CLASS_PROGMAN, CLASS_WORKERW] {
            let mut focus = desktop_list_ctx();
            focus.foreground_class = host.to_string();
            let mut hook = hook_context_from_focus(&focus);
            assert_eq!(hook.surface, ShellSurface::Desktop, "{host}");

            hook.desktop_selection = DesktopSelection::Known(0);
            assert_eq!(
                decide_hook_key(&hook, HookKey::Space),
                HookDecision::Pass,
                "{host} empty"
            );
            // The desktop still has focus while a preview is open. An empty
            // selection must reach the desktop instead of closing the preview.
            hook.phase = SessionPhase::Visible;
            assert_eq!(
                decide_hook_key(&hook, HookKey::Space),
                HookDecision::Pass,
                "{host} empty while visible"
            );

            hook.desktop_selection = DesktopSelection::Known(2);
            assert_eq!(
                decide_hook_key(&hook, HookKey::Space),
                HookDecision::Space,
                "{host} selected"
            );
            hook.phase = SessionPhase::Hidden;
            assert_eq!(
                decide_hook_key(&hook, HookKey::Space),
                HookDecision::Space,
                "{host} selected while hidden"
            );

            // Timeout or failure. Take Space, as before the count was readable.
            hook.desktop_selection = DesktopSelection::Unknown;
            assert_eq!(
                decide_hook_key(&hook, HookKey::Space),
                HookDecision::Space,
                "{host} unknown"
            );
        }
    }

    #[test]
    fn explorer_space_ignores_a_desktop_selection_count() {
        let mut hook = list_ctx(SessionPhase::Hidden);
        assert_eq!(hook.surface, ShellSurface::Explorer);
        for selection in [
            DesktopSelection::Unknown,
            DesktopSelection::Known(0),
            DesktopSelection::Known(2),
        ] {
            hook.desktop_selection = selection;
            assert_eq!(
                decide_hook_key(&hook, HookKey::Space),
                HookDecision::Space,
                "{selection:?}"
            );
        }
        let mut visible = list_ctx(SessionPhase::Visible);
        visible.desktop_selection = DesktopSelection::Known(0);
        assert_eq!(
            decide_hook_key(&visible, HookKey::Space),
            HookDecision::Space
        );
        assert!(should_intercept_space(&ctx(
            CLASS_CABINET,
            CLASS_EXPLORER_LIST,
            false,
            false
        )));
    }

    #[test]
    fn desktop_typeahead_space_passes_through() {
        let mut ctx = desktop_list_ctx();
        ctx.typeahead_active = true;
        assert!(!should_intercept_space(&ctx));
        assert_eq!(
            decide_hook_key(&hook_context_from_focus(&ctx), HookKey::Space),
            HookDecision::Pass
        );
    }

    #[test]
    fn desktop_modifiers_pass_space_through() {
        let ctx = ctx_parent(
            CLASS_PROGMAN,
            CLASS_DESKTOP_LIST,
            CLASS_DEF_VIEW,
            DESKTOP_LIST_TITLE,
            false,
            true,
        );
        assert!(!should_intercept_space(&ctx));
    }

    #[test]
    fn desktop_arrows_follow_while_a_session_is_open() {
        let mut ctx = desktop_list_ctx();
        ctx.preview_visible = true;
        let hook = hook_context_from_focus(&ctx);
        assert!(hook.explorer_list_focused);
        assert!(hook.origin_is_foreground);
        for key in [NavKey::Up, NavKey::Down, NavKey::Left, NavKey::Right] {
            assert_eq!(
                decide_hook_key(&hook, HookKey::Nav(key)),
                HookDecision::FollowSelection,
                "{key:?}"
            );
        }
        assert_eq!(decide_hook_key(&hook, HookKey::Space), HookDecision::Space);
        assert_eq!(decide_hook_key(&hook, HookKey::Esc), HookDecision::Dismiss);
    }

    fn dialog_hook(phase: SessionPhase) -> HookContext {
        let surface =
            classify_shell_surface(CLASS_DIALOG, CLASS_EXPLORER_LIST, CLASS_DEF_VIEW, None);
        HookContext {
            phase,
            explorer_list_focused: surface.list_focused(),
            surface,
            desktop_selection: DesktopSelection::Unknown,
            preview_is_foreground: false,
            origin_is_foreground: !phase.is_hidden(),
            origin_is_dialog: !phase.is_hidden(),
            modifiers: Modifiers::NONE,
            typeahead_active: false,
            image_visible: false,
        }
    }

    #[test]
    fn classifies_common_file_dialog_item_view_only() {
        let cases = [
            (
                CLASS_DIALOG,
                CLASS_EXPLORER_LIST,
                CLASS_DEF_VIEW,
                None,
                ShellSurface::Dialog,
            ),
            (
                CLASS_DIALOG,
                CLASS_EDIT,
                CLASS_DEF_VIEW,
                None,
                ShellSurface::Other,
            ),
            (
                CLASS_DIALOG,
                "ComboBox",
                CLASS_DIALOG,
                None,
                ShellSurface::Other,
            ),
            (
                CLASS_DIALOG,
                CLASS_EXPLORER_LIST,
                "SearchEditBoxWrapperClass",
                None,
                ShellSurface::Other,
            ),
            (
                CLASS_DIALOG,
                "ToolbarWindow32",
                "Breadcrumb Parent",
                None,
                ShellSurface::Other,
            ),
            (
                CLASS_DIALOG,
                "SysTreeView32",
                CLASS_DIALOG,
                None,
                ShellSurface::Other,
            ),
            (
                CLASS_DIALOG,
                "Button",
                CLASS_DIALOG,
                None,
                ShellSurface::Other,
            ),
            (
                CLASS_DIALOG,
                CLASS_EXPLORER_LIST,
                "",
                None,
                ShellSurface::Other,
            ),
            (
                CLASS_DIALOG,
                CLASS_EXPLORER_LIST,
                "DUIViewWndClassName",
                None,
                ShellSurface::Other,
            ),
            (
                CLASS_DIALOG,
                CLASS_DESKTOP_LIST,
                CLASS_DEF_VIEW,
                Some(DESKTOP_LIST_TITLE),
                ShellSurface::Other,
            ),
            (
                CLASS_CABINET,
                CLASS_EXPLORER_LIST,
                "",
                None,
                ShellSurface::Explorer,
            ),
            (
                CLASS_CABINET,
                CLASS_EXPLORER_LIST,
                CLASS_DEF_VIEW,
                Some("Address"),
                ShellSurface::Explorer,
            ),
            (
                CLASS_PROGMAN,
                CLASS_DESKTOP_LIST,
                CLASS_DEF_VIEW,
                Some(DESKTOP_LIST_TITLE),
                ShellSurface::Desktop,
            ),
            (
                CLASS_WORKERW,
                CLASS_DESKTOP_LIST,
                CLASS_DEF_VIEW,
                None,
                ShellSurface::Desktop,
            ),
            (
                CLASS_PROGMAN,
                CLASS_EDIT,
                CLASS_DESKTOP_LIST,
                Some("notes.txt"),
                ShellSurface::Other,
            ),
        ];
        for (foreground, focus, parent, title, expected) in cases {
            let surface = classify_shell_surface(foreground, focus, parent, title);
            assert_eq!(surface, expected, "{foreground} / {focus} / {parent:?}");
            assert_eq!(
                surface.list_focused(),
                expected == ShellSurface::Dialog
                    || expected == ShellSurface::Explorer
                    || expected == ShellSurface::Desktop,
                "{foreground} / {focus}"
            );
        }
        assert!(ShellSurface::Dialog.list_focused());
        assert!(
            !classify_shell_surface(CLASS_DIALOG, CLASS_EXPLORER_LIST, "", None).list_focused()
        );
    }

    #[test]
    fn dialog_space_requires_the_list_and_passes_typeahead_and_modifiers() {
        let idle = dialog_hook(SessionPhase::Hidden);
        assert_eq!(idle.surface, ShellSurface::Dialog);
        assert!(idle.explorer_list_focused);
        assert!(!idle.origin_is_dialog);
        assert_eq!(decide_hook_key(&idle, HookKey::Space), HookDecision::Space);

        let mut typeahead = idle;
        typeahead.typeahead_active = true;
        assert_eq!(
            decide_hook_key(&typeahead, HookKey::Space),
            HookDecision::Pass
        );

        let mut shifted = idle;
        shifted.modifiers.shift = true;
        assert_eq!(
            decide_hook_key(&shifted, HookKey::Space),
            HookDecision::Pass
        );
        let mut ctrl = idle;
        ctrl.modifiers.ctrl = true;
        assert_eq!(decide_hook_key(&ctrl, HookKey::Space), HookDecision::Pass);

        // A known-empty desktop count must not leak into a dialog.
        let mut counted = idle;
        counted.desktop_selection = DesktopSelection::Known(0);
        assert_eq!(
            decide_hook_key(&counted, HookKey::Space),
            HookDecision::Space
        );
    }

    #[test]
    fn dialog_esc_is_swallowed_while_a_pending_preview_would_cancel_the_dialog() {
        let mut pending = dialog_hook(SessionPhase::Pending);
        pending.origin_is_foreground = true;
        pending.origin_is_dialog = true;
        assert_eq!(
            decide_hook_key(&pending, HookKey::Esc),
            HookDecision::Dismiss
        );

        let mut visible = pending;
        visible.phase = SessionPhase::Visible;
        assert_eq!(
            decide_hook_key(&visible, HookKey::Esc),
            HookDecision::Dismiss
        );

        let mut shifted = pending;
        shifted.modifiers.shift = true;
        assert_eq!(decide_hook_key(&shifted, HookKey::Esc), HookDecision::Pass);

        // No session: Esc reaches the dialog unchanged.
        let idle = dialog_hook(SessionPhase::Hidden);
        assert!(!idle.origin_is_dialog);
        assert_eq!(decide_hook_key(&idle, HookKey::Esc), HookDecision::Pass);

        // Explorer and the desktop still pass a pending Esc through.
        assert_eq!(
            decide_hook_key(&list_ctx(SessionPhase::Pending), HookKey::Esc),
            HookDecision::CancelPending
        );
        let mut desktop = hook_context_from_focus(&desktop_list_ctx());
        desktop.phase = SessionPhase::Pending;
        desktop.origin_is_foreground = true;
        assert!(!desktop.origin_is_dialog);
        assert_eq!(
            decide_hook_key(&desktop, HookKey::Esc),
            HookDecision::CancelPending
        );
    }

    #[test]
    fn dialog_list_follows_selection_and_zooms_like_explorer() {
        let visible = dialog_hook(SessionPhase::Visible);
        assert_eq!(
            decide_hook_key(&visible, HookKey::Nav(NavKey::Down)),
            HookDecision::FollowSelection
        );
        let mut image = visible;
        image.image_visible = true;
        assert_eq!(
            decide_hook_key(&image, HookKey::Zoom(ZoomKey::In)),
            HookDecision::Zoom(ZoomOp::In)
        );
        let mut typeahead = visible;
        typeahead.typeahead_active = true;
        assert_eq!(
            decide_hook_key(&typeahead, HookKey::Space),
            HookDecision::Pass
        );
    }
}
