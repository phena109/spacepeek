#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(not(windows))]
fn main() -> std::process::ExitCode {
    match spacepeek::parse_command(std::env::args()) {
        spacepeek::Command::Version => {
            println!("spacepeek {}", spacepeek::VERSION);
            std::process::ExitCode::SUCCESS
        }
        spacepeek::Command::Help => {
            eprintln!("Spacepeek {}", spacepeek::VERSION);
            eprintln!("Usage: spacepeek [--quit] [--version]");
            eprintln!("Spacepeek runs on Windows only");
            std::process::ExitCode::SUCCESS
        }
        _ => {
            eprintln!("Spacepeek runs on Windows only");
            std::process::ExitCode::from(1)
        }
    }
}

#[cfg(windows)]
fn main() -> std::process::ExitCode {
    match win::run() {
        Ok(code) => code,
        Err(err) => {
            win::report(&format!("Spacepeek failed to start: {err}"));
            std::process::ExitCode::from(1)
        }
    }
}

#[cfg(windows)]
mod win {
    use std::cell::RefCell;
    use std::ffi::OsString;
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{
        AtomicBool, AtomicIsize, AtomicPtr, AtomicU32, AtomicU64, AtomicU8, Ordering,
    };
    use std::sync::{mpsc, Arc, OnceLock};

    use spacepeek::pdf_win::render_pdf_page;
    use spacepeek::render_svg_at_size;
    use spacepeek::{
        accept_shell_icon_result, apply_image_command, center_anchored_size, checker_brush_origin,
        checker_cell_px, checker_pattern_mid_rects, checker_pattern_side_px, checkerboard_bounds,
        choose_selected, chrome_for_error, chrome_for_text, classify_shell_surface,
        classify_typeahead_vk, close_button_bounds, copy_utf16_z, decide_hook_key,
        double_click_action, effective_dpi, fallback_type_name, folder_from_address_text,
        gate_show, hit_test, hook_key_from_vk, icon_inflight_timed_out, icon_mask_stride,
        icon_spawn_decision, image_view_rect, interpret_dword_flag, is_desktop_host_class,
        is_selection_pointer_message, large_icon_px, layout_shell_icon_message, load_text_preview,
        min_physical_size, nav_reload_remaining, nonempty_path, pack_screen_point, parse_command,
        place_preview, pointer_over_close, premultiplied_bgra_over_white, preview_error_from_pdf,
        preview_from_page, preview_text, reconcile_image_view, reset_for_new_image,
        resolve_dialog_item, scaled_close_width, scaled_detail_font, scaled_font_height,
        scaled_header_font, scaled_header_height, scaled_header_pad, session_phase,
        shell_icon_gap_px, shell_icon_min_px, shell_icon_pixel_size_ok, shell_icon_px,
        shell_icon_size_still_wanted, shell_image_list_id, should_fetch_shell_icon,
        should_keep_shell_icon_pixels, should_reload_after_pointer,
        should_reload_after_shell_event, should_request_shell_icon, should_show_first_run_balloon,
        small_icon_px, step, svg_sharp_max_pixels, svg_target_from_opening, tick_elapsed_ms,
        typeahead_for_decision, typeahead_window_ms, unpack_screen_point, wheel_scroll_dy,
        wheel_zoom_command, CancelToken, ChromeLayout, Command, DecodedImage, DesktopSelection,
        DoubleClickAction, Effect, Event, Generation, HitZone, HookContext, HookDecision, HookKey,
        IconSpawn, ImageCommand, ImageFormat, ImageFrame, ImageView, KeyPhase, Modifiers, NavKey,
        PdfError, PdfLimits, PdfTarget, Presented, Preview, PreviewError, PreviewLimits,
        PreviewState, PxRect, PxSize, QuickInfo, RepeatFilter, ScrollHold, ScrollOp,
        SelectionTarget, SessionPhase, ShellIconPixels, ShellSurface, ShowGate, ShowOutcome,
        SizeGrip, SizeMemory, SvgLimits, SvgTarget, SvgZoomEffect, SvgZoomEvent, SvgZoomSession,
        SvgZoomSnap, TrackedKey, Typeahead, TypeaheadKey, WindowKind, ZoomHold, ZoomKey, ZoomOp,
        BALLOON_BODY, BALLOON_TIMEOUT_MS, BALLOON_TITLE, CHECKER_LIGHT, CHECKER_MID, CLASS_CABINET,
        CLASS_DIALOG, CLASS_PROGMAN, CLASS_WORKERW, DESKTOP_SELECTION_TIMEOUT_MS, FIRST_RUN_SHOWN,
        FIRST_RUN_SUBKEY, FIRST_RUN_VALUE_NAME, ICON_RESOURCE_ID, NAV_RELOAD_DELAY_MS,
        SHELL_ICON_TIMEOUT_MS, SHELL_ICON_WORKER_CAP, SVG_MAX_FILE_BYTES, VERSION,
    };
    use windows::core::{w, Interface, BSTR, PCWSTR, VARIANT};
    use windows::Win32::Foundation::{
        CloseHandle, GetLastError, SetLastError, BOOL, COLORREF, ERROR_ALREADY_EXISTS,
        ERROR_SUCCESS, E_FAIL, FILETIME, HANDLE, HINSTANCE, HMODULE, HWND, LPARAM, LRESULT, POINT,
        RECT, SIZE, SYSTEMTIME, WPARAM,
    };
    use windows::Win32::Globalization::{
        GetDateFormatEx, GetTimeFormatEx, DATE_LONGDATE, TIME_NOSECONDS,
    };
    use windows::Win32::Graphics::Gdi::{
        AlphaBlend, BeginPaint, BitBlt, ClientToScreen, CreateCompatibleBitmap, CreateCompatibleDC,
        CreateDIBSection, CreateFontW, CreatePatternBrush, CreatePen, CreateSolidBrush, DeleteDC,
        DeleteObject, DrawTextW, EndPaint, ExcludeClipRect, FillRect, GetDC, GetDIBits,
        GetMonitorInfoW, GetObjectW, GetSysColorBrush, GetTextFaceW, IntersectClipRect,
        InvalidateRect, MonitorFromPoint, MonitorFromWindow, ReleaseDC, RestoreDC, RoundRect,
        SaveDC, ScreenToClient, SelectObject, SetBkMode, SetBrushOrgEx, SetStretchBltMode,
        SetTextColor, StretchDIBits, UnrealizeObject, AC_SRC_ALPHA, AC_SRC_OVER, BITMAP,
        BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION, CLEARTYPE_QUALITY, COLOR_WINDOW,
        DEFAULT_CHARSET, DIB_RGB_COLORS, DRAW_TEXT_FORMAT, DT_CALCRECT, DT_CENTER, DT_END_ELLIPSIS,
        DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER, DT_WORDBREAK, FF_MODERN, FF_SWISS, FIXED_PITCH,
        FW_NORMAL, FW_SEMIBOLD, HALFTONE, HBITMAP, HBRUSH, HDC, HFONT, HGDIOBJ, MONITORINFO,
        MONITOR_DEFAULTTONEAREST, PAINTSTRUCT, PS_SOLID, RGBQUAD, SRCCOPY, TRANSPARENT,
        VARIABLE_PITCH,
    };
    use windows::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_NORMAL, WIN32_FIND_DATAW};
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, IPersistFile,
        IServiceProvider, CLSCTX_ALL, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, STGM_READ,
    };
    use windows::Win32::System::Console::{AttachConsole, ATTACH_PARENT_PROCESS};
    use windows::Win32::System::Diagnostics::Debug::OutputDebugStringW;
    use windows::Win32::System::LibraryLoader::{GetModuleHandleW, LoadLibraryW};
    use windows::Win32::System::Ole::IOleWindow;
    use windows::Win32::System::Registry::{
        RegCloseKey, RegCreateKeyExW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW, HKEY,
        HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_DWORD, REG_NONE,
        REG_OPTION_NON_VOLATILE,
    };
    use windows::Win32::System::SystemInformation::GetTickCount;
    use windows::Win32::System::Threading::{AttachThreadInput, CreateMutexW, GetCurrentThreadId};
    use windows::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime};
    use windows::Win32::System::WinRT::{RoInitialize, RO_INIT_MULTITHREADED};
    use windows::Win32::UI::Accessibility::{
        CUIAutomation, IUIAutomation, IUIAutomation2, IUIAutomationElement,
        IUIAutomationSelectionItemPattern, IUIAutomationSelectionPattern, SetWinEventHook,
        TreeScope_Descendants, UIA_ControlTypePropertyId, UIA_ListControlTypeId,
        UIA_ListItemControlTypeId, UIA_SelectionItemPatternId, UIA_SelectionPatternId,
        UnhookWinEvent, HWINEVENTHOOK,
    };
    use windows::Win32::UI::Controls::RichEdit::{
        EDITSTREAM, EM_AUTOURLDETECT, EM_EXLIMITTEXT, EM_HIDESELECTION, EM_SETBKGNDCOLOR,
        EM_SETEVENTMASK, EM_SETTARGETDEVICE, EM_STREAMIN, MSFTEDIT_CLASS, SFF_PLAINRTF, SF_RTF,
        SF_TEXT,
    };
    use windows::Win32::UI::Controls::{
        IImageList, LoadIconWithScaleDown, ILD_IMAGE, ILD_PRESERVEALPHA, ILD_TRANSPARENT,
        LVM_GETSELECTEDCOUNT,
    };
    use windows::Win32::UI::HiDpi::{
        GetDpiForMonitor, GetDpiForSystem, GetDpiForWindow, GetSystemMetricsForDpi,
        SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
        MDT_EFFECTIVE_DPI,
    };
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, GetCapture, GetDoubleClickTime, GetFocus, ReleaseCapture, SendInput,
        SetCapture, SetFocus, TrackMouseEvent, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT,
        KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP, TME_LEAVE, TRACKMOUSEEVENT, VIRTUAL_KEY, VK_CONTROL,
        VK_ESCAPE, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT, VK_SPACE,
    };
    use windows::Win32::UI::Shell::Common::ITEMIDLIST;
    use windows::Win32::UI::Shell::{
        FolderItem, FolderItems, IEnumIDList, IFolderView, IFolderView2, ILFree, IShellBrowser,
        IShellFolder, IShellFolderViewDual, IShellItem, IShellItemImageFactory, IShellLinkW,
        IShellView, IShellWindows, IWebBrowser2, SHCreateItemFromParsingName,
        SHCreateItemWithParent, SHGetFileInfoW, SHGetImageList, SID_STopLevelBrowser,
        ShellExecuteExW, ShellLink, ShellWindows, Shell_NotifyIconW, CSIDL_DESKTOP, NIF_ICON,
        NIF_INFO, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIIF_INFO, NIM_ADD, NIM_DELETE, NIM_MODIFY,
        NIM_SETVERSION, NIN_SELECT, NOTIFYICONDATAW, NOTIFYICON_VERSION_4, SEE_MASK_FLAG_NO_UI,
        SHELLEXECUTEINFOW, SHFILEINFOW, SHGFI_SYSICONINDEX, SHGFI_TYPENAME,
        SHGFI_USEFILEATTRIBUTES, SIGDN_FILESYSPATH, SIIGBF_BIGGERSIZEOK, SIIGBF_ICONONLY,
        SLGP_RAWPATH, SVGIO_SELECTION, SVSI_SELECT, SWC_DESKTOP, SWFO_NEEDDISPATCH,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        AppendMenuW, BringWindowToTop, CallNextHookEx, CallWindowProcW, CreatePopupMenu,
        CreateWindowExW, DefWindowProcW, DestroyIcon, DestroyMenu, DestroyWindow, DispatchMessageW,
        EnumChildWindows, FindWindowExW, FindWindowW, GetAncestor, GetClassNameW, GetClientRect,
        GetCursorPos, GetForegroundWindow, GetGUIThreadInfo, GetIconInfo, GetMessageW, GetParent,
        GetSystemMetrics, GetWindowRect, GetWindowTextLengthW, GetWindowTextW,
        GetWindowThreadProcessId, HideCaret, IsWindow, IsWindowVisible, KillTimer, LoadCursorW,
        LoadImageW, MessageBoxW, MoveWindow, PeekMessageW, PostMessageW, PostQuitMessage,
        PostThreadMessageW, RegisterClassExW, RegisterWindowMessageW, SendMessageTimeoutW,
        SendMessageW, SetClassLongPtrW, SetForegroundWindow, SetTimer, SetWindowLongPtrW,
        SetWindowPos, SetWindowTextW, SetWindowsHookExW, ShowWindow, TrackPopupMenu,
        TranslateMessage, UnhookWindowsHookEx, WindowFromPoint, CS_DBLCLKS, CS_HREDRAW, CS_VREDRAW,
        ES_AUTOHSCROLL, ES_AUTOVSCROLL, ES_MULTILINE, ES_READONLY, EVENT_OBJECT_SELECTION,
        EVENT_OBJECT_SELECTIONWITHIN, EVENT_SYSTEM_FOREGROUND, GA_ROOT, GCLP_HICON, GCLP_HICONSM,
        GUITHREADINFO, GWLP_WNDPROC, HHOOK, HICON, HMENU, HTBOTTOM, HTBOTTOMLEFT, HTBOTTOMRIGHT,
        HTCAPTION, HTCLIENT, HTLEFT, HTRIGHT, HTTOP, HTTOPLEFT, HTTOPRIGHT, ICONINFO, ICON_BIG,
        ICON_SMALL, ICON_SMALL2, IDC_ARROW, IMAGE_FLAGS, IMAGE_ICON, KBDLLHOOKSTRUCT, LLKHF_UP,
        MA_NOACTIVATE, MB_ICONERROR, MB_ICONINFORMATION, MB_OK, MESSAGEBOX_STYLE, MF_STRING,
        MINMAXINFO, MSG, MSLLHOOKSTRUCT, PM_NOREMOVE, SB_BOTTOM, SB_PAGEDOWN, SB_PAGEUP, SB_TOP,
        SMTO_ABORTIFHUNG, SMTO_BLOCK, SM_CXFRAME, SM_CXPADDEDBORDER, SM_CXSCREEN, SM_CYSCREEN,
        SWP_NOACTIVATE, SWP_NOZORDER, SW_HIDE, SW_SHOWNOACTIVATE, SW_SHOWNORMAL, TPM_NONOTIFY,
        TPM_RETURNCMD, TPM_RIGHTBUTTON, WH_KEYBOARD_LL, WH_MOUSE_LL, WINDOW_EX_STYLE, WINDOW_STYLE,
        WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS, WMSZ_BOTTOM, WMSZ_BOTTOMLEFT,
        WMSZ_BOTTOMRIGHT, WMSZ_LEFT, WMSZ_RIGHT, WMSZ_TOP, WMSZ_TOPLEFT, WMSZ_TOPRIGHT, WM_APP,
        WM_CHAR, WM_CLOSE, WM_CONTEXTMENU, WM_DESTROY, WM_DPICHANGED, WM_ENTERSIZEMOVE,
        WM_ERASEBKGND, WM_EXITSIZEMOVE, WM_GETMINMAXINFO, WM_KEYDOWN, WM_KEYUP, WM_LBUTTONDBLCLK,
        WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDBLCLK, WM_MBUTTONDOWN, WM_MBUTTONUP,
        WM_MOUSEACTIVATE, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCHITTEST, WM_NCLBUTTONDBLCLK,
        WM_NCMOUSEMOVE, WM_NULL, WM_PAINT, WM_QUIT, WM_RBUTTONDBLCLK, WM_RBUTTONDOWN, WM_RBUTTONUP,
        WM_SETFOCUS, WM_SETFONT, WM_SETICON, WM_SIZE, WM_SIZING, WM_SYSKEYDOWN, WM_SYSKEYUP,
        WM_TIMER, WM_USER, WM_VSCROLL, WNDCLASSEXW, WNDCLASS_STYLES, WS_CHILD, WS_CLIPCHILDREN,
        WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_HSCROLL, WS_POPUP, WS_THICKFRAME,
        WS_VISIBLE, WS_VSCROLL,
    };

    const PREVIEW_CLASS: &str = "SpacepeekPreview";
    /// `dwExtraInfo` on a Space put back into a file dialog. ASCII `SPK1`.
    const SPACE_REINJECT_EXTRA: usize = 0x5350_4B31;
    /// UI Automation must not wait on a hung dialog. Milliseconds.
    const UIA_CONNECTION_TIMEOUT_MS: u32 = 250;
    const UIA_TRANSACTION_TIMEOUT_MS: u32 = 500;
    /// Address-bar captions that do not fit, including the terminating NUL,
    /// are rejected. A cut path is not a folder.
    const ADDRESS_TEXT_CAP: usize = 32 * 1024;
    const CLASS_TOOLBAR: &str = "ToolbarWindow32";
    const CLASS_BREADCRUMB_PARENT: &str = "Breadcrumb Parent";
    const MESSAGE_CLASS: &str = "SpacepeekMessage";
    const WM_SPACEPEEK_SPACE: u32 = WM_APP + 1;
    const WM_SPACEPEEK_ESC: u32 = WM_APP + 2;
    const WM_SPACEPEEK_LOADED: u32 = WM_APP + 3;
    const WM_SPACEPEEK_TRAY: u32 = WM_APP + 4;
    const WM_SPACEPEEK_NAV: u32 = WM_APP + 5;
    const WM_SPACEPEEK_SCROLL: u32 = WM_APP + 6;
    const WM_SPACEPEEK_WHEEL: u32 = WM_APP + 7;
    const WM_SPACEPEEK_FOREGROUND: u32 = WM_APP + 8;
    /// Posted from the edit control so a body double-click opens after that
    /// procedure returns. The window is gone before a triple-click can repeat it.
    const WM_SPACEPEEK_OPEN: u32 = WM_APP + 9;
    /// `wparam` is a [`ZoomOp`] code. One keyboard step.
    const WM_SPACEPEEK_ZOOM: u32 = WM_APP + 10;
    /// Shell-icon pixels for an unsupported file. `lparam` is `Box<IconMsg>`.
    const WM_SPACEPEEK_ICON: u32 = WM_APP + 11;
    /// First page of a PDF. `lparam` is `Box<PdfMsg>`. Posted by `spacepeek-pdf`.
    const WM_SPACEPEEK_PDF: u32 = WM_APP + 12;
    /// Sharper SVG bitmap. `lparam` is `Box<SvgZoomMsg>`. Posted by `spacepeek-svgzoom`.
    const WM_SPACEPEEK_SVG_ZOOM: u32 = WM_APP + 13;
    /// `WM_CAPTURECHANGED`. Kept local so the preview does not need extra features.
    const WM_CAPTURECHANGED: u32 = 0x0215;
    /// `NIN_KEYSELECT` is `WM_USER + 1`. The windows crate exports `NIN_SELECT` only.
    const NIN_KEYSELECT: u32 = WM_USER + 1;
    const EM_SETLIMITTEXT: u32 = 0x00C5;
    /// `EM_LINESCROLL`. Kept local so the edit control does not need the Controls feature.
    const EM_LINESCROLL: u32 = 0x00B6;
    /// `EM_STREAMIN` format. `SF_RTF` is the inbound RTF format. `SF_RTFNOOBJS`
    /// is outbound-only in richedit.h and also sets the `SF_TEXT` bit, so it is
    /// the wrong value to stream RTF in. `SFF_PLAINRTF` ignores language-specific
    /// keywords (`\lang` and similar); the RTF we generate does not use any.
    const STREAM_IN_FORMAT: u32 = SF_RTF | SFF_PLAINRTF;
    const _: () = {
        assert!(STREAM_IN_FORMAT & SF_TEXT == 0);
        assert!(STREAM_IN_FORMAT & SF_RTF == SF_RTF);
        assert!(STREAM_IN_FORMAT & SFF_PLAINRTF == SFF_PLAINRTF);
    };
    /// `EDITSTREAM` is `#[repr(C, packed(4))]` on 64-bit in windows 0.58, so
    /// `pfnCallback` is at byte 12 and the struct is 20 bytes. A naturally
    /// aligned layout would put the callback at 16 and RichEdit would call
    /// garbage. This is `cfg(windows)` via the enclosing module.
    #[cfg(all(windows, any(target_arch = "x86_64", target_arch = "aarch64")))]
    const _: () = {
        assert!(std::mem::size_of::<EDITSTREAM>() == 20);
        assert!(std::mem::offset_of!(EDITSTREAM, dwError) == 8);
        assert!(std::mem::offset_of!(EDITSTREAM, pfnCallback) == 12);
    };
    /// `WM_MOUSELEAVE`. Kept local so the preview does not need the Controls feature.
    const WM_MOUSELEAVE: u32 = 0x02A3;
    const NAV_TIMER_ID: usize = 1;
    const WATCH_TIMER_ID: usize = 2;
    /// Debounce for a settled SVG zoom. One-shot: the handler kills it, then
    /// arms it again only when the session still wants to wait.
    const SVG_ZOOM_TIMER_ID: usize = 3;
    /// Free a replaced SVG bitmap off the UI thread once it is at least this big.
    const SVG_BITMAP_DROP_BYTES: usize = 1024 * 1024;
    /// Backup for a missed foreground event while a session is open.
    const WATCH_INTERVAL_MS: u32 = 250;
    const WHEEL_LINES_PER_NOTCH: i32 = 3;
    const TRAY_ID: u32 = 1;
    const CMD_EXIT: usize = 1;
    const ALREADY_RUNNING: &str = "Spacepeek is already running. Right-click its icon in the notification area and choose Exit, or run spacepeek.exe --quit.";
    const NOT_RUNNING: &str = "Spacepeek is not running.";

    fn usage_text() -> String {
        format!(
            "Spacepeek {VERSION}\r\n\r\nUsage: spacepeek.exe [--quit] [--version]\r\n\r\nStart spacepeek.exe and leave it running. spacepeek.exe --quit asks the running instance to exit. spacepeek.exe --version prints the build version."
        )
    }

    struct LoadMsg {
        gen: Generation,
        result: std::result::Result<Preview, PreviewError>,
    }

    struct IconMsg {
        gen: Generation,
        started_tick: u32,
        /// Side length this worker was asked to fetch, in physical pixels.
        size_px: i32,
        pixels: Option<ShellIconPixels>,
    }

    struct PdfMsg {
        gen: Generation,
        result: std::result::Result<Preview, PreviewError>,
    }

    /// One sharp SVG raster. The worker keeps only the latest of these.
    struct SvgZoomJob {
        seq: u64,
        file_gen: Generation,
        path: PathBuf,
        width: u32,
        height: u32,
        dpi: u32,
        cancel: CancelToken,
        /// Message window that receives [`WM_SPACEPEEK_SVG_ZOOM`].
        hwnd: isize,
    }

    /// Posted result. `image` is `None` when the raster failed. A stale result
    /// is not posted; the UI drops one that no longer matches the session.
    struct SvgZoomMsg {
        seq: u64,
        file_gen: u64,
        width: u32,
        height: u32,
        image: Option<DecodedImage>,
    }

    /// Bitmap held back while the user is panning or dragging the border.
    struct HeldSharpSvg {
        seq: u64,
        file_gen: u64,
        image: DecodedImage,
    }

    /// One PDF render. The worker keeps only the latest of these.
    struct PdfRequest {
        gen: Generation,
        path: PathBuf,
        target: PdfTarget,
        limits: PdfLimits,
        cancel: CancelToken,
        /// Message window that receives [`WM_SPACEPEEK_PDF`].
        hwnd: isize,
    }

    /// Latest-request coalescing for the unsupported-file shell icon.
    ///
    /// Pixel data is the only thing that crosses from the worker. GDI handles
    /// created on that thread are destroyed there.
    #[derive(Default)]
    struct ShellIconState {
        wanted: Option<ShellIconWanted>,
        inflight: Option<ShellIconInflight>,
        /// Generation whose lookup already exceeded the timeout. Not retried.
        given_up: Option<Generation>,
        pixels: Option<std::sync::Arc<ShellIconPixels>>,
        /// Path and size of the last accepted lookup. Set on success and on a
        /// finished miss so the watch timer does not start the same fetch again.
        pixels_for: Option<ShellIconWanted>,
        last_icon_rect: Option<PxRect>,
    }

    #[derive(Clone)]
    struct ShellIconWanted {
        gen: Generation,
        path: PathBuf,
        size_px: i32,
    }

    #[derive(Clone, Copy)]
    struct ShellIconInflight {
        gen: Generation,
        size_px: i32,
        started_tick: u32,
    }

    struct App {
        state: PreviewState,
        cancel: CancelToken,
        msg_hwnd: HWND,
        preview_hwnd: HWND,
        edit_hwnd: HWND,
        explorer_hwnd: HWND,
        /// Parent of the desktop `SHELLDLL_DefView` (`Progman` or `WorkerW`).
        /// Null when the session origin is Explorer, a file dialog, or nothing is open.
        desktop_host_hwnd: HWND,
        /// The session origin is a common file dialog. [`Self::explorer_hwnd`] holds
        /// that `#32770` window. False for Explorer, the desktop, and while hidden.
        origin_dialog: bool,
        /// UI Automation client. Created the first time a dialog file is resolved,
        /// never at startup and never for Explorer or the desktop.
        uia: Option<IUIAutomation>,
        instance: HINSTANCE,
        /// DPI the current [`Self::small_icon`] / [`Self::large_icon`] were loaded
        /// for. Zero until the first successful load.
        icon_dpi: u32,
        /// Tray and caption icon from `LoadIconWithScaleDown`. Caller-owned.
        small_icon: HICON,
        /// Window-class and Alt-Tab icon. Caller-owned, same as `small_icon`.
        large_icon: HICON,
        /// Handles last handed to the preview window class. They stay alive
        /// until that class is pointed at a new pair. The hidden message class
        /// is updated before an old handle is destroyed, so it is not tracked.
        preview_class_small: HICON,
        preview_class_large: HICON,
        font: HFONT,
        header_font: HFONT,
        detail_font: HFONT,
        font_dpi: u32,
        /// Last user-chosen outer size, in logical pixels. Empty until a resize.
        sizes: SizeMemory,
        /// This HWND was created at the image size for a PDF message. Content
        /// updates keep those pixels, including an in-use, missing, or
        /// access-denied error that is no longer a PDF outcome. A drag still
        /// compares against the image default so 760×520 is not stored.
        pdf_image_opening: bool,
        /// Outer rect at the start of a size or move loop. Work-area limits are
        /// filled on the first `WM_SIZING`, so a header drag does not query them.
        size_drag: Option<SizeDrag>,
        /// Header and, for errors, the centred message. The edit holds file text.
        presented: Option<Presented>,
        /// Set for the duration of `on_space`. Explorer COM calls pump this STA
        /// thread, so a posted Space can otherwise re-enter `on_space`.
        space_busy: bool,
        /// `INPUT_GEN` at the moment the current load started. A Space or Esc
        /// posted after that must not be followed by a show.
        input_baseline: u64,
        /// Tick of the latest arrow that should reload the selection.
        last_nav_tick: Option<u32>,
        /// `selected_path` pumps the STA. Ignore a nested navigation read.
        nav_busy: bool,
        /// Pointer is inside the × hit-test area. Paint uses this; only a change
        /// invalidates, and only the button rect.
        close_hovered: bool,
        /// Filesystem path of the file the window is showing. Empty when hidden.
        /// A reload keeps the previous path until the new content is installed.
        shown_path: PathBuf,
        /// Fit, zoom, and pan for the current image. Reset when the file changes.
        image_view: ImageView,
        /// Left-drag on a zoomed image. Idle unless that drag is in progress.
        pan_drag: PanDrag,
        /// The gesture that just ended moved the picture, so the following
        /// double-click must not also open the file.
        suppress_dblclk: bool,
        /// Shell icon for the current unsupported/quick-info preview, if any.
        shell_icon: ShellIconState,
        /// Settled-zoom re-render for an SVG. No pixels; the worker owns those.
        svg_zoom: SvgZoomSession,
        /// A finished raster waiting until the pan or border drag ends.
        svg_zoom_held: Option<HeldSharpSvg>,
        /// Checkerboard pattern brush. One per cell size for the process.
        /// Rebuilt only when the monitor DPI changes that size. Opaque
        /// pictures never create it.
        checker: Option<CheckerBrush>,
        /// Premultiplied DIB for the transparent picture currently shown.
        /// Built once per bitmap so pan and zoom do not copy pixels. Opaque
        /// pictures leave this empty.
        image_blend: Option<ImageBlend>,
    }

    /// Cached GDI pattern for the transparency grid. The bitmap must outlive
    /// the brush: `CreatePatternBrush` does not copy it.
    struct CheckerBrush {
        cell_px: i32,
        brush: HBRUSH,
        bitmap: HBITMAP,
    }

    /// Source for `AlphaBlend` of one transparent image. The DIB stays
    /// selected into `mem` until the cache is dropped. The `Arc` is held so
    /// a later picture cannot reuse the same allocation address and match a
    /// stale cache entry.
    struct ImageBlend {
        image: Arc<DecodedImage>,
        mem: HDC,
        dib: HBITMAP,
        previous: HGDIOBJ,
        width: i32,
        height: i32,
    }

    /// Pointer position at mouse-down and the pan at that moment.
    ///
    /// Header drags never reach this: the header is `HTCAPTION`. A press on ×
    /// does not start it. At fit, the body does not start it either.
    struct PanDrag {
        origin_x: i32,
        origin_y: i32,
        origin_pan_x: i32,
        origin_pan_y: i32,
        tracking: bool,
        /// The pointer left the mouse-down point, so this gesture is a drag.
        moved: bool,
    }

    impl PanDrag {
        const fn idle() -> Self {
            Self {
                origin_x: 0,
                origin_y: 0,
                origin_pan_x: 0,
                origin_pan_y: 0,
                tracking: false,
                moved: false,
            }
        }
    }

    /// Centre captured for one resize. `limits` stays empty until `WM_SIZING`.
    #[derive(Clone, Copy)]
    struct SizeDrag {
        anchor: PxRect,
        limits: Option<SizeLimits>,
    }

    #[derive(Clone, Copy)]
    struct SizeLimits {
        work: PxRect,
        min: PxSize,
    }

    // The grip map lives in the platform-independent module. These asserts
    // fail the Windows build if the `windows` crate's `WMSZ_*` values drift.
    const _: () = {
        assert!(matches!(
            SizeGrip::from_wmsz(WMSZ_LEFT),
            Some(SizeGrip::Left)
        ));
        assert!(matches!(
            SizeGrip::from_wmsz(WMSZ_RIGHT),
            Some(SizeGrip::Right)
        ));
        assert!(matches!(SizeGrip::from_wmsz(WMSZ_TOP), Some(SizeGrip::Top)));
        assert!(matches!(
            SizeGrip::from_wmsz(WMSZ_TOPLEFT),
            Some(SizeGrip::TopLeft)
        ));
        assert!(matches!(
            SizeGrip::from_wmsz(WMSZ_TOPRIGHT),
            Some(SizeGrip::TopRight)
        ));
        assert!(matches!(
            SizeGrip::from_wmsz(WMSZ_BOTTOM),
            Some(SizeGrip::Bottom)
        ));
        assert!(matches!(
            SizeGrip::from_wmsz(WMSZ_BOTTOMLEFT),
            Some(SizeGrip::BottomLeft)
        ));
        assert!(matches!(
            SizeGrip::from_wmsz(WMSZ_BOTTOMRIGHT),
            Some(SizeGrip::BottomRight)
        ));
    };

    static APP: AtomicPtr<RefCell<App>> = AtomicPtr::new(std::ptr::null_mut());
    static MAIN_HWND: AtomicIsize = AtomicIsize::new(0);
    static TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);
    static TRAY_V4: AtomicBool = AtomicBool::new(false);
    static SHUTTING_DOWN: AtomicBool = AtomicBool::new(false);
    /// Preview HWND for the hook thread. Zero when there is no preview window.
    static PREVIEW_HWND: AtomicIsize = AtomicIsize::new(0);
    /// [`SessionPhase`] as a byte. The hook thread reads it.
    static PHASE: AtomicU8 = AtomicU8::new(0);
    /// The preview currently showing is an image. The hook thread reads it.
    static IMAGE_VISIBLE: AtomicBool = AtomicBool::new(false);
    /// Explorer that owns the current session. Zero when nothing is open.
    static ORIGIN_EXPLORER: AtomicIsize = AtomicIsize::new(0);
    /// Desktop `SHELLDLL_DefView` host while a desktop-origin session is open.
    /// Zero for Explorer origins and while hidden. The hook thread reads it.
    static ORIGIN_DESKTOP_HOST: AtomicIsize = AtomicIsize::new(0);
    /// The open session started in a common file dialog. The hook thread reads it.
    static ORIGIN_DIALOG: AtomicBool = AtomicBool::new(false);
    /// Bumped when Space or Esc is posted to the UI thread.
    static INPUT_GEN: AtomicU64 = AtomicU64::new(0);
    /// Sequence of the sharp SVG render the UI still wants. `0` means none.
    /// The worker drops a finished bitmap when this is not its sequence.
    /// resvg cannot stop mid-render, so the drop happens after that render.
    static SVG_ZOOM_WANTED: AtomicU64 = AtomicU64::new(0);
    /// Previous edit-control window procedure. Zero when the edit is gone.
    static EDIT_PROC: AtomicIsize = AtomicIsize::new(0);
    /// `Msftedit.dll` module. 0 = not loaded, −1 = load failed, else HMODULE bits.
    static MSFTEDIT: AtomicIsize = AtomicIsize::new(0);
    static FOREGROUND_HOOK: AtomicIsize = AtomicIsize::new(0);
    /// Selection WinEvent hook. Zero when no preview session is open.
    static SELECTION_HOOK: AtomicIsize = AtomicIsize::new(0);
    /// Explorer thread the selection hook is scoped to. Zero when unhooked.
    static SELECTION_HOOK_THREAD: AtomicU32 = AtomicU32::new(0);
    /// Explorer thread for which `SetWinEventHook` already failed. Zero when unset.
    static SELECTION_HOOK_FAILED: AtomicU32 = AtomicU32::new(0);
    /// Live shell-icon worker threads, including abandoned hung ones.
    static ICON_WORKERS: AtomicU32 = AtomicU32::new(0);
    // Hook-thread only. The low-level hook runs on `spacepeek-hook`.
    thread_local! {
        static REPEATS: RefCell<RepeatFilter> = const { RefCell::new(RepeatFilter::new()) };
        static TYPEAHEAD: RefCell<Typeahead> = const { RefCell::new(Typeahead::new(1_000)) };
        static SCROLLS: RefCell<ScrollHold> = const { RefCell::new(ScrollHold::new()) };
        static ZOOMS: RefCell<ZoomHold> = const { RefCell::new(ZoomHold::new()) };
    }

    struct HookThread {
        id: u32,
        join: std::thread::JoinHandle<()>,
    }

    pub fn run() -> windows::core::Result<std::process::ExitCode> {
        match parse_command(std::env::args()) {
            Command::Quit => return quit_running(),
            Command::Help => {
                info_box(&usage_text());
                return Ok(std::process::ExitCode::SUCCESS);
            }
            Command::Version => {
                let line = format!("spacepeek {VERSION}\n");
                if unsafe { AttachConsole(ATTACH_PARENT_PROCESS) }.is_ok() {
                    use std::io::Write;
                    let mut stdout = std::io::stdout();
                    let _ = stdout.write_all(line.as_bytes());
                    let _ = stdout.flush();
                } else {
                    info_box(line.trim_end());
                }
                return Ok(std::process::ExitCode::SUCCESS);
            }
            Command::Unknown => {
                info_box(&usage_text());
                return Ok(std::process::ExitCode::from(1));
            }
            Command::Run => {}
        }

        let held = match acquire_singleton() {
            Ok(Some(handle)) => handle,
            Ok(None) => {
                info_box(ALREADY_RUNNING);
                return Ok(std::process::ExitCode::from(1));
            }
            Err(err) => return Err(err),
        };

        let module = unsafe { GetModuleHandleW(PCWSTR::null())? };
        let instance = HINSTANCE::from(module);
        let app = Box::leak(Box::new(RefCell::new(App {
            state: PreviewState::Hidden,
            cancel: CancelToken::new(),
            msg_hwnd: HWND::default(),
            preview_hwnd: HWND::default(),
            edit_hwnd: HWND::default(),
            explorer_hwnd: HWND::default(),
            desktop_host_hwnd: HWND::default(),
            origin_dialog: false,
            uia: None,
            instance,
            icon_dpi: 0,
            small_icon: HICON::default(),
            large_icon: HICON::default(),
            preview_class_small: HICON::default(),
            preview_class_large: HICON::default(),
            font: HFONT::default(),
            header_font: HFONT::default(),
            detail_font: HFONT::default(),
            font_dpi: 0,
            sizes: SizeMemory::new(),
            pdf_image_opening: false,
            size_drag: None,
            presented: None,
            space_busy: false,
            input_baseline: 0,
            last_nav_tick: None,
            nav_busy: false,
            close_hovered: false,
            shown_path: PathBuf::new(),
            image_view: ImageView::fit(),
            pan_drag: PanDrag::idle(),
            suppress_dblclk: false,
            shell_icon: ShellIconState::default(),
            svg_zoom: SvgZoomSession::default(),
            svg_zoom_held: None,
            checker: None,
            image_blend: None,
        })));
        APP.store(app, Ordering::Release);

        unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
            let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            // Once, at the system DPI. A later monitor change reloads.
            refresh_icons(GetDpiForSystem());
            register_class(instance, MESSAGE_CLASS, CS_HREDRAW | CS_VREDRAW)?;
            // `CS_DBLCLKS` so an image or message body (drawn by this window,
            // not an edit child) receives `WM_LBUTTONDBLCLK`.
            register_class(
                instance,
                PREVIEW_CLASS,
                CS_HREDRAW | CS_VREDRAW | CS_DBLCLKS,
            )?;
            let msg_hwnd = create_message_window(instance)?;
            app.borrow_mut().msg_hwnd = msg_hwnd;
            MAIN_HWND.store(msg_hwnd.0 as isize, Ordering::Release);
            register_taskbar_created();
            set_window_icons(msg_hwnd);
            let tray_ready = add_tray_icon(msg_hwnd);
            install_foreground_hook();

            // The hook cannot share this thread: a slow Explorer COM call on the
            // STA would stall every keystroke, and Windows may silently unhook it.
            let hook = match start_hook_thread(instance) {
                Ok(hook) => hook,
                Err(err) => {
                    remove_foreground_hook();
                    remove_selection_hook();
                    remove_tray_icon(msg_hwnd);
                    let _ = DestroyWindow(msg_hwnd);
                    discard_icons();
                    release_dialog_automation();
                    CoUninitialize();
                    return Err(err);
                }
            };
            // Hook and tray are already in. The HKCU read and the balloon come
            // after that so they cannot delay the hook. A failed notify leaves
            // the flag unset. `TaskbarCreated` only replaces the icon.
            if tray_ready {
                maybe_show_first_run_balloon(msg_hwnd);
            }
            let mut msg = MSG::default();
            loop {
                let rc = GetMessageW(&mut msg, HWND::default(), 0, 0);
                if rc.0 == 0 || rc.0 == -1 {
                    break;
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            stop_hook_thread(hook);
            remove_foreground_hook();
            remove_selection_hook();
            release_dialog_automation();
            CoUninitialize();
        }

        let _held = held;
        Ok(std::process::ExitCode::SUCCESS)
    }

    pub fn report(text: &str) {
        message_box(text, MB_OK | MB_ICONERROR);
    }

    fn info_box(text: &str) {
        message_box(text, MB_OK | MB_ICONINFORMATION);
    }

    fn message_box(text: &str, style: MESSAGEBOX_STYLE) {
        let body = utf16(text);
        let title = utf16("Spacepeek");
        unsafe {
            MessageBoxW(
                HWND::default(),
                PCWSTR(body.as_ptr()),
                PCWSTR(title.as_ptr()),
                style,
            );
        }
    }

    fn quit_running() -> windows::core::Result<std::process::ExitCode> {
        let class_name = utf16(MESSAGE_CLASS);
        let found = unsafe { FindWindowW(PCWSTR(class_name.as_ptr()), PCWSTR::null()) };
        let Ok(hwnd) = found else {
            info_box(NOT_RUNNING);
            return Ok(std::process::ExitCode::from(1));
        };
        unsafe { PostMessageW(hwnd, WM_CLOSE, WPARAM(0), LPARAM(0))? };
        Ok(std::process::ExitCode::SUCCESS)
    }

    fn acquire_singleton() -> windows::core::Result<Option<HANDLE>> {
        unsafe {
            if let Some(handle) = try_mutex(w_global()) {
                return Ok(handle);
            }
            if let Some(handle) = try_mutex(w_local()) {
                return Ok(handle);
            }
            Err(windows::core::Error::from_win32())
        }
    }

    fn w_global() -> Vec<u16> {
        utf16("Global\\SpacepeekSingleton")
    }

    fn w_local() -> Vec<u16> {
        utf16("Local\\SpacepeekSingleton")
    }

    unsafe fn try_mutex(name: Vec<u16>) -> Option<Option<HANDLE>> {
        SetLastError(ERROR_SUCCESS);
        let handle = CreateMutexW(None, true, PCWSTR(name.as_ptr())).ok()?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            let _ = CloseHandle(handle);
            Some(None)
        } else {
            Some(Some(handle))
        }
    }

    fn app() -> &'static RefCell<App> {
        let ptr = APP.load(Ordering::Acquire);
        debug_assert!(!ptr.is_null());
        unsafe { &*ptr }
    }

    fn with_app<R>(f: impl FnOnce(&App) -> R) -> R {
        f(&app().borrow())
    }

    fn with_app_mut<R>(f: impl FnOnce(&mut App) -> R) -> R {
        f(&mut app().borrow_mut())
    }

    fn main_hwnd() -> HWND {
        HWND(MAIN_HWND.load(Ordering::Acquire) as *mut _)
    }

    fn start_hook_thread(instance: HINSTANCE) -> windows::core::Result<HookThread> {
        let (tx, rx) = std::sync::mpsc::channel();
        // Handles are raw pointers and not Send. Pass the bits across the thread.
        let instance_bits = instance.0 as isize;
        let join = std::thread::Builder::new()
            .name("spacepeek-hook".to_string())
            .spawn(move || hook_thread_main(instance_bits, tx))
            .map_err(windows::core::Error::from)?;
        match rx.recv() {
            Ok(Ok(id)) => Ok(HookThread { id, join }),
            Ok(Err(err)) => {
                let _ = join.join();
                Err(err)
            }
            Err(_) => {
                let _ = join.join();
                Err(windows::core::Error::new(
                    E_FAIL,
                    "hook thread exited before installing the keyboard hook",
                ))
            }
        }
    }

    fn stop_hook_thread(hook: HookThread) {
        unsafe {
            let _ = PostThreadMessageW(hook.id, WM_QUIT, WPARAM(0), LPARAM(0));
        }
        let _ = hook.join.join();
    }

    fn hook_thread_main(
        instance_bits: isize,
        tx: std::sync::mpsc::Sender<windows::core::Result<u32>>,
    ) {
        unsafe {
            let instance = HINSTANCE(instance_bits as *mut _);
            let mut msg = MSG::default();
            // The queue must exist before the UI thread can post WM_QUIT.
            let _ = PeekMessageW(&mut msg, HWND::default(), 0, 0, PM_NOREMOVE);
            let id = GetCurrentThreadId();
            let hook = match SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard_proc), instance, 0) {
                Ok(hook) => hook,
                Err(err) => {
                    let _ = tx.send(Err(err));
                    return;
                }
            };
            let mouse = SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_proc), instance, 0).ok();
            if mouse.is_none() {
                debug_log("Spacepeek: mouse wheel hook was not installed\n");
            }
            if tx.send(Ok(id)).is_err() {
                if let Some(mouse) = mouse {
                    let _ = UnhookWindowsHookEx(mouse);
                }
                let _ = UnhookWindowsHookEx(hook);
                return;
            }
            loop {
                let rc = GetMessageW(&mut msg, HWND::default(), 0, 0);
                if rc.0 == 0 || rc.0 == -1 {
                    break;
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            if let Some(mouse) = mouse {
                let _ = UnhookWindowsHookEx(mouse);
            }
            let _ = UnhookWindowsHookEx(hook);
        }
    }

    unsafe extern "system" fn keyboard_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        if code < 0 {
            return CallNextHookEx(HHOOK::default(), code, wparam, lparam);
        }
        let kb = &*(lparam.0 as *const KBDLLHOOKSTRUCT);
        // Space put back into a file dialog. No state changes, so it cannot loop.
        if kb.dwExtraInfo == SPACE_REINJECT_EXTRA {
            return CallNextHookEx(HHOOK::default(), code, wparam, lparam);
        }
        let vk = kb.vkCode as u16;
        let up = kb.flags.contains(LLKHF_UP);
        let phase = if up { KeyPhase::Up } else { KeyPhase::Down };
        let Some(key) = hook_key_from_vk(vk) else {
            if !up {
                note_typeahead(vk, kb.time);
            }
            return CallNextHookEx(HHOOK::default(), code, wparam, lparam);
        };
        match key {
            HookKey::Nav(nav) => handle_nav(code, wparam, lparam, nav, phase, kb.time),
            HookKey::Space => handle_toggle(
                code,
                wparam,
                lparam,
                HookKey::Space,
                TrackedKey::Space,
                phase,
                kb.time,
            ),
            HookKey::Esc => handle_toggle(
                code,
                wparam,
                lparam,
                HookKey::Esc,
                TrackedKey::Esc,
                phase,
                kb.time,
            ),
            HookKey::Zoom(zoom) => handle_zoom(code, wparam, lparam, zoom, vk, phase, kb.time),
        }
    }

    fn handle_nav(
        code: i32,
        wparam: WPARAM,
        lparam: LPARAM,
        nav: NavKey,
        phase: KeyPhase,
        tick: u32,
    ) -> LRESULT {
        let ctx = hook_context(tick);
        let decision = decide_hook_key(&ctx, HookKey::Nav(nav));
        if phase == KeyPhase::Down {
            note_nav_typeahead(&ctx, &decision);
        }
        match (phase, decision) {
            (KeyPhase::Down, HookDecision::Scroll(op)) => {
                let repeat =
                    SCROLLS.with(|slot| slot.borrow_mut().observe(nav, KeyPhase::Down, true));
                if repeat.act && !post_app_param(WM_SPACEPEEK_SCROLL, usize::from(op.code())) {
                    SCROLLS.with(|slot| slot.borrow_mut().release(nav));
                    return call_next(code, wparam, lparam);
                }
                if repeat.swallow {
                    return LRESULT(1);
                }
            }
            (KeyPhase::Down, HookDecision::FollowSelection) => {
                // Explorer still has focus, so the key moves the selection.
                // The UI re-reads it after the debounce.
                let _ = post_app(WM_SPACEPEEK_NAV);
            }
            _ => {
                let take = matches!(decision, HookDecision::Scroll(_));
                let repeat = SCROLLS.with(|slot| slot.borrow_mut().observe(nav, phase, take));
                if repeat.swallow {
                    return LRESULT(1);
                }
            }
        }
        call_next(code, wparam, lparam)
    }

    fn note_nav_typeahead(ctx: &HookContext, decision: &HookDecision) {
        if !ctx.explorer_list_focused {
            TYPEAHEAD.with(|slot| slot.borrow_mut().clear());
            return;
        }
        if ctx.modifiers.command() {
            return;
        }
        // Arrows end Explorer's search. Page keys are swallowed, but the search
        // is over either way, so the next Space can open a preview again.
        if matches!(
            decision,
            HookDecision::FollowSelection | HookDecision::Scroll(_) | HookDecision::Pass
        ) {
            TYPEAHEAD.with(|slot| slot.borrow_mut().observe(TypeaheadKey::Cancels, 0));
        }
    }

    fn handle_toggle(
        code: i32,
        wparam: WPARAM,
        lparam: LPARAM,
        key: HookKey,
        tracked: TrackedKey,
        phase: KeyPhase,
        tick: u32,
    ) -> LRESULT {
        // The desktop selection count matters for Space. Esc does not read it,
        // and a key-up follows the latch from the first down.
        let read_desktop_selection = phase == KeyPhase::Down && matches!(key, HookKey::Space);
        let ctx = hook_context_for(tick, read_desktop_selection);
        let decision = decide_hook_key(&ctx, key);
        if phase == KeyPhase::Down {
            note_toggle_typeahead(&ctx, key, &decision, tick);
        }
        // CancelPending posts and does not swallow, so Explorer still sees Esc.
        // The repeat filter would swallow the rest of the press, so the latch
        // is cleared after a successful post.
        let (intercept, pass_through) = match decision {
            HookDecision::Space | HookDecision::Dismiss => (true, false),
            HookDecision::CancelPending => (true, true),
            _ => (false, false),
        };
        let intercept = if phase == KeyPhase::Up {
            false
        } else {
            intercept
        };
        let mut repeat = REPEATS.with(|slot| slot.borrow_mut().observe(tracked, phase, intercept));
        if repeat.act {
            let msg = match tracked {
                TrackedKey::Space => WM_SPACEPEEK_SPACE,
                TrackedKey::Esc => WM_SPACEPEEK_ESC,
            };
            if !post_app(msg) {
                REPEATS.with(|slot| slot.borrow_mut().set_swallowed(tracked, false));
                return call_next(code, wparam, lparam);
            }
            INPUT_GEN.fetch_add(1, Ordering::Release);
            if pass_through {
                REPEATS.with(|slot| slot.borrow_mut().set_swallowed(tracked, false));
                repeat.swallow = false;
            }
        }
        if repeat.swallow {
            return LRESULT(1);
        }
        call_next(code, wparam, lparam)
    }

    fn note_toggle_typeahead(ctx: &HookContext, key: HookKey, decision: &HookDecision, tick: u32) {
        if !ctx.explorer_list_focused {
            TYPEAHEAD.with(|slot| slot.borrow_mut().clear());
            return;
        }
        if ctx.modifiers.command() {
            return;
        }
        match (key, decision) {
            (HookKey::Esc, _) => {
                TYPEAHEAD.with(|slot| slot.borrow_mut().observe(TypeaheadKey::Cancels, tick));
            }
            (HookKey::Space, HookDecision::Pass) if ctx.typeahead_active => {
                TYPEAHEAD.with(|slot| slot.borrow_mut().observe(TypeaheadKey::PassedSpace, tick));
            }
            _ => {}
        }
    }

    fn handle_zoom(
        code: i32,
        wparam: WPARAM,
        lparam: LPARAM,
        zoom: ZoomKey,
        vk: u16,
        phase: KeyPhase,
        tick: u32,
    ) -> LRESULT {
        let ctx = hook_context(tick);
        let decision = decide_hook_key(&ctx, HookKey::Zoom(zoom));
        // Intercepted zoom keys are [`TypeaheadKey::Ignored`], so they do not
        // arm type-ahead. A key we pass through is classified as usual.
        if phase == KeyPhase::Down {
            note_typeahead_kind(typeahead_for_decision(vk, ctx.modifiers, decision), tick);
        }
        let take = matches!(decision, HookDecision::Zoom(_));
        let repeat = ZOOMS.with(|slot| slot.borrow_mut().observe(zoom, phase, take));
        if repeat.act {
            let op = match decision {
                HookDecision::Zoom(op) => op.code(),
                _ => 0,
            };
            if op == 0 || !post_app_param(WM_SPACEPEEK_ZOOM, usize::from(op)) {
                ZOOMS.with(|slot| slot.borrow_mut().release(zoom));
                if phase == KeyPhase::Down {
                    note_typeahead_kind(
                        typeahead_for_decision(vk, ctx.modifiers, HookDecision::Pass),
                        tick,
                    );
                }
                return call_next(code, wparam, lparam);
            }
        }
        if repeat.swallow {
            return LRESULT(1);
        }
        call_next(code, wparam, lparam)
    }

    unsafe extern "system" fn mouse_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        if code < 0 {
            return CallNextHookEx(HHOOK::default(), code, wparam, lparam);
        }
        let message = wparam.0 as u32;
        if message == WM_MOUSEWHEEL {
            let ms = &*(lparam.0 as *const MSLLHOOKSTRUCT);
            if !point_in_preview(ms.pt) {
                return CallNextHookEx(HHOOK::default(), code, wparam, lparam);
            }
            let delta = i32::from((ms.mouseData >> 16) as i16);
            // The screen point is the zoom anchor. Text scrolling ignores it.
            let packed = pack_screen_point(ms.pt.x, ms.pt.y);
            if delta != 0
                && post_app_message(WM_SPACEPEEK_WHEEL, delta as u32 as usize, packed as isize)
            {
                return LRESULT(1);
            }
            return CallNextHookEx(HHOOK::default(), code, wparam, lparam);
        }
        // A button release only asks the UI thread to re-read Explorer after
        // the click has been applied. The hook thread must not call
        // `selected_path`, and the click is never swallowed.
        if is_selection_pointer_message(message) && !current_phase().is_hidden() {
            let ms = &*(lparam.0 as *const MSLLHOOKSTRUCT);
            if should_reload_after_pointer(true, message, pointer_target(ms.pt)) {
                let _ = post_app(WM_SPACEPEEK_NAV);
            }
        }
        CallNextHookEx(HHOOK::default(), code, wparam, lparam)
    }

    fn call_next(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        unsafe { CallNextHookEx(HHOOK::default(), code, wparam, lparam) }
    }

    fn hook_context(tick: u32) -> HookContext {
        hook_context_for(tick, false)
    }

    fn hook_context_for(tick: u32, read_desktop_selection: bool) -> HookContext {
        let modifiers = read_modifiers();
        let foreground = unsafe { GetForegroundWindow() };
        let surface = shell_surface_of(foreground);
        let explorer_list_focused = surface.list_focused();
        // Desktop Space only. Explorer is classified and then skipped, so it
        // is not sent `LVM_GETSELECTEDCOUNT`. A timeout or a failed call is
        // `Unknown`, and Space is taken as before.
        let desktop_selection = if read_desktop_selection && surface == ShellSurface::Desktop {
            desktop_list_selection(focus_hwnd(foreground))
        } else {
            DesktopSelection::Unknown
        };
        let typeahead_active = explorer_list_focused
            && TYPEAHEAD.with(|slot| {
                let mut typeahead = slot.borrow_mut();
                typeahead.set_window_ms(typeahead_window_ms(unsafe { GetDoubleClickTime() }));
                typeahead.active(tick)
            });
        HookContext {
            phase: current_phase(),
            explorer_list_focused,
            surface,
            desktop_selection,
            preview_is_foreground: preview_is_foreground(),
            origin_is_foreground: origin_is_foreground(),
            origin_is_dialog: ORIGIN_DIALOG.load(Ordering::Acquire),
            modifiers,
            typeahead_active,
            image_visible: IMAGE_VISIBLE.load(Ordering::Acquire),
        }
    }

    /// `LVM_GETSELECTEDCOUNT` on the desktop `SysListView32`. The message
    /// takes no pointers, so it works cross-process. Call this only after
    /// the focus has been classified as [`ShellSurface::Desktop`].
    ///
    /// A zero return from `SendMessageTimeoutW` is a timeout or a failure.
    /// The count slot is unchanged in that case, so it must not be read as
    /// "nothing selected". That outcome is [`DesktopSelection::Unknown`],
    /// and the hook still takes Space.
    fn desktop_list_selection(focus: HWND) -> DesktopSelection {
        if focus.0.is_null() {
            return DesktopSelection::Unknown;
        }
        let mut result = 0usize;
        let returned = unsafe {
            SendMessageTimeoutW(
                focus,
                LVM_GETSELECTEDCOUNT,
                WPARAM(0),
                LPARAM(0),
                SMTO_ABORTIFHUNG | SMTO_BLOCK,
                DESKTOP_SELECTION_TIMEOUT_MS,
                Some(&mut result),
            )
        };
        if returned.0 == 0 {
            DesktopSelection::Unknown
        } else {
            DesktopSelection::Known(u32::try_from(result).unwrap_or(u32::MAX))
        }
    }

    fn note_typeahead(vk: u16, tick: u32) {
        let modifiers = read_modifiers();
        note_typeahead_kind(classify_typeahead_vk(vk, modifiers), tick);
    }

    fn note_typeahead_kind(kind: TypeaheadKey, tick: u32) {
        if kind == TypeaheadKey::Ignored {
            return;
        }
        let list = explorer_list_focused();
        TYPEAHEAD.with(|slot| {
            let mut typeahead = slot.borrow_mut();
            if !list {
                typeahead.clear();
                return;
            }
            typeahead.set_window_ms(typeahead_window_ms(unsafe { GetDoubleClickTime() }));
            typeahead.observe(kind, tick);
        });
    }

    fn current_phase() -> SessionPhase {
        SessionPhase::from_code(PHASE.load(Ordering::Acquire))
    }

    fn publish_session(
        state: &PreviewState,
        explorer: HWND,
        desktop_host: HWND,
        origin_dialog: bool,
    ) {
        let phase = session_phase(state);
        let (origin, host, dialog) = if phase.is_hidden() {
            (0, 0, false)
        } else {
            (explorer.0 as isize, desktop_host.0 as isize, origin_dialog)
        };
        // Window and origin kind first, then the phase, so a hook that sees a
        // session also sees which window it belongs to.
        ORIGIN_EXPLORER.store(origin, Ordering::Release);
        ORIGIN_DESKTOP_HOST.store(host, Ordering::Release);
        ORIGIN_DIALOG.store(dialog, Ordering::Release);
        PHASE.store(phase as u8, Ordering::Release);
    }

    fn sync_watch_timer() {
        let hwnd = main_hwnd();
        if !hwnd.0.is_null() {
            unsafe {
                if current_phase().is_hidden() {
                    let _ = KillTimer(hwnd, WATCH_TIMER_ID);
                } else {
                    let _ = SetTimer(hwnd, WATCH_TIMER_ID, WATCH_INTERVAL_MS, None);
                }
            }
        }
        // Same lifetime as the watch timer: only while a session is open.
        sync_selection_hook();
    }

    fn origin_is_foreground() -> bool {
        let bits = ORIGIN_EXPLORER.load(Ordering::Acquire);
        if bits == 0 {
            return false;
        }
        let explorer = HWND(bits as *mut _);
        let foreground = unsafe { GetForegroundWindow() };
        if unsafe { IsWindow(explorer).as_bool() } && foreground == explorer {
            return true;
        }
        let host = ORIGIN_DESKTOP_HOST.load(Ordering::Acquire);
        if host == 0 {
            return false;
        }
        let host = HWND(host as *mut _);
        unsafe {
            IsWindow(host).as_bool() && (foreground == host || desktop_foreground_hwnd(foreground))
        }
    }

    fn preview_is_foreground() -> bool {
        let bits = PREVIEW_HWND.load(Ordering::Acquire);
        if bits == 0 {
            return false;
        }
        let preview = HWND(bits as *mut _);
        unsafe {
            IsWindow(preview).as_bool()
                && IsWindowVisible(preview).as_bool()
                && GetForegroundWindow() == preview
        }
    }

    fn explorer_list_focused() -> bool {
        shell_surface_now().list_focused()
    }

    /// Classify the focused control. Explorer is the first branch so a
    /// `CabinetWClass` foreground still costs two class-name reads. Desktop
    /// is second. A common file dialog (`#32770`) reads the focus class and
    /// its parent, not the title. Any other foreground class stops after the
    /// one class-name read.
    fn shell_surface_now() -> ShellSurface {
        shell_surface_of(unsafe { GetForegroundWindow() })
    }

    fn shell_surface_of(foreground: HWND) -> ShellSurface {
        let mut fg_buf = [0u8; 64];
        let Some(fg_class) = class_name_ascii(foreground, &mut fg_buf) else {
            return ShellSurface::Other;
        };
        if fg_class == CLASS_CABINET {
            let mut focus_buf = [0u8; 64];
            let focus_class =
                class_name_ascii(focus_hwnd(foreground), &mut focus_buf).unwrap_or("");
            return classify_shell_surface(fg_class, focus_class, "", None);
        }
        if is_desktop_host_class(fg_class) {
            let focus = focus_hwnd(foreground);
            let mut focus_buf = [0u8; 64];
            let Some(focus_class) = class_name_ascii(focus, &mut focus_buf) else {
                return ShellSurface::Other;
            };
            let parent = unsafe { GetParent(focus).unwrap_or_default() };
            let mut parent_buf = [0u8; 64];
            let parent_class = class_name_ascii(parent, &mut parent_buf).unwrap_or("");
            let mut title_buf = [0u8; 64];
            let title = window_title_ascii(focus, &mut title_buf);
            return classify_shell_surface(fg_class, focus_class, parent_class, title);
        }
        if fg_class == CLASS_DIALOG {
            let focus = focus_hwnd(foreground);
            let mut focus_buf = [0u8; 64];
            let focus_class = class_name_ascii(focus, &mut focus_buf).unwrap_or("");
            let parent = unsafe { GetParent(focus).unwrap_or_default() };
            let mut parent_buf = [0u8; 64];
            let parent_class = class_name_ascii(parent, &mut parent_buf).unwrap_or("");
            return classify_shell_surface(fg_class, focus_class, parent_class, None);
        }
        ShellSurface::Other
    }

    fn publish_preview_hwnd(hwnd: HWND) {
        PREVIEW_HWND.store(hwnd.0 as isize, Ordering::Release);
    }

    fn publish_image_visible(presented: Option<&Presented>) {
        let on = matches!(presented, Some(Presented::Image { .. }));
        IMAGE_VISIBLE.store(on, Ordering::Release);
    }

    fn post_app(msg: u32) -> bool {
        post_app_param(msg, 0)
    }

    fn post_app_param(msg: u32, wparam: usize) -> bool {
        post_app_message(msg, wparam, 0)
    }

    fn post_app_message(msg: u32, wparam: usize, lparam: isize) -> bool {
        let hwnd = main_hwnd();
        if hwnd.0.is_null() {
            return false;
        }
        unsafe { PostMessageW(hwnd, msg, WPARAM(wparam), LPARAM(lparam)).is_ok() }
    }

    fn read_modifiers() -> Modifiers {
        fn down(vk: VIRTUAL_KEY) -> bool {
            unsafe { GetAsyncKeyState(i32::from(vk.0)) < 0 }
        }
        Modifiers {
            ctrl: down(VK_CONTROL),
            alt: down(VK_MENU),
            win: down(VK_LWIN) || down(VK_RWIN),
            shift: down(VK_SHIFT),
        }
    }

    fn point_in_preview(pt: POINT) -> bool {
        let bits = PREVIEW_HWND.load(Ordering::Acquire);
        if bits == 0 {
            return false;
        }
        let hwnd = HWND(bits as *mut _);
        unsafe {
            if !IsWindowVisible(hwnd).as_bool() {
                return false;
            }
            let mut rect = RECT::default();
            if GetWindowRect(hwnd, &mut rect).is_err() {
                return false;
            }
            pt.x >= rect.left && pt.x < rect.right && pt.y >= rect.top && pt.y < rect.bottom
        }
    }

    fn hooked_preview() -> HWND {
        HWND(PREVIEW_HWND.load(Ordering::Acquire) as *mut _)
    }

    fn hooked_origin() -> HWND {
        HWND(ORIGIN_EXPLORER.load(Ordering::Acquire) as *mut _)
    }

    fn hooked_desktop_host() -> HWND {
        HWND(ORIGIN_DESKTOP_HOST.load(Ordering::Acquire) as *mut _)
    }

    /// Preview is tested first. The preview sits above Explorer, so a point on
    /// its header, × button, or body is the preview even when that point is
    /// also inside the Explorer rectangle.
    fn pointer_target(pt: POINT) -> SelectionTarget {
        classify_hwnd(unsafe { WindowFromPoint(pt) })
    }

    fn classify_hwnd(hwnd: HWND) -> SelectionTarget {
        if same_root(hwnd, hooked_preview()) {
            SelectionTarget::Preview
        } else if same_root(hwnd, hooked_origin()) {
            SelectionTarget::Origin
        } else if same_root(hwnd, hooked_desktop_host()) {
            // Desktop icons live under WorkerW after a slideshow / Win+Tab,
            // while GetForegroundWindow is still Progman.
            SelectionTarget::Origin
        } else {
            SelectionTarget::Elsewhere
        }
    }

    fn same_root(hwnd: HWND, root: HWND) -> bool {
        if hwnd.0.is_null() || root.0.is_null() {
            return false;
        }
        unsafe {
            if !IsWindow(hwnd).as_bool() || !IsWindow(root).as_bool() {
                return false;
            }
        }
        if hwnd == root {
            return true;
        }
        unsafe {
            let ancestor = GetAncestor(hwnd, GA_ROOT);
            !ancestor.0.is_null() && ancestor == root
        }
    }

    fn install_foreground_hook() {
        unsafe {
            let hook = SetWinEventHook(
                EVENT_SYSTEM_FOREGROUND,
                EVENT_SYSTEM_FOREGROUND,
                HMODULE(std::ptr::null_mut()),
                Some(foreground_event),
                0,
                0,
                WINEVENT_OUTOFCONTEXT,
            );
            FOREGROUND_HOOK.store(hook.0 as isize, Ordering::Release);
            if hook.0.is_null() {
                debug_log("Spacepeek: foreground hook was not installed\n");
            }
        }
    }

    fn remove_foreground_hook() {
        let bits = FOREGROUND_HOOK.swap(0, Ordering::AcqRel);
        if bits == 0 {
            return;
        }
        unsafe {
            let _ = UnhookWinEvent(HWINEVENTHOOK(bits as *mut _));
        }
    }

    /// Selection changes in the origin Explorer, only while a preview session
    /// is open.
    ///
    /// `EVENT_OBJECT_SELECTION` through `EVENT_OBJECT_SELECTIONWITHIN` are
    /// delivered out of context on this UI thread, scoped to the origin
    /// window's thread. The callback posts the same debounced reload the arrow
    /// keys use. It does not call `selected_path` (that COM call pumps this
    /// STA) and it does not activate the preview.
    ///
    /// A shell connection point (`DShellFolderViewEvents`) is also event-driven,
    /// but Explorer replaces that view object on navigation, and the sink runs
    /// on Explorer's call stack. This hook stays valid for the whole session.
    /// A mouse-button release inside the origin window posts the same reload,
    /// because some Explorer views do not raise a selection event for a click.
    /// The click itself is not the new path: `reload_selection` reads it after
    /// `NAV_RELOAD_DELAY_MS`, which is a delay, not a measured latency. One
    /// click can produce the release and several selection events; the shared
    /// timer collapses them into one read. Nothing is installed while idle.
    fn sync_selection_hook() {
        if current_phase().is_hidden() {
            remove_selection_hook();
            return;
        }
        let explorer = hooked_origin();
        if explorer.0.is_null() || unsafe { !IsWindow(explorer).as_bool() } {
            remove_selection_hook();
            return;
        }
        let mut pid = 0u32;
        let thread = unsafe { GetWindowThreadProcessId(explorer, Some(&mut pid)) };
        if thread == 0 {
            remove_selection_hook();
            return;
        }
        if SELECTION_HOOK.load(Ordering::Acquire) != 0
            && SELECTION_HOOK_THREAD.load(Ordering::Acquire) == thread
        {
            return;
        }
        if SELECTION_HOOK_FAILED.load(Ordering::Acquire) == thread {
            return;
        }
        remove_selection_hook();
        unsafe {
            let flags = WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS;
            let mut hook = SetWinEventHook(
                EVENT_OBJECT_SELECTION,
                EVENT_OBJECT_SELECTIONWITHIN,
                HMODULE(std::ptr::null_mut()),
                Some(selection_event),
                pid,
                thread,
                flags,
            );
            // A process id that does not match the thread makes the call fail.
            // Thread-only still limits delivery to that Explorer window.
            if hook.0.is_null() && pid != 0 {
                hook = SetWinEventHook(
                    EVENT_OBJECT_SELECTION,
                    EVENT_OBJECT_SELECTIONWITHIN,
                    HMODULE(std::ptr::null_mut()),
                    Some(selection_event),
                    0,
                    thread,
                    flags,
                );
            }
            if hook.0.is_null() {
                SELECTION_HOOK_FAILED.store(thread, Ordering::Release);
                debug_log("Spacepeek: selection hook was not installed\n");
                return;
            }
            SELECTION_HOOK.store(hook.0 as isize, Ordering::Release);
            SELECTION_HOOK_THREAD.store(thread, Ordering::Release);
        }
    }

    fn remove_selection_hook() {
        SELECTION_HOOK_THREAD.store(0, Ordering::Release);
        SELECTION_HOOK_FAILED.store(0, Ordering::Release);
        let bits = SELECTION_HOOK.swap(0, Ordering::AcqRel);
        if bits == 0 {
            return;
        }
        unsafe {
            let _ = UnhookWinEvent(HWINEVENTHOOK(bits as *mut _));
        }
    }

    unsafe extern "system" fn selection_event(
        _hook: HWINEVENTHOOK,
        event: u32,
        hwnd: HWND,
        _id_object: i32,
        _id_child: i32,
        _thread: u32,
        _time: u32,
    ) {
        if should_reload_after_shell_event(!current_phase().is_hidden(), event, classify_hwnd(hwnd))
        {
            let _ = post_app(WM_SPACEPEEK_NAV);
        }
    }

    unsafe extern "system" fn foreground_event(
        _hook: HWINEVENTHOOK,
        event: u32,
        hwnd: HWND,
        _id_object: i32,
        _id_child: i32,
        _thread: u32,
        _time: u32,
    ) {
        if event != EVENT_SYSTEM_FOREGROUND || hwnd.0.is_null() {
            return;
        }
        let root = GetAncestor(hwnd, GA_ROOT);
        let hwnd = if root.0.is_null() { hwnd } else { root };
        let _ = post_app_param(WM_SPACEPEEK_FOREGROUND, hwnd.0 as usize);
    }

    fn focus_hwnd(foreground: HWND) -> HWND {
        if foreground.0.is_null() {
            return HWND::default();
        }
        unsafe {
            let thread = GetWindowThreadProcessId(foreground, None);
            let mut info = GUITHREADINFO {
                cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
                ..GUITHREADINFO::default()
            };
            if GetGUIThreadInfo(thread, &mut info).is_ok() && !info.hwndFocus.0.is_null() {
                return info.hwndFocus;
            }
            let focus = GetFocus();
            if !focus.0.is_null() {
                return focus;
            }
            foreground
        }
    }

    fn class_eq(hwnd: HWND, expected: &str) -> bool {
        if hwnd.0.is_null() {
            return false;
        }
        let mut buf = [0u16; 64];
        let n = unsafe { GetClassNameW(hwnd, &mut buf) };
        if n <= 0 {
            return false;
        }
        expected
            .encode_utf16()
            .eq(buf[..n as usize].iter().copied())
    }

    fn class_name_ascii(hwnd: HWND, buf: &mut [u8]) -> Option<&str> {
        if hwnd.0.is_null() || buf.is_empty() {
            return None;
        }
        let mut wide = [0u16; 64];
        let n = unsafe { GetClassNameW(hwnd, &mut wide) };
        copy_ascii_window_text(&wide, n, buf)
    }

    fn window_title_ascii(hwnd: HWND, buf: &mut [u8]) -> Option<&str> {
        if hwnd.0.is_null() || buf.is_empty() {
            return None;
        }
        let mut wide = [0u16; 64];
        let n = unsafe { GetWindowTextW(hwnd, &mut wide) };
        copy_ascii_window_text(&wide, n, buf)
    }

    fn copy_ascii_window_text<'a>(wide: &[u16], n: i32, buf: &'a mut [u8]) -> Option<&'a str> {
        if n <= 0 {
            return None;
        }
        let n = n as usize;
        if n > wide.len() || n > buf.len() {
            return None;
        }
        for (i, unit) in wide[..n].iter().enumerate() {
            if *unit == 0 || *unit > 127 {
                return None;
            }
            buf[i] = *unit as u8;
        }
        std::str::from_utf8(&buf[..n]).ok()
    }

    unsafe extern "system" fn wndproc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if APP.load(Ordering::Acquire).is_null() {
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        }
        let (msg_hwnd, preview_hwnd) = with_app(|app| (app.msg_hwnd, app.preview_hwnd));
        if hwnd == msg_hwnd && !msg_hwnd.0.is_null() {
            return message_proc(hwnd, msg, wparam, lparam);
        }
        if hwnd == preview_hwnd && !preview_hwnd.0.is_null() {
            return preview_proc(hwnd, msg, wparam, lparam);
        }
        DefWindowProcW(hwnd, msg, wparam, lparam)
    }

    fn message_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        let taskbar = TASKBAR_CREATED.load(Ordering::Acquire);
        if taskbar != 0 && msg == taskbar {
            // Replace the icon only. The first-run balloon is not shown again.
            add_tray_icon(hwnd);
            return LRESULT(0);
        }
        match msg {
            WM_SPACEPEEK_SPACE => {
                on_space();
                LRESULT(0)
            }
            WM_SPACEPEEK_ESC => {
                dispatch(Event::EscPressed);
                LRESULT(0)
            }
            WM_SPACEPEEK_LOADED => {
                on_loaded(lparam);
                LRESULT(0)
            }
            WM_SPACEPEEK_NAV => {
                on_nav_request();
                LRESULT(0)
            }
            WM_SPACEPEEK_SCROLL => {
                if let Some(op) = ScrollOp::from_code(wparam.0 as u8) {
                    scroll_preview(op);
                }
                LRESULT(0)
            }
            WM_SPACEPEEK_WHEEL => {
                on_preview_wheel(wparam.0 as u32 as i32, unpack_screen_point(lparam.0 as i64));
                LRESULT(0)
            }
            WM_SPACEPEEK_ZOOM => {
                if let Some(op) = ZoomOp::from_code(wparam.0 as u8) {
                    zoom_from_key(op);
                }
                LRESULT(0)
            }
            WM_SPACEPEEK_ICON => {
                on_icon_loaded(lparam);
                LRESULT(0)
            }
            WM_SPACEPEEK_PDF => {
                on_pdf(lparam);
                LRESULT(0)
            }
            WM_SPACEPEEK_SVG_ZOOM => {
                on_svg_zoom(lparam);
                LRESULT(0)
            }
            WM_SPACEPEEK_FOREGROUND => {
                on_foreground_hwnd(HWND(wparam.0 as *mut _));
                LRESULT(0)
            }
            WM_TIMER => {
                match wparam.0 {
                    NAV_TIMER_ID => on_nav_timer(),
                    WATCH_TIMER_ID => on_watch_timer(),
                    SVG_ZOOM_TIMER_ID => on_svg_zoom_timer(),
                    _ => {}
                }
                LRESULT(0)
            }
            WM_SPACEPEEK_TRAY => {
                on_tray_message(hwnd, wparam, lparam);
                LRESULT(0)
            }
            WM_CLOSE => {
                begin_shutdown(hwnd);
                LRESULT(0)
            }
            WM_DESTROY => {
                remove_tray_icon(hwnd);
                MAIN_HWND.store(0, Ordering::Release);
                unsafe { PostQuitMessage(0) };
                LRESULT(0)
            }
            _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
        }
    }

    fn preview_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        match msg {
            // Header drag and edge resize. The × button stays client so the
            // click is ours; returning HTCAPTION there would start a drag.
            // MA_NOACTIVATE and WS_EX_NOACTIVATE keep Explorer in front. A
            // caption drag that still activates is handed back on WM_EXITSIZEMOVE.
            WM_NCHITTEST => LRESULT(zone_to_hit(hit_at_screen(hwnd, lparam)) as isize),
            WM_GETMINMAXINFO => {
                apply_min_track(hwnd, lparam);
                LRESULT(0)
            }
            // Capture the pre-drag rect. A header move never reaches `WM_SIZING`,
            // so the monitor query waits until a border drag actually starts.
            WM_ENTERSIZEMOVE => {
                note_size_anchor(hwnd);
                // Header moves and border drags both land here. Hold a sharp
                // bitmap until the loop ends so the drag does not swap pixels.
                note_svg_size_drag_started();
                LRESULT(0)
            }
            // Mirror the dragged edge around the captured centre and write the
            // rect back. No decode, no parse, no allocation: image fit is the
            // existing `WM_SIZE` path (`reconcile_image_view`).
            WM_SIZING => {
                if center_size_during_drag(hwnd, wparam, lparam) {
                    LRESULT(1)
                } else {
                    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
                }
            }
            WM_EXITSIZEMOVE => {
                clear_size_drag();
                remember_window_size(hwnd);
                // After `size_drag` is cleared, so a swap is not blocked by it.
                note_svg_size_drag_ended();
                let explorer = with_app(|app| app.explorer_hwnd);
                restore_explorer_focus(explorer);
                LRESULT(0)
            }
            WM_LBUTTONUP => {
                // End a pan before the close check. Releasing on × still closes.
                // A press that started on × never started a pan.
                end_image_pan();
                if hit_at_client(hwnd, lparam) == HitZone::Close {
                    dispatch(Event::EscPressed);
                }
                LRESULT(0)
            }
            // The × is client area (`HTCLIENT`). The rest of the header is
            // `HTCAPTION`, so leaving the button is either another client move
            // or a non-client move. `TME_LEAVE` covers the window edge.
            WM_MOUSEMOVE => {
                let (x, y) = client_point_in_window(hwnd, lparam);
                update_close_hover(hwnd, pointer_over_close(window_layout(hwnd), x, y));
                track_client_leave(hwnd);
                drag_image_pan(hwnd, lparam);
                LRESULT(0)
            }
            // Left-drag versus window chrome:
            // - Header is `HTCAPTION`, so it never arrives here. It drags the window.
            // - Close (`HitZone::Close`): do not pan. Button-up still closes.
            // - Body, zoomed past fit: capture and pan the image.
            // - Body, at fit (or not an image): do nothing. No window move, no pan.
            // A double-click that does not move still opens the file. A pan that
            // moved is a drag: the following double-click does not also open.
            // Returning 0 keeps `DefWindowProc` from treating the body press as a drag.
            WM_LBUTTONDOWN => {
                // A fresh press is not the second half of a double-click.
                with_app_mut(|app| app.suppress_dblclk = false);
                if hit_at_client(hwnd, lparam) == HitZone::Client {
                    begin_image_pan(hwnd, lparam);
                }
                LRESULT(0)
            }
            WM_CAPTURECHANGED => {
                // Another grab took the pointer. Drop the gesture. `end_image_pan`
                // clears tracking before `ReleaseCapture`, so this does not run twice.
                // A drag that already moved is not an open if the button-up is lost.
                let tracking = with_app_mut(|app| {
                    let was = app.pan_drag.tracking;
                    if app.pan_drag.moved {
                        app.suppress_dblclk = true;
                    }
                    app.pan_drag = PanDrag::idle();
                    was
                });
                if tracking {
                    let explorer = with_app(|app| app.explorer_hwnd);
                    restore_explorer_focus(explorer);
                    // `end_image_pan` already cleared tracking, so a normal
                    // button-up does not reach this. A stolen capture does.
                    note_svg_pan_ended();
                }
                LRESULT(0)
            }
            WM_NCMOUSEMOVE => {
                let (x, y) = screen_point_in_window(hwnd, lparam);
                update_close_hover(hwnd, pointer_over_close(window_layout(hwnd), x, y));
                LRESULT(0)
            }
            WM_MOUSELEAVE => {
                update_close_hover(hwnd, false);
                LRESULT(0)
            }
            // Body only. The header is non-client, and the × is `HitZone::Close`.
            // A drag that already panned is not an open. A click that did not
            // move still double-clicks through to the file.
            WM_LBUTTONDBLCLK => {
                let suppress = with_app_mut(|app| {
                    let suppress = app.suppress_dblclk;
                    app.suppress_dblclk = false;
                    suppress
                });
                if !suppress
                    && double_click_action(hit_at_client(hwnd, lparam)) == DoubleClickAction::Open
                {
                    open_current_file();
                }
                LRESULT(0)
            }
            // `CS_DBLCLKS` also turns a header double-click into this message.
            // DefWindowProc would maximize. The header does not open the file.
            WM_NCLBUTTONDBLCLK => LRESULT(0),
            WM_SPACEPEEK_OPEN => {
                open_current_file();
                LRESULT(0)
            }
            // Painted in WM_PAINT. Returning 1 skips the class background brush
            // so an icon invalidation does not flash white first.
            WM_ERASEBKGND => LRESULT(1),
            WM_PAINT => {
                paint_preview(hwnd);
                LRESULT(0)
            }
            WM_SIZE => {
                resize_edit(hwnd);
                reconcile_shown_image(hwnd);
                note_svg_view_changed();
                invalidate_preview(hwnd);
                LRESULT(0)
            }
            WM_KEYDOWN if wparam.0 == usize::from(VK_ESCAPE.0) => {
                dispatch(Event::EscPressed);
                LRESULT(0)
            }
            WM_CLOSE => {
                dispatch(Event::EscPressed);
                LRESULT(0)
            }
            WM_DPICHANGED => {
                on_preview_dpi_changed(hwnd, wparam, lparam);
                LRESULT(0)
            }
            // Clicks must not activate the preview. Scrollbar input still arrives.
            WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
            WM_SETFOCUS => {
                let edit = with_app(|app| app.edit_hwnd);
                unsafe {
                    let _ = HideCaret(edit);
                }
                // A header click can still focus us. Put Explorer back so arrow
                // keys keep moving the selection. Skip when Explorer is already
                // in front, and skip while a size loop has capture.
                if unsafe { GetCapture() } == HWND::default() {
                    let explorer = with_app(|app| app.explorer_hwnd);
                    restore_explorer_focus(explorer);
                }
                LRESULT(0)
            }
            WM_DESTROY => {
                with_app_mut(|app| {
                    if app.preview_hwnd == hwnd {
                        app.preview_hwnd = HWND::default();
                        app.edit_hwnd = HWND::default();
                        app.presented = None;
                        app.pdf_image_opening = false;
                        app.close_hovered = false;
                        app.shown_path.clear();
                        app.image_view = reset_for_new_image(app.image_view);
                        app.pan_drag = PanDrag::idle();
                        app.suppress_dblclk = false;
                        app.size_drag = None;
                        app.shell_icon.pixels = None;
                        app.shell_icon.pixels_for = None;
                        app.shell_icon.last_icon_rect = None;
                        app.shell_icon.wanted = None;
                        publish_preview_hwnd(HWND::default());
                        publish_image_visible(None);
                    }
                });
                // The picture is gone. Drop the blend DIB. Keep the small
                // pattern brush for the next transparent preview.
                release_image_blend();
                LRESULT(0)
            }
            _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
        }
    }

    fn on_space() {
        let busy = with_app_mut(|app| {
            if app.space_busy {
                true
            } else {
                app.space_busy = true;
                false
            }
        });
        if busy {
            return;
        }
        let _clear = SpaceBusyGuard;
        let visible = with_app(|app| !matches!(app.state, PreviewState::Hidden));
        if visible {
            dispatch(Event::SpacePressed(PathBuf::new()));
            return;
        }
        let explorer = unsafe { GetForegroundWindow() };
        let surface = shell_surface_of(explorer);
        if surface == ShellSurface::Dialog {
            on_dialog_space(explorer);
            return;
        }
        let desktop_host = if surface == ShellSurface::Desktop {
            find_desktop_host()
        } else {
            HWND::default()
        };
        with_app_mut(|app| {
            app.explorer_hwnd = explorer;
            app.desktop_host_hwnd = desktop_host;
            app.origin_dialog = false;
        });
        let path = nonempty_path(unsafe { selected_path_for(surface, explorer) });
        // The path is read here. Explorer's list has no cross-process count,
        // and this function is unchanged for that case. The desktop count was
        // already read in the hook: zero icons never posts Space. A timeout
        // there still posts, and so does a count of one or more. With no
        // filesystem path, do nothing. Re-injecting the key would re-enter
        // the hook.
        if let Some(path) = path {
            dispatch(Event::SpacePressed(path));
        }
    }

    /// File dialog only. Explorer and the desktop stay in [`on_space`].
    /// A missing path is put back as one Space, tagged so the hook ignores it.
    fn on_dialog_space(dialog: HWND) {
        let focus = focus_hwnd(dialog);
        let path = nonempty_path(unsafe { selected_dialog_path(dialog, focus) });
        if let Some(path) = path {
            with_app_mut(|app| {
                app.explorer_hwnd = dialog;
                app.desktop_host_hwnd = HWND::default();
                app.origin_dialog = true;
            });
            dispatch(Event::SpacePressed(path));
            return;
        }
        if dialog_list_still_focused(dialog) {
            reinject_dialog_space();
        }
    }

    fn dialog_list_still_focused(dialog: HWND) -> bool {
        if dialog.0.is_null() {
            return false;
        }
        let foreground = unsafe { GetForegroundWindow() };
        foreground == dialog && shell_surface_of(foreground) == ShellSurface::Dialog
    }

    fn reinject_dialog_space() {
        let inputs = [
            dialog_space_input(KEYBD_EVENT_FLAGS(0)),
            dialog_space_input(KEYEVENTF_KEYUP),
        ];
        let sent = unsafe { SendInput(&inputs, std::mem::size_of::<INPUT>() as i32) };
        if sent != 2 {
            debug_log("Spacepeek: dialog Space was not put back\n");
        }
    }

    fn dialog_space_input(flags: KEYBD_EVENT_FLAGS) -> INPUT {
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VK_SPACE,
                    wScan: 0,
                    dwFlags: flags,
                    time: 0,
                    dwExtraInfo: SPACE_REINJECT_EXTRA,
                },
            },
        }
    }

    struct SpaceBusyGuard;

    impl Drop for SpaceBusyGuard {
        fn drop(&mut self) {
            with_app_mut(|app| app.space_busy = false);
        }
    }

    fn on_loaded(lparam: LPARAM) {
        let msg = unsafe { Box::from_raw(lparam.0 as *mut LoadMsg) };
        dispatch(Event::LoadFinished(msg.gen, msg.result));
        // The icon is on screen before this. The page render starts only then,
        // and only for a PDF that is still the current placeholder.
        maybe_enqueue_pdf();
    }

    fn on_pdf(lparam: LPARAM) {
        let msg = unsafe { Box::from_raw(lparam.0 as *mut PdfMsg) };
        dispatch(Event::PdfReady(msg.gen, msg.result));
    }

    fn on_svg_zoom(lparam: LPARAM) {
        let msg = unsafe { Box::from_raw(lparam.0 as *mut SvgZoomMsg) };
        let image = match msg.image {
            Some(image) if sharp_bgra_ok(&image) => Some(image),
            Some(image) => {
                drop_svg_bitmap(image);
                None
            }
            None => None,
        };
        finish_svg_zoom_on_ui(msg.seq, msg.file_gen, msg.width, msg.height, image);
    }

    fn on_icon_loaded(lparam: LPARAM) {
        ICON_WORKERS.fetch_sub(1, Ordering::SeqCst);
        let msg = unsafe { Box::from_raw(lparam.0 as *mut IconMsg) };
        let now = unsafe { GetTickCount() };
        let elapsed = tick_elapsed_ms(msg.started_tick, now);
        let hwnd = with_app(|app| app.preview_hwnd);
        let accept = with_app_mut(|app| {
            if app
                .shell_icon
                .inflight
                .is_some_and(|inf| inf.gen == msg.gen)
            {
                app.shell_icon.inflight = None;
            }
            let live = live_icon_generation(&app.state);
            let size_ok = shell_icon_size_still_wanted(
                msg.gen,
                msg.size_px,
                app.shell_icon
                    .wanted
                    .as_ref()
                    .map(|wanted| (wanted.gen, wanted.size_px)),
            );
            // A DPI change keeps this generation and asks for a new side.
            // Drop the old bitmap. The fetch for the new side still starts below.
            size_ok
                && accept_shell_icon_result(
                    msg.gen,
                    live,
                    &app.cancel,
                    elapsed,
                    SHELL_ICON_TIMEOUT_MS,
                )
        });
        if accept {
            let already_shown =
                with_app_mut(|app| {
                    let identity =
                        app.shell_icon.wanted.clone().filter(|wanted| {
                            wanted.gen == msg.gen && wanted.size_px == msg.size_px
                        });
                    let already_shown =
                        identity.as_ref().is_some_and(|id| {
                            app.shell_icon.pixels.is_some()
                                && app.shell_icon.pixels_for.as_ref().is_some_and(|cur| {
                                    cur.path == id.path && cur.size_px == id.size_px
                                })
                        });
                    if let Some(id) = identity {
                        app.shell_icon.pixels_for = Some(id);
                    }
                    already_shown
                });
            if let Some(pixels) = msg.pixels {
                if !already_shown {
                    with_app_mut(|app| {
                        app.shell_icon.pixels = Some(std::sync::Arc::new(pixels));
                    });
                    invalidate_shell_icon(hwnd);
                }
            }
        }
        maybe_start_icon_worker();
    }

    fn on_nav_request() {
        // Arrow keys, selection WinEvents, and mouse-button releases in the
        // origin Explorer all land here. The delay gives Explorer time to
        // apply the change and collapses a burst into one read.
        if current_phase().is_hidden() {
            return;
        }
        let now = unsafe { GetTickCount() };
        with_app_mut(|app| app.last_nav_tick = Some(now));
        schedule_nav_timer(NAV_RELOAD_DELAY_MS);
    }

    fn on_nav_timer() {
        let now = unsafe { GetTickCount() };
        let remaining =
            with_app(|app| nav_reload_remaining(app.last_nav_tick, now, NAV_RELOAD_DELAY_MS));
        match remaining {
            Some(0) => {
                with_app_mut(|app| app.last_nav_tick = None);
                let hwnd = main_hwnd();
                unsafe {
                    let _ = KillTimer(hwnd, NAV_TIMER_ID);
                }
                reload_selection();
            }
            Some(ms) => schedule_nav_timer(ms.max(1)),
            None => {
                let hwnd = main_hwnd();
                unsafe {
                    let _ = KillTimer(hwnd, NAV_TIMER_ID);
                }
            }
        }
    }

    fn schedule_nav_timer(delay_ms: u32) {
        let hwnd = main_hwnd();
        if hwnd.0.is_null() {
            return;
        }
        let id = unsafe { SetTimer(hwnd, NAV_TIMER_ID, delay_ms, None) };
        if id == 0 {
            debug_log("Spacepeek: navigation timer was not set\n");
        }
    }

    fn reload_selection() {
        if current_phase().is_hidden() {
            return;
        }
        let busy = with_app_mut(|app| {
            if app.nav_busy {
                true
            } else {
                app.nav_busy = true;
                false
            }
        });
        if busy {
            return;
        }
        let _guard = NavBusyGuard;
        let explorer = with_app(|app| app.explorer_hwnd);
        if unsafe { !IsWindow(explorer).as_bool() } {
            dispatch(Event::FocusLost);
            return;
        }
        if !origin_still_foreground(explorer) {
            return;
        }
        // A cleared selection is not a new file. Leave the current preview up.
        let (desktop, dialog) =
            with_app(|app| (!app.desktop_host_hwnd.0.is_null(), app.origin_dialog));
        let path = nonempty_path(unsafe {
            if dialog {
                selected_dialog_path(explorer, focus_hwnd(explorer))
            } else if desktop {
                selected_desktop_path()
            } else {
                selected_explorer_path(explorer)
            }
        });
        if let Some(path) = path {
            dispatch(Event::SelectionChanged(path));
        }
    }

    struct NavBusyGuard;

    impl Drop for NavBusyGuard {
        fn drop(&mut self) {
            with_app_mut(|app| app.nav_busy = false);
        }
    }

    fn on_watch_timer() {
        if current_phase().is_hidden() {
            let hwnd = main_hwnd();
            unsafe {
                let _ = KillTimer(hwnd, WATCH_TIMER_ID);
            }
            return;
        }
        maybe_abandon_timed_out_icon();
        maybe_start_icon_worker();
        if !foreground_allows_preview() {
            dispatch(Event::FocusLost);
        }
    }

    fn on_foreground_hwnd(hwnd: HWND) {
        if current_phase().is_hidden() || foreground_hwnd_allowed(hwnd) {
            return;
        }
        dispatch(Event::FocusLost);
    }

    fn foreground_hwnd_allowed(hwnd: HWND) -> bool {
        let (explorer, preview, message, desktop_host) = with_app(|app| {
            (
                app.explorer_hwnd,
                app.preview_hwnd,
                app.msg_hwnd,
                app.desktop_host_hwnd,
            )
        });
        if hwnd == explorer || hwnd == preview || hwnd == message {
            return true;
        }
        if desktop_host.0.is_null() {
            return false;
        }
        hwnd == desktop_host || desktop_foreground_hwnd(hwnd)
    }

    fn foreground_allows_preview() -> bool {
        let foreground = unsafe { GetForegroundWindow() };
        if foreground.0.is_null() {
            return false;
        }
        let root = unsafe { GetAncestor(foreground, GA_ROOT) };
        let foreground = if root.0.is_null() { foreground } else { root };
        let explorer = with_app(|app| app.explorer_hwnd);
        if unsafe { !IsWindow(explorer).as_bool() } {
            return false;
        }
        foreground_hwnd_allowed(foreground)
    }

    fn dismiss_queued() -> bool {
        let baseline = with_app(|app| app.input_baseline);
        INPUT_GEN.load(Ordering::Acquire) != baseline
    }

    fn origin_ready_to_show() -> bool {
        let explorer = with_app(|app| app.explorer_hwnd);
        let alive = unsafe { IsWindow(explorer).as_bool() };
        gate_show(alive, origin_still_foreground(explorer), false) == ShowGate::Show
    }

    fn origin_still_foreground(explorer: HWND) -> bool {
        let foreground = unsafe { GetForegroundWindow() };
        foreground == explorer || desktop_origin_matches_foreground(foreground)
    }

    fn desktop_origin_matches_foreground(foreground: HWND) -> bool {
        let host = with_app(|app| app.desktop_host_hwnd);
        if host.0.is_null() {
            return false;
        }
        foreground == host || desktop_foreground_hwnd(foreground)
    }

    fn desktop_foreground_hwnd(hwnd: HWND) -> bool {
        class_eq(hwnd, CLASS_PROGMAN) || (class_eq(hwnd, CLASS_WORKERW) && has_def_view(hwnd))
    }

    fn has_def_view(hwnd: HWND) -> bool {
        if hwnd.0.is_null() {
            return false;
        }
        unsafe {
            FindWindowExW(hwnd, None, w!("SHELLDLL_DefView"), None)
                .ok()
                .is_some_and(|child| !child.0.is_null())
        }
    }

    fn find_desktop_host() -> HWND {
        unsafe {
            let progman = FindWindowW(w!("Progman"), None).unwrap_or_default();
            if has_def_view(progman) {
                return progman;
            }
            let mut after = HWND::default();
            loop {
                let worker = match FindWindowExW(HWND::default(), after, w!("WorkerW"), None) {
                    Ok(hwnd) if !hwnd.0.is_null() => hwnd,
                    _ => break,
                };
                if has_def_view(worker) {
                    return worker;
                }
                after = worker;
            }
            progman
        }
    }

    fn dispatch(event: Event) {
        let effects = with_app_mut(|app| {
            let state = std::mem::replace(&mut app.state, PreviewState::Hidden);
            let (next, effects) = step(state, event, &app.cancel);
            app.state = next;
            publish_session(
                &app.state,
                app.explorer_hwnd,
                app.desktop_host_hwnd,
                app.origin_dialog,
            );
            effects
        });
        sync_watch_timer();
        for effect in effects {
            apply(effect);
        }
    }

    fn apply(effect: Effect) {
        match effect {
            Effect::StartLoad { gen, path } => {
                // The new file must not receive a bitmap rendered for the old one.
                cancel_svg_zoom();
                start_load(gen, path);
            }
            Effect::PresentPreview => present_preview(),
            Effect::UpdateContent => update_content(),
            Effect::HideWindow { restore_focus } => hide_preview(restore_focus),
            Effect::CancelLoad => {
                cancel_svg_zoom();
                with_app(|app| {
                    let _ = app.cancel.generate();
                });
            }
        }
    }

    fn start_load(gen: Generation, path: PathBuf) {
        let baseline = INPUT_GEN.load(Ordering::Acquire);
        let (cancel, hwnd, limits) = with_app_mut(|app| {
            app.input_baseline = baseline;
            let dpi = dpi_for_anchor(if !app.preview_hwnd.0.is_null() {
                app.preview_hwnd
            } else {
                app.explorer_hwnd
            });
            let target = svg_target_for_load(app.preview_hwnd, app.sizes, dpi);
            let mut limits = PreviewLimits::default();
            limits.svg.target = target;
            (app.cancel.clone(), app.msg_hwnd, limits)
        });
        if path.as_os_str().is_empty() {
            return;
        }
        let hwnd_bits = hwnd.0 as isize;
        let spawned = std::thread::Builder::new()
            .name("spacepeek-load".to_string())
            .spawn(move || {
                // Folder and `.zip` listings run in this worker, under the
                // same generation and cancel token as text. A newer file or
                // Esc bumps the token; a stale result is not posted.
                let result = load_text_preview(&path, limits, &cancel, gen);
                if cancel.is_cancelled(&gen) {
                    return;
                }
                let result = enrich_shortcut(&path, result);
                if cancel.is_cancelled(&gen) {
                    return;
                }
                let result = enrich_quick_info(&path, result, &cancel, gen);
                if cancel.is_cancelled(&gen) {
                    return;
                }
                post_load(HWND(hwnd_bits as *mut _), gen, result);
            });
        if spawned.is_err() {
            post_load(
                hwnd,
                gen,
                Err(PreviewError::Io(std::io::Error::other(
                    "could not start preview load",
                ))),
            );
        }
    }

    /// Body the first PDF page is fitted into. Captured once, when the job
    /// starts: the live body if the window is up, otherwise the image opening
    /// size. A later resize or zoom does not render again.
    fn pdf_target_for_load(preview_hwnd: HWND, sizes: SizeMemory, dpi: u32) -> PdfTarget {
        let target = svg_target_for_load(preview_hwnd, sizes, dpi);
        PdfTarget {
            width: target.width,
            height: target.height,
            dpi: target.dpi,
        }
    }

    /// Start the PDF worker only after the placeholder window is up.
    ///
    /// The thread, `RoInitialize`, and `Windows.Data.Pdf` are created here, on
    /// the first PDF, not at process start and not on the UI thread. A
    /// non-PDF load returns before any of that.
    fn maybe_enqueue_pdf() {
        let Some(job) = with_app(pdf_request_if_placeholder) else {
            return;
        };
        let gen = job.gen;
        if !send_pdf_job(job) {
            dispatch(Event::PdfReady(
                gen,
                Err(PreviewError::pdf(PdfError::Unavailable)),
            ));
        }
    }

    fn pdf_request_if_placeholder(app: &App) -> Option<PdfRequest> {
        let PreviewState::Failed { gen, path, error } = &app.state else {
            return None;
        };
        if !error.is_pdf_placeholder() || app.preview_hwnd.0.is_null() {
            return None;
        }
        let dpi = dpi_for_anchor(app.preview_hwnd);
        Some(PdfRequest {
            gen: *gen,
            path: path.clone(),
            target: pdf_target_for_load(app.preview_hwnd, app.sizes, dpi),
            limits: PreviewLimits::default().pdf,
            cancel: app.cancel.clone(),
            hwnd: app.msg_hwnd.0 as isize,
        })
    }

    fn send_pdf_job(job: PdfRequest) -> bool {
        static SLOT: OnceLock<PdfSlot> = OnceLock::new();
        let slot = SLOT.get_or_init(spawn_pdf_worker);
        match slot {
            PdfSlot::Ready(tx) => tx.send(job).is_ok(),
            PdfSlot::Failed => false,
        }
    }

    fn spawn_pdf_worker() -> PdfSlot {
        let (tx, rx) = mpsc::channel();
        match std::thread::Builder::new()
            .name("spacepeek-pdf".to_string())
            .spawn(move || pdf_thread(rx))
        {
            Ok(_) => PdfSlot::Ready(tx),
            Err(_) => PdfSlot::Failed,
        }
    }

    enum PdfSlot {
        Ready(mpsc::Sender<PdfRequest>),
        Failed,
    }

    /// Own MTA for `Windows.Data.Pdf`. The UI thread stays an STA.
    fn pdf_thread(rx: mpsc::Receiver<PdfRequest>) {
        // SAFETY: this thread has not called `CoInitializeEx` or `RoInitialize`.
        // `RO_INIT_MULTITHREADED` is the apartment the PDF engine was measured
        // with. It is not the UI STA, and it is not process-wide.
        let ready = unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.is_ok();
        while let Ok(first) = rx.recv() {
            let job = drain_pdf(first, &rx);
            if job.cancel.is_cancelled(&job.gen) {
                continue;
            }
            if !ready {
                post_pdf(
                    HWND(job.hwnd as *mut _),
                    job.gen,
                    Err(PreviewError::pdf(PdfError::Unavailable)),
                );
                continue;
            }
            let rendered =
                render_pdf_page(&job.path, job.target, &job.limits, &job.cancel, job.gen);
            if job.cancel.is_cancelled(&job.gen) {
                continue;
            }
            let result = match rendered {
                Ok(page) => Ok(preview_from_page(page.total_bytes, page.image, page.pages)),
                Err(PdfError::Cancelled) => continue,
                Err(err) => Err(preview_error_from_pdf(err)),
            };
            post_pdf(HWND(job.hwnd as *mut _), job.gen, result);
        }
    }

    fn drain_pdf(mut job: PdfRequest, rx: &mpsc::Receiver<PdfRequest>) -> PdfRequest {
        while let Ok(newer) = rx.try_recv() {
            job = newer;
        }
        job
    }

    fn post_pdf(hwnd: HWND, gen: Generation, result: std::result::Result<Preview, PreviewError>) {
        if hwnd.0.is_null() {
            return;
        }
        let raw = Box::into_raw(Box::new(PdfMsg { gen, result }));
        let posted =
            unsafe { PostMessageW(hwnd, WM_SPACEPEEK_PDF, WPARAM(0), LPARAM(raw as isize)) };
        if posted.is_err() {
            drop(unsafe { Box::from_raw(raw) });
        }
    }

    /// Re-render the current SVG at `width`×`height` on `spacepeek-svgzoom`.
    ///
    /// The thread is created on the first request, not at process start and
    /// not for a text, raster, Markdown, PDF, or HTML preview. A failed send
    /// clears this sequence so a later zoom can try again. The bitmap on
    /// screen stays as it is.
    fn enqueue_svg_zoom(seq: u64, file_gen: u64, width: u32, height: u32) {
        let Some(job) = svg_zoom_job(seq, file_gen, width, height) else {
            finish_svg_zoom_on_ui(seq, file_gen, width, height, None);
            return;
        };
        // Publish the sequence before the send. A worker that wakes first
        // must see this value, not the previous one.
        SVG_ZOOM_WANTED.store(seq, Ordering::Release);
        if !send_svg_zoom(job) {
            let _ = SVG_ZOOM_WANTED.compare_exchange(seq, 0, Ordering::AcqRel, Ordering::Acquire);
            finish_svg_zoom_on_ui(seq, file_gen, width, height, None);
        }
    }

    fn svg_zoom_job(seq: u64, file_gen: u64, width: u32, height: u32) -> Option<SvgZoomJob> {
        if width == 0 || height == 0 {
            return None;
        }
        let pixels = u64::from(width).saturating_mul(u64::from(height));
        if pixels > svg_sharp_max_pixels() {
            return None;
        }
        // Pan and border-drag are not checked here. The session only asks
        // while idle, and a bitmap that finishes during a later gesture is
        // held until that gesture ends. Refusing the job would report a
        // failed raster and the same target would not be requested again.
        with_app(|app| {
            let PreviewState::Showing { gen, path, .. } = &app.state else {
                return None;
            };
            if gen.value != file_gen || path.as_os_str().is_empty() {
                return None;
            }
            let Presented::Image { image, .. } = app.presented.as_ref()? else {
                return None;
            };
            if image.format != ImageFormat::Svg {
                return None;
            }
            Some(SvgZoomJob {
                seq,
                file_gen: *gen,
                path: path.clone(),
                width,
                height,
                dpi: dpi_for_anchor(app.preview_hwnd),
                cancel: app.cancel.clone(),
                hwnd: app.msg_hwnd.0 as isize,
            })
        })
    }

    fn send_svg_zoom(job: SvgZoomJob) -> bool {
        static SLOT: OnceLock<SvgZoomSlot> = OnceLock::new();
        let slot = SLOT.get_or_init(spawn_svg_zoom_worker);
        match slot {
            SvgZoomSlot::Ready(tx) => tx.send(job).is_ok(),
            SvgZoomSlot::Failed => false,
        }
    }

    fn spawn_svg_zoom_worker() -> SvgZoomSlot {
        let (tx, rx) = mpsc::channel();
        match std::thread::Builder::new()
            .name("spacepeek-svgzoom".to_string())
            .spawn(move || svg_zoom_thread(rx))
        {
            Ok(_) => SvgZoomSlot::Ready(tx),
            Err(_) => SvgZoomSlot::Failed,
        }
    }

    enum SvgZoomSlot {
        Ready(mpsc::Sender<SvgZoomJob>),
        Failed,
    }

    /// Latest-wins. One render that has already entered resvg runs to the
    /// end, then its pixels are dropped when [`SVG_ZOOM_WANTED`] moved on.
    fn svg_zoom_thread(rx: mpsc::Receiver<SvgZoomJob>) {
        while let Ok(first) = rx.recv() {
            let job = drain_svg_zoom(first, &rx);
            if svg_zoom_job_stale(&job) {
                continue;
            }
            let image = raster_svg_zoom(&job);
            if svg_zoom_job_stale(&job) {
                continue;
            }
            post_svg_zoom(&job, image);
        }
    }

    fn drain_svg_zoom(mut job: SvgZoomJob, rx: &mpsc::Receiver<SvgZoomJob>) -> SvgZoomJob {
        while let Ok(newer) = rx.try_recv() {
            job = newer;
        }
        job
    }

    fn svg_zoom_job_stale(job: &SvgZoomJob) -> bool {
        SVG_ZOOM_WANTED.load(Ordering::Acquire) != job.seq || job.cancel.is_cancelled(&job.file_gen)
    }

    /// Re-read the file and rasterise at the requested size. `None` keeps the
    /// bitmap already on screen. Fonts come from the process-wide cache
    /// inside [`render_svg_at_size`]; this thread does not load them again.
    fn raster_svg_zoom(job: &SvgZoomJob) -> Option<DecodedImage> {
        let len = std::fs::metadata(&job.path).ok()?.len();
        if len == 0 || len > SVG_MAX_FILE_BYTES {
            return None;
        }
        if svg_zoom_job_stale(job) {
            return None;
        }
        let bytes = std::fs::read(&job.path).ok()?;
        if bytes.len() as u64 > SVG_MAX_FILE_BYTES || svg_zoom_job_stale(job) {
            return None;
        }
        let mut limits = SvgLimits::default();
        // Same DPI the original parse used, so a physical unit (`in`, `mm`)
        // stays the size the view already shows. The pixmap itself is `width`
        // by `height`; `source_*` on the result is discarded by the UI.
        limits.target.dpi = effective_dpi(job.dpi);
        match render_svg_at_size(
            &bytes,
            false,
            &limits,
            job.width,
            job.height,
            &job.cancel,
            job.file_gen,
        ) {
            Ok(image) if sharp_bgra_ok(&image) => Some(image),
            Ok(image) => {
                drop(image);
                None
            }
            Err(_) => None,
        }
    }

    fn post_svg_zoom(job: &SvgZoomJob, image: Option<DecodedImage>) {
        let hwnd = HWND(job.hwnd as *mut _);
        if hwnd.0.is_null() {
            return;
        }
        let raw = Box::into_raw(Box::new(SvgZoomMsg {
            seq: job.seq,
            file_gen: job.file_gen.value,
            width: job.width,
            height: job.height,
            image,
        }));
        let posted =
            unsafe { PostMessageW(hwnd, WM_SPACEPEEK_SVG_ZOOM, WPARAM(0), LPARAM(raw as isize)) };
        if posted.is_err() {
            drop(unsafe { Box::from_raw(raw) });
        }
    }

    fn sharp_bgra_ok(image: &DecodedImage) -> bool {
        if image.format != ImageFormat::Svg || image.width == 0 || image.height == 0 {
            return false;
        }
        let Some(bytes) = u64::from(image.width)
            .checked_mul(u64::from(image.height))
            .and_then(|pixels| pixels.checked_mul(4))
        else {
            return false;
        };
        usize::try_from(bytes).ok() == Some(image.bgra.len())
    }

    fn finish_svg_zoom_on_ui(
        seq: u64,
        file_gen: u64,
        width: u32,
        height: u32,
        image: Option<DecodedImage>,
    ) {
        let ok = image.is_some();
        let (width, height) = image
            .as_ref()
            .map(|image| (image.width, image.height))
            .unwrap_or((width, height));
        let effects = with_app_mut(|app| {
            app.svg_zoom.handle(SvgZoomEvent::Finished {
                seq,
                file_gen,
                width,
                height,
                ok,
            })
        });
        apply_svg_zoom_effects(effects, image);
    }

    fn apply_svg_zoom_effects(effects: Vec<SvgZoomEffect>, mut incoming: Option<DecodedImage>) {
        for effect in effects {
            match effect {
                SvgZoomEffect::ArmTimer { delay_ms } => schedule_svg_zoom_timer(delay_ms),
                SvgZoomEffect::DisarmTimer => kill_svg_zoom_timer(),
                SvgZoomEffect::StartRender {
                    seq,
                    file_gen,
                    width,
                    height,
                } => enqueue_svg_zoom(seq, file_gen, width, height),
                SvgZoomEffect::SwapBitmap {
                    seq,
                    file_gen,
                    width,
                    height,
                } => {
                    let image = match incoming.take() {
                        Some(image) => {
                            discard_held_svg();
                            Some(image)
                        }
                        None => take_held_svg(seq, file_gen, width, height),
                    };
                    if let Some(image) = image {
                        present_or_postpone_sharp(seq, file_gen, width, height, image);
                    }
                }
                SvgZoomEffect::HoldBitmap {
                    seq,
                    file_gen,
                    width,
                    height,
                } => {
                    if let Some(image) = incoming.take() {
                        hold_sharp_svg(seq, file_gen, width, height, image);
                    }
                }
                SvgZoomEffect::DropBitmap => {
                    if let Some(image) = incoming.take() {
                        drop_svg_bitmap(image);
                    }
                }
                SvgZoomEffect::DiscardHeld => {
                    // Superseded, cancelled, or the file changed. The worker
                    // may still be inside resvg; this is what makes it drop
                    // the bitmap instead of posting. A `StartRender` later in
                    // this same batch publishes the new sequence after.
                    SVG_ZOOM_WANTED.store(0, Ordering::Release);
                    discard_held_svg();
                }
            }
        }
        if let Some(image) = incoming {
            drop_svg_bitmap(image);
        }
    }

    /// Show `image`, or keep it until the pan or border drag ends.
    ///
    /// The session emits [`SvgZoomEffect::SwapBitmap`] only while it believes
    /// the window is idle. A drag flag that landed first must not drop the
    /// pixels: that is the bitmap we will show when the gesture ends.
    fn present_or_postpone_sharp(
        seq: u64,
        file_gen: u64,
        width: u32,
        height: u32,
        image: DecodedImage,
    ) -> bool {
        if image.width != width || image.height != height || !sharp_bgra_ok(&image) {
            drop_svg_bitmap(image);
            return false;
        }
        let (panning, sizing) = with_app(|app| (app.pan_drag.tracking, app.size_drag.is_some()));
        if panning || sizing {
            let accepted = with_app_mut(|app| {
                app.svg_zoom
                    .postpone_swap(seq, file_gen, width, height, panning, sizing)
            });
            if accepted {
                hold_sharp_svg(seq, file_gen, width, height, image);
                return true;
            }
            drop_svg_bitmap(image);
            return false;
        }
        install_sharp_svg(file_gen, width, height, image)
    }

    fn hold_sharp_svg(seq: u64, file_gen: u64, width: u32, height: u32, image: DecodedImage) {
        if image.width != width || image.height != height || !sharp_bgra_ok(&image) {
            drop_svg_bitmap(image);
            return;
        }
        let previous = with_app_mut(|app| {
            app.svg_zoom_held.replace(HeldSharpSvg {
                seq,
                file_gen,
                image,
            })
        });
        if let Some(previous) = previous {
            drop_svg_bitmap(previous.image);
        }
    }

    fn take_held_svg(seq: u64, file_gen: u64, width: u32, height: u32) -> Option<DecodedImage> {
        with_app_mut(|app| {
            let matches = app.svg_zoom_held.as_ref().is_some_and(|held| {
                held.seq == seq
                    && held.file_gen == file_gen
                    && held.image.width == width
                    && held.image.height == height
            });
            if matches {
                app.svg_zoom_held.take().map(|held| held.image)
            } else {
                None
            }
        })
    }

    fn discard_held_svg() {
        if let Some(held) = with_app_mut(|app| app.svg_zoom_held.take()) {
            drop_svg_bitmap(held.image);
        }
    }

    /// Replace the SVG pixels only. `source_*` and [`ImageView`] stay, so the
    /// header and the pan math do not jump. The blend bitmap is released
    /// first: it holds a clone of the previous pixels, and the old buffer is
    /// freed off this thread when it is large.
    fn install_sharp_svg(file_gen: u64, width: u32, height: u32, image: DecodedImage) -> bool {
        if image.width != width || image.height != height || !sharp_bgra_ok(&image) {
            drop_svg_bitmap(image);
            return false;
        }
        let swapped = with_app_mut(|app| {
            let showing = match &app.state {
                PreviewState::Showing { gen, .. } => gen.value,
                _ => return Err(image),
            };
            if showing != file_gen {
                return Err(image);
            }
            let Some(Presented::Image { image: slot, .. }) = app.presented.as_mut() else {
                return Err(image);
            };
            if slot.format != ImageFormat::Svg {
                return Err(image);
            }
            let next = Arc::new(DecodedImage {
                width,
                height,
                source_width: slot.source_width,
                source_height: slot.source_height,
                format: ImageFormat::Svg,
                bgra: image.bgra,
                fully_opaque: image.fully_opaque,
            });
            Ok(std::mem::replace(slot, next))
        });
        match swapped {
            Ok(old) => {
                release_image_blend();
                drop_svg_arc(old);
                let hwnd = with_app(|app| app.preview_hwnd);
                invalidate_preview(hwnd);
                true
            }
            Err(image) => {
                drop_svg_bitmap(image);
                false
            }
        }
    }

    fn drop_svg_bitmap(image: DecodedImage) {
        if image.bgra.len() < SVG_BITMAP_DROP_BYTES {
            return;
        }
        let _ = std::thread::Builder::new()
            .name("spacepeek-svgdrop".to_string())
            .spawn(move || drop(image));
    }

    fn drop_svg_arc(image: Arc<DecodedImage>) {
        if image.bgra.len() < SVG_BITMAP_DROP_BYTES {
            return;
        }
        let _ = std::thread::Builder::new()
            .name("spacepeek-svgdrop".to_string())
            .spawn(move || drop(image));
    }

    fn schedule_svg_zoom_timer(delay_ms: u64) {
        let hwnd = main_hwnd();
        if hwnd.0.is_null() {
            return;
        }
        let delay_ms = u32::try_from(delay_ms).unwrap_or(u32::MAX).max(1);
        let id = unsafe { SetTimer(hwnd, SVG_ZOOM_TIMER_ID, delay_ms, None) };
        if id == 0 {
            debug_log("Spacepeek: svg zoom timer was not set\n");
        }
    }

    fn kill_svg_zoom_timer() {
        let hwnd = main_hwnd();
        if hwnd.0.is_null() {
            return;
        }
        unsafe {
            let _ = KillTimer(hwnd, SVG_ZOOM_TIMER_ID);
        }
    }

    fn on_svg_zoom_timer() {
        // `SetTimer` repeats. Kill first, then arm again only if still waiting.
        kill_svg_zoom_timer();
        let now = unsafe { GetTickCount() };
        let snap = svg_zoom_snap();
        let effects = with_app_mut(|app| app.svg_zoom.handle(SvgZoomEvent::Tick { now, snap }));
        apply_svg_zoom_effects(effects, None);
    }

    /// Esc, hide, or a new file. The in-flight render may finish; its pixels
    /// are dropped because the wanted sequence is cleared here. Showing + Esc
    /// does not bump [`CancelToken`], so this atomic is what makes that stale.
    fn cancel_svg_zoom() {
        SVG_ZOOM_WANTED.store(0, Ordering::Release);
        let effects = with_app_mut(|app| app.svg_zoom.handle(SvgZoomEvent::Cancel));
        apply_svg_zoom_effects(effects, None);
    }

    fn note_svg_view_changed() {
        let now = unsafe { GetTickCount() };
        match svg_zoom_snap() {
            Some(snap) => {
                let effects = with_app_mut(|app| {
                    app.svg_zoom.handle(SvgZoomEvent::ViewChanged { now, snap })
                });
                apply_svg_zoom_effects(effects, None);
            }
            None => {
                let effects = with_app_mut(|app| app.svg_zoom.handle(SvgZoomEvent::Cleared));
                apply_svg_zoom_effects(effects, None);
            }
        }
    }

    fn sync_svg_shown() {
        let now = unsafe { GetTickCount() };
        match svg_zoom_snap() {
            Some(snap) => {
                let effects =
                    with_app_mut(|app| app.svg_zoom.handle(SvgZoomEvent::Shown { now, snap }));
                apply_svg_zoom_effects(effects, None);
            }
            None => {
                let effects = with_app_mut(|app| app.svg_zoom.handle(SvgZoomEvent::Cleared));
                apply_svg_zoom_effects(effects, None);
            }
        }
    }

    fn note_svg_pan_started() {
        let effects = with_app_mut(|app| app.svg_zoom.handle(SvgZoomEvent::PanStarted));
        apply_svg_zoom_effects(effects, None);
    }

    fn note_svg_pan_ended() {
        let now = unsafe { GetTickCount() };
        let snap = svg_zoom_snap();
        let effects = with_app_mut(|app| app.svg_zoom.handle(SvgZoomEvent::PanEnded { now, snap }));
        apply_svg_zoom_effects(effects, None);
    }

    fn note_svg_size_drag_started() {
        let effects = with_app_mut(|app| app.svg_zoom.handle(SvgZoomEvent::SizeDragStarted));
        apply_svg_zoom_effects(effects, None);
    }

    fn note_svg_size_drag_ended() {
        let now = unsafe { GetTickCount() };
        let snap = svg_zoom_snap();
        let effects = with_app_mut(|app| {
            app.svg_zoom
                .handle(SvgZoomEvent::SizeDragEnded { now, snap })
        });
        apply_svg_zoom_effects(effects, None);
    }

    /// `None` unless the window is showing an SVG. Text, raster, PDF, and a
    /// load that has not committed do not request a re-render.
    fn svg_zoom_snap() -> Option<SvgZoomSnap> {
        let hwnd = with_app(|app| app.preview_hwnd);
        let frame = image_frame(hwnd)?;
        with_app(|app| {
            let PreviewState::Showing { gen, .. } = &app.state else {
                return None;
            };
            let Presented::Image { image, .. } = app.presented.as_ref()? else {
                return None;
            };
            if image.format != ImageFormat::Svg {
                return None;
            }
            Some(SvgZoomSnap {
                format: ImageFormat::Svg,
                frame,
                view: app.image_view,
                file_gen: gen.value,
                max_pixels: svg_sharp_max_pixels(),
            })
        })
    }

    /// Fit-resolution target for an SVG load: the current body if the window
    /// is already up, otherwise the remembered outer size minus the header.
    fn svg_target_for_load(preview_hwnd: HWND, sizes: SizeMemory, dpi: u32) -> SvgTarget {
        if !preview_hwnd.0.is_null() {
            if let Some(body) = preview_body_rect(preview_hwnd) {
                let width = u32::try_from(body.width().max(1)).unwrap_or(1);
                let height = u32::try_from(body.height().max(1)).unwrap_or(1);
                return SvgTarget { width, height, dpi };
            }
        }
        svg_target_from_opening(sizes.opening_logical(WindowKind::Image), dpi)
    }

    fn post_load(hwnd: HWND, gen: Generation, result: std::result::Result<Preview, PreviewError>) {
        if hwnd.0.is_null() {
            return;
        }
        let raw = Box::into_raw(Box::new(LoadMsg { gen, result }));
        let posted =
            unsafe { PostMessageW(hwnd, WM_SPACEPEEK_LOADED, WPARAM(0), LPARAM(raw as isize)) };
        if posted.is_err() {
            drop(unsafe { Box::from_raw(raw) });
        }
    }

    /// Fill in a `.lnk` target when the loader classified the file as a shortcut.
    ///
    /// The load thread is not the UI STA, so this initializes COM for itself and
    /// releases it. `IShellLinkW::GetPath` reads the stored path only; `Resolve`
    /// is not called, because that can search and show UI.
    fn enrich_shortcut(
        path: &Path,
        result: std::result::Result<Preview, PreviewError>,
    ) -> std::result::Result<Preview, PreviewError> {
        match result {
            Err(PreviewError::Shortcut { .. }) => Err(PreviewError::Shortcut {
                target: read_shortcut_target(path),
            }),
            other => other,
        }
    }

    /// Type, size, and modified time for "not supported" and "not text".
    ///
    /// Runs on the load thread. `metadata` and `SHGetFileInfoW` with
    /// `SHGFI_USEFILEATTRIBUTES` do not read file contents. A cancel that lands
    /// during the lookup drops the result instead of posting it.
    fn enrich_quick_info(
        path: &Path,
        result: std::result::Result<Preview, PreviewError>,
        cancel: &CancelToken,
        gen: Generation,
    ) -> std::result::Result<Preview, PreviewError> {
        let Err(err) = result else {
            return result;
        };
        if !err.wants_quick_info() {
            return Err(err);
        }
        if cancel.is_cancelled(&gen) {
            return Err(PreviewError::Cancelled);
        }
        let info = gather_quick_info(path, cancel, gen);
        if cancel.is_cancelled(&gen) {
            return Err(PreviewError::Cancelled);
        }
        Err(err.with_quick_info(info))
    }

    fn gather_quick_info(path: &Path, cancel: &CancelToken, gen: Generation) -> QuickInfo {
        let mut info = QuickInfo {
            type_name: path
                .extension()
                .and_then(|ext| ext.to_str())
                .and_then(fallback_type_name),
            ..QuickInfo::default()
        };
        if cancel.is_cancelled(&gen) {
            return info;
        }
        if let Ok(meta) = std::fs::metadata(path) {
            info.size_bytes = Some(meta.len());
            if let Ok(modified) = meta.modified() {
                info.modified = format_local_modified(modified);
            }
        }
        if cancel.is_cancelled(&gen) {
            return info;
        }
        if let Some(name) = shell_type_name(path) {
            info.type_name = Some(name);
        }
        info
    }

    /// Windows type name from the extension. `SHGFI_USEFILEATTRIBUTES` keeps the
    /// shell from opening the file or running a shell extension against it.
    fn shell_type_name(path: &Path) -> Option<String> {
        let wide = wide_path(path);
        let mut info = SHFILEINFOW::default();
        let flags = SHGFI_TYPENAME | SHGFI_USEFILEATTRIBUTES;
        let got = unsafe {
            SHGetFileInfoW(
                PCWSTR(wide.as_ptr()),
                FILE_ATTRIBUTE_NORMAL,
                Some(&mut info),
                std::mem::size_of::<SHFILEINFOW>() as u32,
                flags,
            )
        };
        if got == 0 {
            return None;
        }
        wide_to_text(&info.szTypeName)
    }

    fn format_local_modified(modified: std::time::SystemTime) -> Option<String> {
        let file_time = system_time_to_filetime(modified)?;
        let mut utc = SYSTEMTIME::default();
        unsafe { FileTimeToSystemTime(&file_time, &mut utc).ok()? };
        let mut local = SYSTEMTIME::default();
        unsafe { SystemTimeToTzSpecificLocalTime(None, &utc, &mut local).ok()? };
        let date = format_locale_date(&local);
        let time = format_locale_time(&local);
        match (date, time) {
            (Some(date), Some(time)) => Some(format!("{date} {time}")),
            (Some(date), None) => Some(date),
            (None, Some(time)) => Some(time),
            (None, None) => None,
        }
    }

    fn format_locale_date(stamp: &SYSTEMTIME) -> Option<String> {
        let mut buf = [0u16; 128];
        let n = unsafe {
            GetDateFormatEx(
                PCWSTR::null(),
                DATE_LONGDATE,
                Some(stamp),
                PCWSTR::null(),
                Some(&mut buf),
                PCWSTR::null(),
            )
        };
        locale_text(&buf, n)
    }

    fn format_locale_time(stamp: &SYSTEMTIME) -> Option<String> {
        let mut buf = [0u16; 128];
        let n = unsafe {
            GetTimeFormatEx(
                PCWSTR::null(),
                TIME_NOSECONDS,
                Some(stamp),
                PCWSTR::null(),
                Some(&mut buf),
            )
        };
        locale_text(&buf, n)
    }

    fn locale_text(buf: &[u16], written: i32) -> Option<String> {
        let len = usize::try_from(written).ok()?.checked_sub(1)?;
        if len == 0 {
            return None;
        }
        wide_to_text(&buf[..len.min(buf.len())])
    }

    /// 100-nanosecond ticks since 1601-01-01 UTC. `None` before the Unix epoch.
    fn system_time_to_filetime(time: std::time::SystemTime) -> Option<FILETIME> {
        const HUNDRED_NS_TO_UNIX: u128 = 116_444_736_000_000_000;
        let since_unix = time.duration_since(std::time::UNIX_EPOCH).ok()?;
        let ticks = since_unix.as_nanos() / 100 + HUNDRED_NS_TO_UNIX;
        let ticks = u64::try_from(ticks).ok()?;
        Some(FILETIME {
            dwLowDateTime: u32::try_from(ticks & 0xFFFF_FFFF).unwrap_or(0),
            dwHighDateTime: u32::try_from(ticks >> 32).unwrap_or(0),
        })
    }

    fn read_shortcut_target(path: &Path) -> Option<String> {
        let _com = ComInit::enter()?;
        unsafe { shortcut_target(path) }
    }

    struct ComInit;

    impl ComInit {
        fn enter() -> Option<Self> {
            match unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok() } {
                Ok(()) => Some(Self),
                Err(_) => None,
            }
        }
    }

    impl Drop for ComInit {
        fn drop(&mut self) {
            unsafe { CoUninitialize() };
        }
    }

    fn live_icon_generation(state: &PreviewState) -> Option<Generation> {
        match state {
            PreviewState::Failed { gen, error, .. } if should_request_shell_icon(Some(error)) => {
                Some(*gen)
            }
            _ => None,
        }
    }

    fn clear_shell_icon_pixels() {
        with_app_mut(|app| {
            app.shell_icon.pixels = None;
            app.shell_icon.pixels_for = None;
            app.shell_icon.last_icon_rect = None;
            app.shell_icon.wanted = None;
        });
    }

    /// Drop the cached icon unless the next preview is the same file.
    fn keep_or_clear_shell_icon(next_path: Option<&Path>) {
        let keep = with_app(|app| {
            next_path.is_some_and(|next| {
                should_keep_shell_icon_pixels(
                    app.shell_icon
                        .pixels_for
                        .as_ref()
                        .map(|id| id.path.as_path()),
                    next,
                ) && app.shell_icon.pixels.is_some()
            })
        });
        if !keep {
            clear_shell_icon_pixels();
        }
    }

    /// After the window is showing an unsupported/quick-info preview, ask for
    /// that file's shell icon. Text and image paths never reach this.
    fn maybe_request_shell_icon() {
        let request = with_app(|app| match &app.state {
            PreviewState::Failed { gen, path, error }
                if should_request_shell_icon(Some(error)) && !app.preview_hwnd.0.is_null() =>
            {
                Some((*gen, path.clone(), app.preview_hwnd))
            }
            _ => None,
        });
        let Some((gen, path, hwnd)) = request else {
            with_app_mut(|app| app.shell_icon.wanted = None);
            return;
        };
        let size_px = shell_icon_px(dpi_for_anchor(hwnd));
        with_app_mut(|app| {
            app.shell_icon.wanted = Some(ShellIconWanted { gen, path, size_px });
        });
        maybe_start_icon_worker();
    }

    fn maybe_abandon_timed_out_icon() {
        let now = unsafe { GetTickCount() };
        with_app_mut(|app| {
            let Some(inf) = app.shell_icon.inflight else {
                return;
            };
            if icon_inflight_timed_out(
                tick_elapsed_ms(inf.started_tick, now),
                SHELL_ICON_TIMEOUT_MS,
            ) {
                app.shell_icon.given_up = Some(inf.gen);
                app.shell_icon.inflight = None;
            }
        });
    }

    fn maybe_start_icon_worker() {
        maybe_abandon_timed_out_icon();
        let wanted = with_app(|app| {
            let wanted = app.shell_icon.wanted.clone()?;
            let pixels = app.shell_icon.pixels_for.as_ref();
            if !should_fetch_shell_icon(
                Some((wanted.gen, wanted.path.as_path(), wanted.size_px)),
                pixels.map(|id| (id.gen, id.path.as_path(), id.size_px)),
                app.shell_icon.inflight.map(|inf| (inf.gen, inf.size_px)),
                app.shell_icon.given_up,
            ) {
                return None;
            }
            let inflight = app
                .shell_icon
                .inflight
                .map(|inf| inf.gen == wanted.gen && inf.size_px == wanted.size_px);
            let live = ICON_WORKERS.load(Ordering::SeqCst);
            Some((wanted, inflight, live))
        });
        let Some((wanted, inflight, live)) = wanted else {
            return;
        };
        match icon_spawn_decision(inflight, live, SHELL_ICON_WORKER_CAP) {
            IconSpawn::Spawn => spawn_icon_worker(wanted),
            IconSpawn::AlreadyInFlight | IconSpawn::Coalesce | IconSpawn::AtCap => {}
        }
    }

    fn spawn_icon_worker(wanted: ShellIconWanted) {
        let hwnd = with_app(|app| app.msg_hwnd);
        if hwnd.0.is_null() {
            return;
        }
        let started_tick = unsafe { GetTickCount() };
        let cancel = with_app(|app| app.cancel.clone());
        with_app_mut(|app| {
            app.shell_icon.inflight = Some(ShellIconInflight {
                gen: wanted.gen,
                size_px: wanted.size_px,
                started_tick,
            });
        });
        ICON_WORKERS.fetch_add(1, Ordering::SeqCst);
        let hwnd_bits = hwnd.0 as isize;
        let gen = wanted.gen;
        let spawned = std::thread::Builder::new()
            .name("spacepeek-icon".to_string())
            .spawn(move || {
                let pixels = fetch_shell_icon(&wanted.path, wanted.size_px, &cancel, wanted.gen);
                post_icon(
                    HWND(hwnd_bits as *mut _),
                    wanted.gen,
                    started_tick,
                    wanted.size_px,
                    pixels,
                );
            });
        if spawned.is_err() {
            ICON_WORKERS.fetch_sub(1, Ordering::SeqCst);
            with_app_mut(|app| {
                if app.shell_icon.inflight.is_some_and(|inf| inf.gen == gen) {
                    app.shell_icon.inflight = None;
                }
            });
        }
    }

    fn post_icon(
        hwnd: HWND,
        gen: Generation,
        started_tick: u32,
        size_px: i32,
        pixels: Option<ShellIconPixels>,
    ) {
        if hwnd.0.is_null() {
            ICON_WORKERS.fetch_sub(1, Ordering::SeqCst);
            return;
        }
        let raw = Box::into_raw(Box::new(IconMsg {
            gen,
            started_tick,
            size_px,
            pixels,
        }));
        let posted =
            unsafe { PostMessageW(hwnd, WM_SPACEPEEK_ICON, WPARAM(0), LPARAM(raw as isize)) };
        if posted.is_err() {
            drop(unsafe { Box::from_raw(raw) });
            ICON_WORKERS.fetch_sub(1, Ordering::SeqCst);
        }
    }

    /// COM STA on this worker only. The HBITMAP never leaves the thread.
    fn fetch_shell_icon(
        path: &Path,
        size_px: i32,
        cancel: &CancelToken,
        gen: Generation,
    ) -> Option<ShellIconPixels> {
        if size_px <= 0 || cancel.is_cancelled(&gen) {
            return None;
        }
        let _com = ComInit::enter()?;
        if cancel.is_cancelled(&gen) {
            return None;
        }
        let (color, mask) = shell_icon_bitmap(path, size_px)?;
        if cancel.is_cancelled(&gen) {
            drop_icon_bitmaps(color, mask);
            return None;
        }
        hbitmap_to_pixels(color, mask)
    }

    /// Colour bitmap, plus the AND mask when this came from an `HICON`.
    /// The caller destroys both handles.
    fn shell_icon_bitmap(path: &Path, size_px: i32) -> Option<(HBITMAP, Option<HBITMAP>)> {
        if let Some(color) = shell_icon_from_item_factory(path, size_px) {
            return Some((color, None));
        }
        shell_icon_from_image_list(path, size_px)
    }

    fn shell_icon_from_item_factory(path: &Path, size_px: i32) -> Option<HBITMAP> {
        let wide = wide_path(path);
        let factory: IShellItemImageFactory =
            unsafe { SHCreateItemFromParsingName(PCWSTR(wide.as_ptr()), None).ok()? };
        let size = SIZE {
            cx: size_px,
            cy: size_px,
        };
        let flags = SIIGBF_ICONONLY | SIIGBF_BIGGERSIZEOK;
        let hbmp = unsafe { factory.GetImage(size, flags).ok()? };
        if hbmp.is_invalid() {
            None
        } else {
            Some(hbmp)
        }
    }

    fn shell_icon_from_image_list(path: &Path, size_px: i32) -> Option<(HBITMAP, Option<HBITMAP>)> {
        let wide = wide_path(path);
        let mut info = SHFILEINFOW::default();
        let got = unsafe {
            SHGetFileInfoW(
                PCWSTR(wide.as_ptr()),
                FILE_ATTRIBUTE_NORMAL,
                Some(&mut info),
                std::mem::size_of::<SHFILEINFOW>() as u32,
                SHGFI_SYSICONINDEX,
            )
        };
        if got == 0 {
            return None;
        }
        let list: IImageList = unsafe { SHGetImageList(shell_image_list_id(size_px)).ok()? };
        let flags = ILD_IMAGE.0 | ILD_TRANSPARENT.0 | ILD_PRESERVEALPHA.0;
        let icon = unsafe { list.GetIcon(info.iIcon, flags).ok()? };
        hicon_to_hbitmap(icon)
    }

    /// Both bitmaps belong to the caller. The icon is destroyed here.
    fn hicon_to_hbitmap(icon: HICON) -> Option<(HBITMAP, Option<HBITMAP>)> {
        if icon.is_invalid() {
            return None;
        }
        let mut info = ICONINFO::default();
        let got = unsafe { GetIconInfo(icon, &mut info) };
        unsafe {
            let _ = DestroyIcon(icon);
        }
        if got.is_err() {
            return None;
        }
        if info.hbmColor.is_invalid() {
            drop_hbitmap(info.hbmMask);
            return None;
        }
        let mask = if info.hbmMask.is_invalid() {
            None
        } else {
            Some(info.hbmMask)
        };
        Some((info.hbmColor, mask))
    }

    /// `mask` is the icon AND mask from `GetIconInfo`, when this bitmap came
    /// from an `HICON`. Both handles are destroyed here, exactly once.
    fn hbitmap_to_pixels(color: HBITMAP, mask: Option<HBITMAP>) -> Option<ShellIconPixels> {
        let pixels = convert_icon_bitmaps(color, mask);
        drop_icon_bitmaps(color, mask);
        pixels
    }

    fn convert_icon_bitmaps(color: HBITMAP, mask: Option<HBITMAP>) -> Option<ShellIconPixels> {
        let (width, height) = bitmap_size(color)?;
        if !shell_icon_pixel_size_ok(width, height) {
            return None;
        }
        let hdc = unsafe { CreateCompatibleDC(HDC::default()) };
        if hdc.is_invalid() {
            return None;
        }
        let color_bits = read_bgra_dib(hdc, color, width, height);
        let mask_bits = mask.and_then(|mask| read_and_mask(hdc, mask, width, height));
        unsafe {
            let _ = DeleteDC(hdc);
        }
        let color_bits = color_bits?;
        ShellIconPixels::from_bgra_and_mask(width, height, color_bits, mask_bits.as_deref())
    }

    fn bitmap_size(hbmp: HBITMAP) -> Option<(i32, i32)> {
        if hbmp.is_invalid() {
            return None;
        }
        let mut bmp = BITMAP::default();
        let got = unsafe {
            GetObjectW(
                HGDIOBJ(hbmp.0),
                std::mem::size_of::<BITMAP>() as i32,
                Some(std::ptr::from_mut(&mut bmp).cast()),
            )
        };
        if got == 0 || bmp.bmWidth <= 0 || bmp.bmHeight == 0 {
            return None;
        }
        Some((bmp.bmWidth, bmp.bmHeight.saturating_abs()))
    }

    fn read_bgra_dib(hdc: HDC, hbmp: HBITMAP, width: i32, height: i32) -> Option<Vec<u8>> {
        let mut bmi = BITMAPINFO::default();
        bmi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        bmi.bmiHeader.biWidth = width;
        bmi.bmiHeader.biHeight = height.saturating_neg();
        bmi.bmiHeader.biPlanes = 1;
        bmi.bmiHeader.biBitCount = 32;
        bmi.bmiHeader.biCompression = BI_RGB.0;
        let nbytes = (width as usize)
            .saturating_mul(height as usize)
            .saturating_mul(4);
        let mut bits = vec![0u8; nbytes];
        let copied = unsafe {
            GetDIBits(
                hdc,
                hbmp,
                0,
                height as u32,
                Some(bits.as_mut_ptr().cast()),
                &mut bmi,
                DIB_RGB_COLORS,
            )
        };
        if copied == 0 {
            None
        } else {
            Some(bits)
        }
    }

    /// 1-bit top-down AND mask. Bit 0 is black (opaque) and bit 1 is white
    /// (transparent), which is how an icon mask is stored.
    fn read_and_mask(hdc: HDC, mask: HBITMAP, width: i32, height: i32) -> Option<Vec<u8>> {
        let (mask_w, mask_h) = bitmap_size(mask)?;
        if mask_w != width || mask_h != height {
            return None;
        }
        let stride = icon_mask_stride(width)?;
        let rows = usize::try_from(height).ok()?;
        let nbytes = stride.checked_mul(rows)?;
        let mut bits = vec![0u8; nbytes];
        let mut info = MaskBitmapInfo {
            header: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: height.saturating_neg(),
                biPlanes: 1,
                biBitCount: 1,
                biCompression: BI_RGB.0,
                biClrUsed: 2,
                ..BITMAPINFOHEADER::default()
            },
            colors: [
                RGBQUAD {
                    rgbBlue: 0,
                    rgbGreen: 0,
                    rgbRed: 0,
                    rgbReserved: 0,
                },
                RGBQUAD {
                    rgbBlue: 255,
                    rgbGreen: 255,
                    rgbRed: 255,
                    rgbReserved: 0,
                },
            ],
        };
        let copied = unsafe {
            GetDIBits(
                hdc,
                mask,
                0,
                height as u32,
                Some(bits.as_mut_ptr().cast()),
                std::ptr::from_mut(&mut info).cast(),
                DIB_RGB_COLORS,
            )
        };
        if copied == height {
            Some(bits)
        } else {
            None
        }
    }

    #[repr(C)]
    struct MaskBitmapInfo {
        header: BITMAPINFOHEADER,
        colors: [RGBQUAD; 2],
    }

    fn drop_icon_bitmaps(color: HBITMAP, mask: Option<HBITMAP>) {
        drop_hbitmap(color);
        if let Some(mask) = mask {
            drop_hbitmap(mask);
        }
    }

    fn drop_hbitmap(hbmp: HBITMAP) {
        if hbmp.is_invalid() {
            return;
        }
        unsafe {
            let _ = DeleteObject(hbmp);
        }
    }

    fn invalidate_shell_icon(hwnd: HWND) {
        if hwnd.0.is_null() {
            return;
        }
        let rect = with_app(|app| app.shell_icon.last_icon_rect);
        if let Some(rect) = rect {
            let area = RECT {
                left: rect.left,
                top: rect.top,
                right: rect.right,
                bottom: rect.bottom,
            };
            unsafe {
                let _ = InvalidateRect(hwnd, Some(&area), false);
            }
        } else {
            invalidate_preview(hwnd);
        }
    }

    unsafe fn shortcut_target(path: &Path) -> Option<String> {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        let file: IPersistFile = link.cast().ok()?;
        let wide = wide_path(path);
        file.Load(PCWSTR(wide.as_ptr()), STGM_READ).ok()?;
        let mut buf = vec![0u16; 32 * 1024];
        let mut data = WIN32_FIND_DATAW::default();
        let flags = u32::try_from(SLGP_RAWPATH.0).unwrap_or(0);
        link.GetPath(&mut buf, std::ptr::from_mut(&mut data), flags)
            .ok()?;
        wide_to_text(&buf)
    }

    fn wide_path(path: &Path) -> Vec<u16> {
        path.as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    }

    fn wide_to_text(buf: &[u16]) -> Option<String> {
        let end = buf.iter().position(|unit| *unit == 0).unwrap_or(buf.len());
        let text = String::from_utf16_lossy(&buf[..end]);
        let trimmed = text.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_string())
        }
    }

    fn present_preview() {
        if !is_pending_show() || dismiss_queued() {
            return;
        }
        if !origin_ready_to_show() {
            debug_log("Spacepeek: preview discarded before show\n");
            dispatch(Event::ShowAborted);
            return;
        }
        // Filling the edit can take long enough for Esc or a focus change to
        // land in the queue. Check again before the window becomes visible.
        if !fill_preview_window() {
            dispatch(Event::ShowAborted);
            return;
        }
        if !is_pending_show() || dismiss_queued() {
            return;
        }
        if !origin_ready_to_show() {
            debug_log("Spacepeek: preview discarded before show\n");
            dispatch(Event::ShowAborted);
            return;
        }
        reveal_preview();
        // ShowWindow itself can overlap a key or a focus change. Roll the
        // pixels back. A queued Space or Esc must stay PendingShow: aborting
        // to Hidden would let that Space start a second preview.
        if !is_pending_show() {
            return;
        }
        if dismiss_queued() {
            hide_preview(false);
            return;
        }
        if !origin_ready_to_show() {
            debug_log("Spacepeek: preview discarded before show\n");
            dispatch(Event::ShowAborted);
            return;
        }
        dispatch(Event::ShowCommitted);
        maybe_request_shell_icon();
    }

    fn update_content() {
        if current_phase() != SessionPhase::Visible {
            return;
        }
        if !foreground_allows_preview() {
            dispatch(Event::FocusLost);
            return;
        }
        if dismiss_queued() {
            return;
        }
        if !fill_preview_window() {
            dispatch(Event::FocusLost);
            return;
        }
        if !foreground_allows_preview() {
            dispatch(Event::FocusLost);
            return;
        }
        reveal_preview();
        maybe_request_shell_icon();
    }

    fn is_pending_show() -> bool {
        with_app(|app| matches!(app.state, PreviewState::PendingShow { .. }))
    }

    /// Create the preview hidden, or replace the text of the existing one.
    /// Does not activate or show the window. Returns false if the window
    /// could not be created. An existing window keeps its pixel size; only a
    /// new window takes the remembered (or default) outer size. Image and
    /// Markdown use that same remembered size. Their default matches text.
    fn fill_preview_window() -> bool {
        let next_path = with_app(|app| match &app.state {
            PreviewState::Showing { path, .. }
            | PreviewState::Failed { path, .. }
            | PreviewState::PendingShow { path, .. } => Some(path.clone()),
            _ => None,
        });
        keep_or_clear_shell_icon(next_path.as_deref());
        let (presented, anchor, instance, existing) = with_app(|app| {
            (
                presented_from(&app.state),
                app.explorer_hwnd,
                app.instance,
                app.preview_hwnd,
            )
        });
        let Some(presented) = presented else {
            return false;
        };
        // The page replaces the shell icon in this window. Drop those pixels
        // so a picture does not keep the icon bitmap. No icon was fetched for
        // a raster or SVG file, so this is a no-op on those paths.
        if matches!(presented, Presented::Image { .. }) {
            clear_shell_icon_pixels();
        }
        let dpi = if existing.0.is_null() {
            dpi_for_preview_anchor(anchor)
        } else {
            dpi_for_anchor(existing)
        };
        let (fonts, stale) = swap_fonts(dpi);
        let _stale = stale;
        let title = presented.header().name.clone();

        if existing.0.is_null() {
            let pdf_image_opening = with_app(|app| pdf_message(&app.state));
            let Some(hwnd) = create_preview_window(anchor, instance, dpi, &presented) else {
                return false;
            };
            // No window was showing. A leftover blend is for a picture that
            // is already gone. The same `Arc` is kept, which does not happen
            // on this path unless that bitmap is the one about to be shown.
            release_stale_image_blend(presented_image(&presented));
            // Publish before the edit is created so parent messages, including
            // a size from the child, hit `preview_proc`. Latch the PDF image
            // opening here: a later IO error reuses this HWND and must not
            // look like a message-sized choice.
            with_app_mut(|app| {
                app.preview_hwnd = hwnd;
                app.edit_hwnd = HWND::default();
                app.presented = Some(paint_presented(&presented));
                app.pdf_image_opening = pdf_image_opening;
                app.image_view = reset_for_new_image(app.image_view);
                app.pan_drag = PanDrag::idle();
                app.suppress_dblclk = false;
                publish_preview_hwnd(hwnd);
                publish_image_visible(app.presented.as_ref());
            });
            if !install_body(hwnd, instance, &presented, fonts.edit) {
                unsafe {
                    let _ = DestroyWindow(hwnd);
                }
                with_app_mut(|app| {
                    if app.preview_hwnd == hwnd {
                        app.preview_hwnd = HWND::default();
                        app.edit_hwnd = HWND::default();
                        app.presented = None;
                        app.pdf_image_opening = false;
                        app.image_view = reset_for_new_image(app.image_view);
                        app.suppress_dblclk = false;
                        publish_preview_hwnd(HWND::default());
                        publish_image_visible(None);
                    }
                });
                cancel_svg_zoom();
                return false;
            }
            set_text(hwnd, &title);
            invalidate_preview(hwnd);
            remember_shown_path();
            // After `presented` and the fit view are installed. `WM_SIZE`
            // during `CreateWindowExW` runs before either exists.
            sync_svg_shown();
            true
        } else {
            if !install_body(existing, instance, &presented, fonts.edit) {
                return false;
            }
            set_text(existing, &title);
            // A new load starts at fit. The previous file's zoom does not carry over.
            end_image_pan();
            // The picture on screen is about to change. Drop the blend copy
            // before the next paint allocates another one. The same `Arc`
            // keeps its copy.
            release_stale_image_blend(presented_image(&presented));
            with_app_mut(|app| {
                app.presented = Some(paint_presented(&presented));
                app.image_view = reset_for_new_image(app.image_view);
                app.suppress_dblclk = false;
                publish_image_visible(app.presented.as_ref());
            });
            publish_preview_hwnd(existing);
            invalidate_preview(existing);
            remember_shown_path();
            sync_svg_shown();
            true
        }
    }

    /// Path of the file whose contents are on screen. A reload that has not
    /// finished still names the previous file.
    fn remember_shown_path() {
        let path = with_app(|app| match &app.state {
            PreviewState::Showing { path, .. }
            | PreviewState::Failed { path, .. }
            | PreviewState::PendingShow { path, .. } => Some(path.clone()),
            _ => None,
        });
        if let Some(path) = path {
            with_app_mut(|app| app.shown_path = path);
        }
    }

    /// Close through the state machine, then open `shown_path` with the shell
    /// default verb. The path is taken first so a triple-click cannot open twice.
    /// A failed open leaves the preview closed and shows no error UI.
    fn open_current_file() {
        let path = with_app_mut(|app| {
            if app.shown_path.as_os_str().is_empty() {
                None
            } else {
                Some(std::mem::take(&mut app.shown_path))
            }
        });
        let Some(path) = path else {
            return;
        };
        dispatch(Event::EscPressed);
        shell_open(&path);
    }

    fn shell_open(path: &Path) {
        let wide = wide_path(path);
        let mut info = SHELLEXECUTEINFOW {
            cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_FLAG_NO_UI,
            lpFile: PCWSTR(wide.as_ptr()),
            nShow: SW_SHOWNORMAL.0,
            ..Default::default()
        };
        let _ = unsafe { ShellExecuteExW(&mut info) };
    }

    fn presented_from(state: &PreviewState) -> Option<Presented> {
        match state {
            PreviewState::Showing { path, preview, .. } => Some(chrome_for_text(path, preview)),
            PreviewState::Failed { path, error, .. } => Some(chrome_for_error(path, error)),
            PreviewState::PendingShow { path, outcome, .. } => match outcome {
                ShowOutcome::Ready(preview) => Some(chrome_for_text(path, preview)),
                ShowOutcome::Failed(error) => Some(chrome_for_error(path, error)),
            },
            _ => None,
        }
    }

    /// Header and message text for painting. The edit control owns file text,
    /// so that copy is not kept a second time.
    fn paint_presented(presented: &Presented) -> Presented {
        match presented {
            Presented::Text { header, .. } => Presented::Text {
                header: header.clone(),
                body: String::new(),
            },
            Presented::Message { header, message } => Presented::Message {
                header: header.clone(),
                message: message.clone(),
            },
            // Step 2 paints the bitmap. Keep it on the presented value so the
            // header and the pixels stay together; the body has no edit control.
            Presented::Image { header, image } => Presented::Image {
                header: header.clone(),
                image: std::sync::Arc::clone(image),
            },
            Presented::Markdown { header, rtf } => Presented::Markdown {
                header: header.clone(),
                rtf: std::sync::Arc::clone(rtf),
            },
        }
    }

    fn presented_image(presented: &Presented) -> Option<&Arc<DecodedImage>> {
        match presented {
            Presented::Image { image, .. } => Some(image),
            _ => None,
        }
    }

    /// True while the current outcome is a PDF message (placeholder or a
    /// PDF failure). An IO open failure is not one: it uses the shared
    /// in-use, missing, or access-denied sentence.
    fn pdf_message(state: &PreviewState) -> bool {
        match state {
            PreviewState::Failed { error, .. } => error.is_pdf(),
            PreviewState::PendingShow {
                outcome: ShowOutcome::Failed(error),
                ..
            } => error.is_pdf(),
            _ => false,
        }
    }

    /// PDF placeholder and PDF failures open at the image size, so the page
    /// can replace the icon without a size jump. A remembered size is already
    /// shared. Other files keep the kind they present.
    fn opening_window_kind(state: &PreviewState, presented: WindowKind) -> WindowKind {
        spacepeek::chrome::remember_compare_kind(presented, pdf_message(state), false)
    }

    fn create_preview_window(
        anchor: HWND,
        instance: HINSTANCE,
        dpi: u32,
        presented: &Presented,
    ) -> Option<HWND> {
        let size = with_app(|app| {
            let kind = opening_window_kind(&app.state, presented.kind());
            app.sizes.opening_physical(kind, dpi)
        });
        let (rect, work) = preview_anchor(anchor);
        let placed = place_preview(rect, work, size.width, size.height);
        let class_name = utf16(PREVIEW_CLASS);
        let title = utf16(&presented.header().name);
        // Match the monitor this window is about to open on. The previous
        // class icon stays valid through `CreateWindowExW`; retarget runs
        // after, once this window can take the new pair.
        refresh_icons(dpi);
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                PCWSTR(class_name.as_ptr()),
                PCWSTR(title.as_ptr()),
                WS_POPUP | WS_THICKFRAME | WS_CLIPCHILDREN,
                placed.x,
                placed.y,
                placed.width,
                placed.height,
                HWND::default(),
                HMENU::default(),
                instance,
                None,
            )
            .ok()?
        };
        let previous = retarget_preview_class(hwnd);
        drop_unique(&[previous.0, previous.1]);
        Some(hwnd)
    }

    fn install_body(
        hwnd: HWND,
        instance: HINSTANCE,
        presented: &Presented,
        edit_font: HFONT,
    ) -> bool {
        match presented {
            Presented::Text { body, .. } => {
                let Some(edit) = ensure_body(hwnd, instance, false) else {
                    return false;
                };
                apply_font(edit, edit_font);
                set_text(edit, body);
                resize_edit_pair(hwnd, edit);
                suppress_caret(edit);
                true
            }
            Presented::Markdown { rtf, .. } => {
                let Some(edit) = ensure_body(hwnd, instance, true) else {
                    return false;
                };
                apply_font(edit, edit_font);
                if stream_rtf(edit, rtf) {
                    resize_edit_pair(hwnd, edit);
                    suppress_caret(edit);
                    return true;
                }
                // Stream failed (bad callback, dwError, or nothing read). A
                // RichEdit left empty is a white pane. Show the plain preview.
                destroy_edit();
                let Some(edit) = create_plain_edit(hwnd, instance) else {
                    return false;
                };
                apply_font(edit, edit_font);
                set_text(edit, &plain_preview_text());
                resize_edit_pair(hwnd, edit);
                suppress_caret(edit);
                true
            }
            Presented::Message { .. } | Presented::Image { .. } => {
                destroy_edit();
                true
            }
        }
    }

    fn ensure_body(parent: HWND, instance: HINSTANCE, rich: bool) -> Option<HWND> {
        let existing = with_app(|app| app.edit_hwnd);
        if !existing.0.is_null() && unsafe { IsWindow(existing).as_bool() } {
            if is_msftedit(existing) == rich {
                return Some(existing);
            }
            destroy_edit();
        }
        if rich {
            create_rich_edit(parent, instance)
        } else {
            create_plain_edit(parent, instance)
        }
    }

    fn create_plain_edit(parent: HWND, instance: HINSTANCE) -> Option<HWND> {
        let edit_class = utf16("EDIT");
        // ES_AUTOHSCROLL turns word wrap off for a multiline EDIT. WS_HSCROLL
        // keeps a bar so columns and indentation scroll sideways instead of
        // breaking mid-token.
        let edit_style = WS_CHILD
            | WS_VISIBLE
            | WS_VSCROLL
            | WS_HSCROLL
            | WINDOW_STYLE(ES_MULTILINE as u32)
            | WINDOW_STYLE(ES_READONLY as u32)
            | WINDOW_STYLE(ES_AUTOVSCROLL as u32)
            | WINDOW_STYLE(ES_AUTOHSCROLL as u32);
        let edit = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                PCWSTR(edit_class.as_ptr()),
                PCWSTR::null(),
                edit_style,
                0,
                0,
                0,
                0,
                parent,
                HMENU::default(),
                instance,
                None,
            )
            .ok()?
        };
        unsafe {
            let _ = SendMessageW(edit, EM_SETLIMITTEXT, WPARAM(1_048_576), LPARAM(0));
        }
        subclass_edit(edit);
        with_app_mut(|app| app.edit_hwnd = edit);
        Some(edit)
    }

    fn create_rich_edit(parent: HWND, instance: HINSTANCE) -> Option<HWND> {
        if !ensure_msftedit() {
            return None;
        }
        // Wrap on: no ES_AUTOHSCROLL. Vertical and horizontal bars still
        // appear when a code line is wider than the window.
        let style = WS_CHILD
            | WS_VISIBLE
            | WS_VSCROLL
            | WS_HSCROLL
            | WINDOW_STYLE(ES_MULTILINE as u32)
            | WINDOW_STYLE(ES_READONLY as u32)
            | WINDOW_STYLE(ES_AUTOVSCROLL as u32);
        let edit = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                MSFTEDIT_CLASS,
                PCWSTR::null(),
                style,
                0,
                0,
                0,
                0,
                parent,
                HMENU::default(),
                instance,
                None,
            )
            .ok()?
        };
        unsafe {
            let _ = SendMessageW(edit, EM_EXLIMITTEXT, WPARAM(1_048_576), LPARAM(0));
            let _ = SendMessageW(edit, EM_AUTOURLDETECT, WPARAM(0), LPARAM(0));
            let _ = SendMessageW(edit, EM_SETEVENTMASK, WPARAM(0), LPARAM(0));
            let _ = SendMessageW(edit, EM_HIDESELECTION, WPARAM(1), LPARAM(0));
            let _ = SendMessageW(
                edit,
                EM_SETBKGNDCOLOR,
                WPARAM(0),
                LPARAM(rgb(255, 255, 255).0 as isize),
            );
            let _ = SendMessageW(edit, EM_SETTARGETDEVICE, WPARAM(0), LPARAM(0));
        }
        subclass_edit(edit);
        with_app_mut(|app| app.edit_hwnd = edit);
        Some(edit)
    }

    fn ensure_msftedit() -> bool {
        let bits = MSFTEDIT.load(Ordering::Acquire);
        if bits > 0 {
            return true;
        }
        if bits < 0 {
            return false;
        }
        let loaded = unsafe { LoadLibraryW(w!("Msftedit.dll")) };
        match loaded {
            Ok(module) if !module.is_invalid() => {
                MSFTEDIT.store(module.0 as isize, Ordering::Release);
                true
            }
            _ => {
                MSFTEDIT.store(-1, Ordering::Release);
                false
            }
        }
    }

    struct RtfStream {
        bytes: *const u8,
        len: usize,
        offset: usize,
    }

    /// `EDITSTREAMCALLBACK`. Returns 0 after copying the next slice, or a
    /// nonzero code when the caller did not provide a byte-count slot.
    unsafe extern "system" fn rtf_stream_in(
        cookie: usize,
        buffer: *mut u8,
        bytes_requested: i32,
        bytes_read: *mut i32,
    ) -> u32 {
        if bytes_read.is_null() {
            return 1;
        }
        *bytes_read = 0;
        if buffer.is_null() || bytes_requested <= 0 || cookie == 0 {
            return 0;
        }
        let stream = &mut *(cookie as *mut RtfStream);
        let remaining = stream.len.saturating_sub(stream.offset);
        let take = remaining.min(bytes_requested as usize);
        if take > 0 {
            std::ptr::copy_nonoverlapping(stream.bytes.add(stream.offset), buffer, take);
            stream.offset += take;
        }
        *bytes_read = take as i32;
        0
    }

    /// Stream RTF into a RichEdit control. False when the control reports
    /// `dwError` or reads nothing from a non-empty stream.
    fn stream_rtf(hwnd: HWND, rtf: &str) -> bool {
        if hwnd.0.is_null() || rtf.is_empty() {
            return false;
        }
        let bytes = rtf.as_bytes();
        let mut state = RtfStream {
            bytes: bytes.as_ptr(),
            len: bytes.len(),
            offset: 0,
        };
        let mut stream = EDITSTREAM {
            dwCookie: &mut state as *mut RtfStream as usize,
            dwError: 0,
            pfnCallback: Some(rtf_stream_in),
        };
        let read = unsafe {
            SendMessageW(
                hwnd,
                EM_STREAMIN,
                WPARAM(STREAM_IN_FORMAT as usize),
                LPARAM(&mut stream as *mut EDITSTREAM as isize),
            )
        };
        // `dwError` is a u32 at offset 8 inside a 4-byte-packed struct, so a
        // copy is aligned. A nonzero value means the callback or the control
        // aborted the stream.
        let error = stream.dwError;
        error == 0 && read.0 > 0
    }

    /// Plain-text body for a failed Markdown stream. The loader already built
    /// this for the EDIT path; a missing preview becomes a short error line.
    fn plain_preview_text() -> String {
        with_app(|app| match &app.state {
            PreviewState::Showing { preview, .. } => preview_text(preview),
            PreviewState::PendingShow {
                outcome: ShowOutcome::Ready(preview),
                ..
            } => preview_text(preview),
            _ => "Could not display this Markdown preview.".to_string(),
        })
    }

    fn is_msftedit(hwnd: HWND) -> bool {
        if hwnd.0.is_null() {
            return false;
        }
        let mut buf = [0u16; 64];
        let n = unsafe { GetClassNameW(hwnd, &mut buf) };
        if n <= 0 {
            return false;
        }
        let class = unsafe { MSFTEDIT_CLASS.as_wide() };
        class == &buf[..n as usize]
    }

    fn destroy_edit() {
        let edit = with_app_mut(|app| std::mem::take(&mut app.edit_hwnd));
        if edit.0.is_null() {
            return;
        }
        unsafe {
            let _ = DestroyWindow(edit);
        }
        EDIT_PROC.store(0, Ordering::Release);
    }

    fn reveal_preview() {
        let hwnd = with_app(|app| app.preview_hwnd);
        if hwnd.0.is_null() {
            return;
        }
        unsafe {
            if !IsWindowVisible(hwnd).as_bool() {
                let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            }
        }
        suppress_caret(with_app(|app| app.edit_hwnd));
    }

    fn hide_preview(restore_focus: bool) {
        // Before `end_image_pan`, so the pan-end does not start a render on
        // a window that is going away. Esc while showing does not bump the
        // load-cancel token; this is what drops an in-flight SVG raster.
        cancel_svg_zoom();
        end_image_pan();
        clear_shell_icon_pixels();
        let (preview, explorer) = with_app(|app| (app.preview_hwnd, app.explorer_hwnd));
        with_app_mut(|app| {
            app.last_nav_tick = None;
            app.image_view = reset_for_new_image(app.image_view);
            app.suppress_dblclk = false;
            publish_image_visible(None);
        });
        let hwnd = main_hwnd();
        unsafe {
            let _ = KillTimer(hwnd, NAV_TIMER_ID);
        }
        if preview.0.is_null() {
            if restore_focus {
                restore_explorer_focus(explorer);
            }
            return;
        }
        unsafe {
            let _ = ShowWindow(preview, SW_HIDE);
            let _ = DestroyWindow(preview);
        }
        with_app_mut(|app| {
            app.preview_hwnd = HWND::default();
            app.edit_hwnd = HWND::default();
            app.presented = None;
            app.pdf_image_opening = false;
            app.close_hovered = false;
            app.shown_path.clear();
            app.image_view = reset_for_new_image(app.image_view);
            app.pan_drag = PanDrag::idle();
            app.suppress_dblclk = false;
            publish_preview_hwnd(HWND::default());
            publish_image_visible(None);
        });
        EDIT_PROC.store(0, Ordering::Release);
        if restore_focus {
            restore_explorer_focus(explorer);
        }
    }

    fn restore_explorer_focus(explorer: HWND) {
        unsafe {
            if !IsWindow(explorer).as_bool() || GetForegroundWindow() == explorer {
                return;
            }
        }
        force_foreground(explorer);
    }

    fn scroll_preview(op: ScrollOp) {
        let edit = with_app(|app| app.edit_hwnd);
        if edit.0.is_null() {
            return;
        }
        let command = match op {
            ScrollOp::PageUp => SB_PAGEUP,
            ScrollOp::PageDown => SB_PAGEDOWN,
            ScrollOp::Top => SB_TOP,
            ScrollOp::Bottom => SB_BOTTOM,
        };
        unsafe {
            let _ = SendMessageW(edit, WM_VSCROLL, WPARAM(command.0 as usize), LPARAM(0));
        }
        suppress_caret(edit);
    }

    fn on_preview_wheel(delta: i32, screen: (i32, i32)) {
        if image_is_showing() {
            if let Some(command) = wheel_zoom_command(delta) {
                apply_view_command(command, Some(screen));
            }
        } else {
            scroll_wheel(delta);
        }
    }

    fn zoom_from_key(op: ZoomOp) {
        let command = match op {
            ZoomOp::In => ImageCommand::ZoomIn { steps: 1 },
            ZoomOp::Out => ImageCommand::ZoomOut { steps: 1 },
            ZoomOp::Fit => ImageCommand::Fit,
            ZoomOp::Actual => ImageCommand::Actual,
        };
        apply_view_command(command, Some(cursor_pos()));
    }

    fn image_is_showing() -> bool {
        with_app(|app| matches!(app.presented, Some(Presented::Image { .. })))
    }

    /// `screen` is the pointer in screen pixels. Inside the body it is the zoom
    /// anchor; over the header, or off the window, zoom uses the body centre.
    fn apply_view_command(command: ImageCommand, screen: Option<(i32, i32)>) {
        let hwnd = with_app(|app| app.preview_hwnd);
        let Some(frame) = image_frame(hwnd) else {
            return;
        };
        let cursor = screen.and_then(|(x, y)| screen_to_client_xy(hwnd, x, y));
        let changed = with_app_mut(|app| {
            if !matches!(app.presented, Some(Presented::Image { .. })) {
                return false;
            }
            let next = apply_image_command(app.image_view, frame, command, cursor);
            if next == app.image_view {
                return false;
            }
            app.image_view = next;
            true
        });
        if changed {
            invalidate_preview(hwnd);
            if svg_zoom_command(command) {
                note_svg_view_changed();
            }
        }
    }

    /// Zoom, fit, and actual size can ask for a sharper SVG. Pan and arrow
    /// keys do not: pan stays on the bitmap already shown.
    fn svg_zoom_command(command: ImageCommand) -> bool {
        matches!(
            command,
            ImageCommand::ZoomIn { .. }
                | ImageCommand::ZoomOut { .. }
                | ImageCommand::Fit
                | ImageCommand::Actual
        )
    }

    fn image_frame(hwnd: HWND) -> Option<ImageFrame> {
        let body = preview_body_rect(hwnd)?;
        let dpi = dpi_for_anchor(hwnd);
        let (image_w, image_h, source_w, source_h) =
            with_app(|app| match app.presented.as_ref() {
                Some(Presented::Image { image, .. }) => Some((
                    image.width,
                    image.height,
                    image.source_width,
                    image.source_height,
                )),
                _ => None,
            })?;
        Some(ImageFrame {
            body,
            image_w,
            image_h,
            source_w,
            source_h,
            dpi,
        })
    }

    fn preview_body_rect(hwnd: HWND) -> Option<PxRect> {
        if hwnd.0.is_null() {
            return None;
        }
        let mut client = RECT::default();
        if unsafe { GetClientRect(hwnd, &mut client).is_err() } {
            return None;
        }
        let width = client.right.saturating_sub(client.left);
        let height = client.bottom.saturating_sub(client.top);
        if width <= 0 || height <= 0 {
            return None;
        }
        Some(client_body(width, height, dpi_for_anchor(hwnd)))
    }

    fn client_body(width: i32, height: i32, dpi: u32) -> PxRect {
        let header_h = scaled_header_height(dpi).clamp(0, height);
        PxRect {
            left: 0,
            top: header_h,
            right: width,
            bottom: height,
        }
    }

    fn screen_to_client_xy(hwnd: HWND, x: i32, y: i32) -> Option<(i32, i32)> {
        if hwnd.0.is_null() {
            return None;
        }
        let mut pt = POINT { x, y };
        if unsafe { ScreenToClient(hwnd, &mut pt).as_bool() } {
            Some((pt.x, pt.y))
        } else {
            None
        }
    }

    fn begin_image_pan(hwnd: HWND, lparam: LPARAM) {
        let (x, y) = lparam_xy(lparam.0 as usize);
        let started = with_app_mut(|app| {
            if !matches!(app.presented, Some(Presented::Image { .. })) || !app.image_view.can_pan()
            {
                return false;
            }
            let (pan_x, pan_y) = app.image_view.pan();
            app.pan_drag = PanDrag {
                origin_x: x,
                origin_y: y,
                origin_pan_x: pan_x,
                origin_pan_y: pan_y,
                tracking: true,
                moved: false,
            };
            true
        });
        if started {
            unsafe {
                let _ = SetCapture(hwnd);
            }
            note_svg_pan_started();
        }
    }

    fn drag_image_pan(hwnd: HWND, lparam: LPARAM) {
        let tracking = with_app(|app| app.pan_drag.tracking);
        if !tracking {
            return;
        }
        let (x, y) = lparam_xy(lparam.0 as usize);
        let Some(frame) = image_frame(hwnd) else {
            return;
        };
        let changed = with_app_mut(|app| {
            if !app.pan_drag.tracking {
                return false;
            }
            if x != app.pan_drag.origin_x || y != app.pan_drag.origin_y {
                app.pan_drag.moved = true;
            }
            let next = apply_image_command(
                app.image_view,
                frame,
                ImageCommand::Pan {
                    origin_pan: (app.pan_drag.origin_pan_x, app.pan_drag.origin_pan_y),
                    delta: (
                        x.saturating_sub(app.pan_drag.origin_x),
                        y.saturating_sub(app.pan_drag.origin_y),
                    ),
                },
                None,
            );
            if next == app.image_view {
                return false;
            }
            app.image_view = next;
            true
        });
        if changed {
            invalidate_preview(hwnd);
        }
    }

    fn end_image_pan() {
        let tracking = with_app_mut(|app| {
            let was = app.pan_drag.tracking;
            if app.pan_drag.moved {
                app.suppress_dblclk = true;
            }
            app.pan_drag = PanDrag::idle();
            was
        });
        if tracking {
            unsafe {
                let _ = ReleaseCapture();
            }
            let explorer = with_app(|app| app.explorer_hwnd);
            restore_explorer_focus(explorer);
            // Tracking is already clear, so a swap here is not mid-drag.
            // `ReleaseCapture` posts `WM_CAPTURECHANGED`, which sees tracking
            // false and does not end the pan a second time.
            note_svg_pan_ended();
        }
    }

    fn reconcile_shown_image(hwnd: HWND) {
        let Some(frame) = image_frame(hwnd) else {
            return;
        };
        with_app_mut(|app| {
            app.image_view = reconcile_image_view(app.image_view, frame);
        });
    }

    fn scroll_wheel(delta: i32) {
        let edit = with_app(|app| app.edit_hwnd);
        if edit.0.is_null() {
            return;
        }
        let dy = wheel_scroll_dy(delta, WHEEL_LINES_PER_NOTCH);
        if dy == 0 {
            return;
        }
        unsafe {
            let _ = SendMessageW(edit, EM_LINESCROLL, WPARAM(0), LPARAM(dy as isize));
        }
        suppress_caret(edit);
    }

    fn suppress_caret(edit: HWND) {
        if edit.0.is_null() {
            return;
        }
        unsafe {
            let _ = HideCaret(edit);
        }
    }

    fn subclass_edit(edit: HWND) {
        unsafe {
            let previous = SetWindowLongPtrW(edit, GWLP_WNDPROC, edit_proc as *const () as isize);
            EDIT_PROC.store(previous, Ordering::Release);
        }
    }

    unsafe extern "system" fn edit_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        // Client clicks would focus the edit and show a caret. Scrollbar clicks
        // are non-client and still reach the original procedure.
        match msg {
            // The edit covers only the body. A double-click opens the file
            // instead of selecting a word. Posted so this procedure returns
            // before the preview window is destroyed. The original procedure
            // is not called, so the word-select does not run.
            WM_LBUTTONDBLCLK => {
                if double_click_action(HitZone::Client) == DoubleClickAction::Open {
                    if let Ok(parent) = GetParent(hwnd) {
                        if !parent.0.is_null() {
                            let _ = PostMessageW(parent, WM_SPACEPEEK_OPEN, WPARAM(0), LPARAM(0));
                        }
                    }
                }
                LRESULT(0)
            }
            WM_LBUTTONDOWN | WM_LBUTTONUP | WM_RBUTTONDOWN | WM_RBUTTONUP | WM_RBUTTONDBLCLK
            | WM_MBUTTONDOWN | WM_MBUTTONUP | WM_MBUTTONDBLCLK | WM_KEYDOWN | WM_KEYUP
            | WM_CHAR | WM_SYSKEYDOWN | WM_SYSKEYUP | WM_CONTEXTMENU => LRESULT(0),
            WM_SETFOCUS => {
                let result = call_edit_proc(hwnd, msg, wparam, lparam);
                let _ = HideCaret(hwnd);
                result
            }
            _ => call_edit_proc(hwnd, msg, wparam, lparam),
        }
    }

    fn call_edit_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        let bits = EDIT_PROC.load(Ordering::Acquire);
        if bits == 0 {
            return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
        }
        type EditFn = unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT;
        let previous = unsafe { std::mem::transmute::<isize, EditFn>(bits) };
        unsafe { CallWindowProcW(Some(previous), hwnd, msg, wparam, lparam) }
    }

    fn resize_edit(hwnd: HWND) {
        let edit = with_app(|app| app.edit_hwnd);
        if !edit.0.is_null() {
            resize_edit_pair(hwnd, edit);
        }
    }

    fn resize_edit_pair(parent: HWND, edit: HWND) {
        let mut rc = RECT::default();
        unsafe {
            if GetClientRect(parent, &mut rc).is_ok() {
                let dpi = dpi_for_anchor(parent);
                let header = scaled_header_height(dpi);
                let width = (rc.right - rc.left).max(0);
                let height = (rc.bottom - rc.top - header).max(0);
                let _ = MoveWindow(edit, 0, header, width, height, true);
            }
        }
    }

    fn desktop_session() -> bool {
        with_app(|app| !app.desktop_host_hwnd.0.is_null())
    }

    fn preview_anchor(anchor: HWND) -> (Option<PxRect>, PxRect) {
        if desktop_session() {
            if let Some((rect, work)) = cursor_work_anchor() {
                return (Some(rect), work);
            }
        }
        (anchor_rect(anchor), monitor_work_area(anchor))
    }

    fn cursor_work_anchor() -> Option<(PxRect, PxRect)> {
        unsafe {
            let mut pt = POINT::default();
            GetCursorPos(&mut pt).ok()?;
            let monitor = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
            if monitor.is_invalid() {
                return None;
            }
            let mut info = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..MONITORINFO::default()
            };
            if !GetMonitorInfoW(monitor, &mut info).as_bool() {
                return None;
            }
            let work = PxRect {
                left: info.rcWork.left,
                top: info.rcWork.top,
                right: info.rcWork.right,
                bottom: info.rcWork.bottom,
            };
            let cursor = PxRect {
                left: pt.x,
                top: pt.y,
                right: pt.x.saturating_add(1),
                bottom: pt.y.saturating_add(1),
            };
            Some((cursor, work))
        }
    }

    fn dpi_for_preview_anchor(anchor: HWND) -> u32 {
        if desktop_session() {
            if let Some(dpi) = cursor_monitor_dpi() {
                return effective_dpi(dpi);
            }
        }
        dpi_for_anchor(anchor)
    }

    fn cursor_monitor_dpi() -> Option<u32> {
        unsafe {
            let mut pt = POINT::default();
            GetCursorPos(&mut pt).ok()?;
            let monitor = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
            if monitor.is_invalid() {
                return None;
            }
            let mut x = 0u32;
            let mut y = 0u32;
            if GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut x, &mut y).is_ok() && x != 0 {
                Some(x)
            } else {
                None
            }
        }
    }

    fn anchor_rect(anchor: HWND) -> Option<PxRect> {
        if anchor.0.is_null() {
            return None;
        }
        let mut rect = RECT::default();
        if unsafe { GetWindowRect(anchor, &mut rect).is_err() } {
            return None;
        }
        let parsed = PxRect {
            left: rect.left,
            top: rect.top,
            right: rect.right,
            bottom: rect.bottom,
        };
        if parsed.right > parsed.left && parsed.bottom > parsed.top {
            Some(parsed)
        } else {
            None
        }
    }

    fn monitor_work_area(anchor: HWND) -> PxRect {
        unsafe {
            let monitor = MonitorFromWindow(anchor, MONITOR_DEFAULTTONEAREST);
            if !monitor.is_invalid() {
                let mut info = MONITORINFO {
                    cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                    ..MONITORINFO::default()
                };
                if GetMonitorInfoW(monitor, &mut info).as_bool() {
                    return PxRect {
                        left: info.rcWork.left,
                        top: info.rcWork.top,
                        right: info.rcWork.right,
                        bottom: info.rcWork.bottom,
                    };
                }
            }
            // Only when the monitor query itself fails. Centring uses rcWork.
            PxRect {
                left: 0,
                top: 0,
                right: GetSystemMetrics(SM_CXSCREEN).max(0),
                bottom: GetSystemMetrics(SM_CYSCREEN).max(0),
            }
        }
    }

    fn dpi_for_anchor(anchor: HWND) -> u32 {
        effective_dpi(unsafe { query_dpi(anchor) })
    }

    unsafe fn query_dpi(anchor: HWND) -> u32 {
        if !anchor.0.is_null() {
            let dpi = GetDpiForWindow(anchor);
            if dpi != 0 {
                return dpi;
            }
        }
        let monitor = MonitorFromWindow(anchor, MONITOR_DEFAULTTONEAREST);
        if monitor.is_invalid() {
            return 0;
        }
        let mut x = 0u32;
        let mut y = 0u32;
        if GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut x, &mut y).is_ok() && x != 0 {
            x
        } else {
            0
        }
    }

    fn on_preview_dpi_changed(hwnd: HWND, wparam: WPARAM, lparam: LPARAM) {
        if lparam.0 != 0 {
            let suggested = unsafe { *(lparam.0 as *const RECT) };
            let width = suggested.right - suggested.left;
            let height = suggested.bottom - suggested.top;
            unsafe {
                let _ = SetWindowPos(
                    hwnd,
                    None,
                    suggested.left,
                    suggested.top,
                    width,
                    height,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
        }
        let dpi = (wparam.0 as u32) & 0xffff;
        // One reload for this DPI: tray via NIM_MODIFY, this window via WM_SETICON.
        refresh_icons(dpi);
        let (fonts, stale) = swap_fonts(dpi);
        let _stale = stale;
        apply_font(with_app(|app| app.edit_hwnd), fonts.edit);
        resize_edit(hwnd);
        reconcile_shown_image(hwnd);
        note_svg_view_changed();
        invalidate_preview(hwnd);
        maybe_request_shell_icon();
    }

    fn zone_to_hit(zone: HitZone) -> u32 {
        match zone {
            HitZone::Caption => HTCAPTION,
            // The × is client area. `HTCLOSE` would let DefWindowProc post
            // `WM_CLOSE` as well as the click we handle ourselves.
            HitZone::Close | HitZone::Client => HTCLIENT,
            HitZone::Left => HTLEFT,
            HitZone::Right => HTRIGHT,
            HitZone::Top => HTTOP,
            HitZone::TopLeft => HTTOPLEFT,
            HitZone::TopRight => HTTOPRIGHT,
            HitZone::Bottom => HTBOTTOM,
            HitZone::BottomLeft => HTBOTTOMLEFT,
            HitZone::BottomRight => HTBOTTOMRIGHT,
        }
    }

    fn hit_at_screen(hwnd: HWND, lparam: LPARAM) -> HitZone {
        let (x, y) = screen_point_in_window(hwnd, lparam);
        hit_test(window_layout(hwnd), x, y)
    }

    fn hit_at_client(hwnd: HWND, lparam: LPARAM) -> HitZone {
        let (x, y) = client_point_in_window(hwnd, lparam);
        hit_test(window_layout(hwnd), x, y)
    }

    /// `WM_NCHITTEST` / `WM_NCMOUSEMOVE` points are screen pixels.
    fn screen_point_in_window(hwnd: HWND, lparam: LPARAM) -> (i32, i32) {
        let (x, y) = lparam_xy(lparam.0 as usize);
        let mut window = RECT::default();
        if unsafe { GetWindowRect(hwnd, &mut window).is_err() } {
            return (0, 0);
        }
        (x - window.left, y - window.top)
    }

    /// Client mouse messages are relative to the client origin. [`hit_test`]
    /// and [`pointer_over_close`] want outer-window pixels.
    fn client_point_in_window(hwnd: HWND, lparam: LPARAM) -> (i32, i32) {
        let (x, y) = lparam_xy(lparam.0 as usize);
        let layout = window_layout(hwnd);
        (x + layout.frame_left, y + layout.frame_top)
    }

    fn update_close_hover(hwnd: HWND, hovered: bool) {
        let changed = with_app_mut(|app| {
            if app.close_hovered == hovered {
                false
            } else {
                app.close_hovered = hovered;
                true
            }
        });
        if changed {
            invalidate_close_button(hwnd);
        }
    }

    fn track_client_leave(hwnd: HWND) {
        let mut event = TRACKMOUSEEVENT {
            cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
            dwFlags: TME_LEAVE,
            hwndTrack: hwnd,
            dwHoverTime: 0,
        };
        let _ = unsafe { TrackMouseEvent(&mut event) };
    }

    fn invalidate_close_button(hwnd: HWND) {
        let Some(rect) = close_button_client_rect(hwnd) else {
            return;
        };
        unsafe {
            let _ = InvalidateRect(hwnd, Some(&rect), false);
        }
    }

    fn close_button_client_rect(hwnd: HWND) -> Option<RECT> {
        let mut client = RECT::default();
        if unsafe { GetClientRect(hwnd, &mut client).is_err() } {
            return None;
        }
        let width = client.right.saturating_sub(client.left);
        let height = client.bottom.saturating_sub(client.top);
        let dpi = dpi_for_anchor(hwnd);
        let header = scaled_header_height(dpi).clamp(0, height);
        let close = scaled_close_width(dpi);
        let bounds = close_button_bounds(width, header, close)?;
        Some(RECT {
            left: bounds.left,
            top: bounds.top,
            right: bounds.right,
            bottom: bounds.bottom,
        })
    }

    fn window_layout(hwnd: HWND) -> ChromeLayout {
        let dpi = dpi_for_anchor(hwnd);
        let header_height = scaled_header_height(dpi);
        let close_width = scaled_close_width(dpi);
        let mut window = RECT::default();
        let mut client = RECT::default();
        let measured = unsafe {
            GetWindowRect(hwnd, &mut window).is_ok() && GetClientRect(hwnd, &mut client).is_ok()
        };
        if measured {
            let mut origin = POINT {
                x: client.left,
                y: client.top,
            };
            if unsafe { ClientToScreen(hwnd, &mut origin).as_bool() } {
                let width = window.right.saturating_sub(window.left);
                let height = window.bottom.saturating_sub(window.top);
                let client_w = client.right.saturating_sub(client.left);
                let client_h = client.bottom.saturating_sub(client.top);
                let mut frame_left = origin.x.saturating_sub(window.left);
                let mut frame_top = origin.y.saturating_sub(window.top);
                let mut frame_right = window
                    .right
                    .saturating_sub(origin.x)
                    .saturating_sub(client_w);
                let mut frame_bottom = window
                    .bottom
                    .saturating_sub(origin.y)
                    .saturating_sub(client_h);
                if frame_left == 0 && frame_top == 0 && frame_right == 0 && frame_bottom == 0 {
                    let frame = frame_thickness(dpi);
                    frame_left = frame;
                    frame_top = frame;
                    frame_right = frame;
                    frame_bottom = frame;
                }
                return ChromeLayout {
                    width,
                    height,
                    frame_left,
                    frame_top,
                    frame_right,
                    frame_bottom,
                    header_height,
                    close_width,
                };
            }
        }
        ChromeLayout {
            width: 0,
            height: 0,
            frame_left: 0,
            frame_top: 0,
            frame_right: 0,
            frame_bottom: 0,
            header_height,
            close_width,
        }
    }

    fn frame_thickness(dpi: u32) -> i32 {
        let dpi = effective_dpi(dpi);
        let frame = unsafe { GetSystemMetricsForDpi(SM_CXFRAME, dpi) };
        let pad = unsafe { GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi) };
        let sum = frame.saturating_add(pad);
        if sum > 0 {
            sum
        } else {
            spacepeek::geometry::scale_for_dpi(8, dpi).max(1)
        }
    }

    fn note_size_anchor(hwnd: HWND) {
        let Some(anchor) = anchor_rect(hwnd) else {
            return;
        };
        with_app_mut(|app| {
            app.size_drag = Some(SizeDrag {
                anchor,
                limits: None,
            });
        });
    }

    fn clear_size_drag() {
        with_app_mut(|app| app.size_drag = None);
    }

    /// Work area and minimum size for this drag. Queried once, on the first
    /// `WM_SIZING`, then reused so later messages stay arithmetic.
    fn size_limits(hwnd: HWND) -> Option<SizeLimits> {
        if let Some(limits) = with_app(|app| app.size_drag.and_then(|drag| drag.limits)) {
            return Some(limits);
        }
        let limits = SizeLimits {
            work: monitor_work_area(hwnd),
            min: min_physical_size(dpi_for_anchor(hwnd)),
        };
        let stored = with_app_mut(|app| {
            let Some(drag) = app.size_drag.as_mut() else {
                return false;
            };
            drag.limits = Some(limits);
            true
        });
        if stored {
            Some(limits)
        } else {
            None
        }
    }

    /// Write a centre-anchored rect into the `WM_SIZING` `lParam`. False when
    /// there is nothing to adjust, so the default size loop can run.
    fn center_size_during_drag(hwnd: HWND, wparam: WPARAM, lparam: LPARAM) -> bool {
        if lparam.0 == 0 {
            return false;
        }
        let Some(grip) = SizeGrip::from_wmsz(wparam.0 as u32) else {
            return false;
        };
        if with_app(|app| app.size_drag.is_none()) {
            note_size_anchor(hwnd);
            // A sizing loop that missed `WM_ENTERSIZEMOVE` still has to hold a
            // sharp SVG until `WM_EXITSIZEMOVE`. The session flag is what
            // stops a settle timer from swapping mid-drag.
            if with_app(|app| app.size_drag.is_some()) {
                note_svg_size_drag_started();
            }
        }
        let Some(anchor) = with_app(|app| app.size_drag.map(|drag| drag.anchor)) else {
            return false;
        };
        let Some(limits) = size_limits(hwnd) else {
            return false;
        };
        let proposed = unsafe { &mut *(lparam.0 as *mut RECT) };
        let next = center_anchored_size(
            anchor,
            PxRect {
                left: proposed.left,
                top: proposed.top,
                right: proposed.right,
                bottom: proposed.bottom,
            },
            grip,
            limits.min,
            limits.work,
        );
        proposed.left = next.left;
        proposed.top = next.top;
        proposed.right = next.right;
        proposed.bottom = next.bottom;
        true
    }

    fn apply_min_track(hwnd: HWND, lparam: LPARAM) {
        if lparam.0 == 0 {
            return;
        }
        let info = unsafe { &mut *(lparam.0 as *mut MINMAXINFO) };
        let dpi = dpi_for_anchor(hwnd);
        let min = min_physical_size(dpi);
        info.ptMinTrackSize.x = min.width;
        info.ptMinTrackSize.y = min.height;
    }

    /// Store the outer size after the user finishes a move or resize.
    ///
    /// A drag that leaves the size unchanged does not replace the remembered
    /// value. DPI moves are `WM_DPICHANGED`, not this path, so the stored
    /// size stays in logical pixels.
    fn remember_window_size(hwnd: HWND) {
        let mut rect = RECT::default();
        if unsafe { GetWindowRect(hwnd, &mut rect).is_err() } {
            return;
        }
        let width = rect.right.saturating_sub(rect.left);
        let height = rect.bottom.saturating_sub(rect.top);
        if width <= 0 || height <= 0 {
            return;
        }
        let dpi = dpi_for_anchor(hwnd);
        with_app_mut(|app| {
            let presented_kind = app
                .presented
                .as_ref()
                .map(Presented::kind)
                .unwrap_or(WindowKind::Content);
            // `pdf_image_opening` is the kind this HWND was created with. An
            // in-use, missing, or access-denied result replaces the PDF
            // placeholder in place, so the live error is no longer a PDF
            // message. Comparing against that presentation would store
            // 760×520 for later empty and unsupported windows.
            let opened_as = spacepeek::chrome::remember_compare_kind(
                presented_kind,
                pdf_message(&app.state),
                app.pdf_image_opening,
            );
            let clamped = spacepeek::chrome::clamp_logical_size(
                spacepeek::chrome::physical_to_logical(width, height, dpi),
            );
            if !spacepeek::chrome::should_remember_window_size(
                app.sizes.chosen(),
                clamped,
                opened_as,
            ) {
                return;
            }
            let _ = app.sizes.remember(clamped);
        });
    }

    fn invalidate_preview(hwnd: HWND) {
        if hwnd.0.is_null() {
            return;
        }
        unsafe {
            let _ = InvalidateRect(hwnd, None, false);
        }
    }

    struct PaintSnap {
        name: String,
        details: String,
        message: Option<String>,
        image: Option<std::sync::Arc<DecodedImage>>,
        image_view: ImageView,
        header_font: HFONT,
        detail_font: HFONT,
        close_hovered: bool,
        reserve_shell_icon: bool,
        shell_icon: Option<std::sync::Arc<ShellIconPixels>>,
    }

    fn paint_preview(hwnd: HWND) {
        let snap = with_app(|app| {
            app.presented.as_ref().map(|presented| PaintSnap {
                name: presented.header().name.clone(),
                details: presented.header().details.clone(),
                message: presented.message().map(str::to_owned),
                image: match presented {
                    Presented::Image { image, .. } => Some(std::sync::Arc::clone(image)),
                    _ => None,
                },
                image_view: app.image_view,
                header_font: app.header_font,
                detail_font: app.detail_font,
                close_hovered: app.close_hovered,
                reserve_shell_icon: match &app.state {
                    PreviewState::Failed { error, .. }
                    | PreviewState::PendingShow {
                        outcome: ShowOutcome::Failed(error),
                        ..
                    } => should_request_shell_icon(Some(error)),
                    _ => false,
                },
                shell_icon: app.shell_icon.pixels.clone(),
            })
        });
        let mut ps = PAINTSTRUCT::default();
        let dc = unsafe { BeginPaint(hwnd, &mut ps) };
        if !dc.is_invalid() {
            if let Some(snap) = snap.as_ref() {
                paint_chrome(hwnd, dc, snap);
            }
        }
        unsafe {
            let _ = EndPaint(hwnd, &ps);
        }
    }

    fn paint_chrome(hwnd: HWND, dc: HDC, snap: &PaintSnap) {
        let mut client = RECT::default();
        if unsafe { GetClientRect(hwnd, &mut client).is_err() } {
            return;
        }
        let width = client.right - client.left;
        let height = client.bottom - client.top;
        if width <= 0 || height <= 0 {
            return;
        }
        let dpi = dpi_for_anchor(hwnd);
        let area = client_body(width, height, dpi);
        let header_h = area.top;
        let close_w = scaled_close_width(dpi).clamp(0, width);
        let pad = scaled_header_pad(dpi).max(0);
        let body = RECT {
            left: area.left,
            top: area.top,
            right: area.right,
            bottom: area.bottom,
        };
        fill_rect(
            dc,
            &RECT {
                left: 0,
                top: 0,
                right: width,
                bottom: header_h,
            },
            rgb(243, 243, 243),
        );
        // The image fills its own rect after the header. Skipping the body
        // here lets that path exclude the bitmap and avoid a white flash.
        // The unsupported-file icon path paints the body off-screen first.
        if snap.image.is_none() && !snap.reserve_shell_icon {
            fill_rect(dc, &body, rgb(255, 255, 255));
        }
        let text_right = (width - close_w).max(pad);
        if snap.close_hovered {
            paint_close_hover(
                dc,
                RECT {
                    left: width - close_w,
                    top: 0,
                    right: width,
                    bottom: header_h,
                },
                dpi,
            );
        }
        let mid = header_h / 2;
        let single = DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX;
        draw_text(
            dc,
            &snap.name,
            &mut RECT {
                left: pad,
                top: 0,
                right: text_right,
                bottom: mid,
            },
            single,
            snap.header_font,
            rgb(32, 32, 32),
        );
        draw_text(
            dc,
            &snap.details,
            &mut RECT {
                left: pad,
                top: mid,
                right: text_right,
                bottom: header_h.saturating_sub(1),
            },
            single,
            snap.detail_font,
            rgb(96, 96, 96),
        );
        draw_text(
            dc,
            "\u{00D7}",
            &mut RECT {
                left: width - close_w,
                top: 0,
                right: width,
                bottom: header_h,
            },
            DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
            snap.header_font,
            rgb(32, 32, 32),
        );
        let sep = spacepeek::geometry::scale_for_dpi(1, dpi).max(1);
        fill_rect(
            dc,
            &RECT {
                left: 0,
                top: header_h.saturating_sub(sep),
                right: width,
                bottom: header_h,
            },
            rgb(210, 210, 210),
        );
        if let Some(image) = snap.image.as_ref() {
            paint_image(dc, image, &body, dpi, snap.image_view);
        } else {
            // Text, Markdown, and messages do not keep a blend DIB around.
            release_image_blend();
            if let Some(message) = snap.message.as_deref() {
                if snap.reserve_shell_icon {
                    paint_unsupported_body(hwnd, dc, message, body, pad, width, snap);
                } else {
                    let area = message_body_area(body, pad, width);
                    paint_message(dc, message, area, snap.header_font);
                    with_app_mut(|app| app.shell_icon.last_icon_rect = None);
                }
            }
        }
    }

    fn message_body_area(body: RECT, pad: i32, client_width: i32) -> RECT {
        let left = pad.min(client_width / 4);
        let right = (client_width - pad).max(left);
        RECT {
            left,
            top: body.top,
            right,
            bottom: body.bottom,
        }
    }

    /// White fill, message, and icon composed off-screen, then copied once.
    fn paint_unsupported_body(
        hwnd: HWND,
        dc: HDC,
        message: &str,
        body: RECT,
        pad: i32,
        client_width: i32,
        snap: &PaintSnap,
    ) {
        if paint_unsupported_body_buffered(hwnd, dc, message, body, pad, client_width, snap) {
            return;
        }
        fill_rect(dc, &body, rgb(255, 255, 255));
        let area = message_body_area(body, pad, client_width);
        paint_message(dc, message, area, snap.header_font);
        paint_reserved_shell_icon(hwnd, dc, message, area, snap, 0, 0);
    }

    fn paint_unsupported_body_buffered(
        hwnd: HWND,
        dc: HDC,
        message: &str,
        body: RECT,
        pad: i32,
        client_width: i32,
        snap: &PaintSnap,
    ) -> bool {
        let width = body.right.saturating_sub(body.left);
        let height = body.bottom.saturating_sub(body.top);
        if width <= 0 || height <= 0 {
            return false;
        }
        let mem = unsafe { CreateCompatibleDC(dc) };
        if mem.is_invalid() {
            return false;
        }
        let bmp = unsafe { CreateCompatibleBitmap(dc, width, height) };
        if bmp.is_invalid() {
            unsafe {
                let _ = DeleteDC(mem);
            }
            return false;
        }
        let previous = unsafe { SelectObject(mem, bmp) };
        let local_body = RECT {
            left: 0,
            top: 0,
            right: width,
            bottom: height,
        };
        fill_rect(mem, &local_body, rgb(255, 255, 255));
        let client_area = message_body_area(body, pad, client_width);
        let area = RECT {
            left: client_area.left.saturating_sub(body.left),
            top: 0,
            right: client_area.right.saturating_sub(body.left),
            bottom: height,
        };
        paint_message(mem, message, area, snap.header_font);
        paint_reserved_shell_icon(hwnd, mem, message, area, snap, body.left, body.top);
        let copied = unsafe { BitBlt(dc, body.left, body.top, width, height, mem, 0, 0, SRCCOPY) };
        if !previous.is_invalid() {
            unsafe {
                let _ = SelectObject(mem, previous);
            }
        }
        unsafe {
            let _ = DeleteObject(bmp);
            let _ = DeleteDC(mem);
        }
        copied.is_ok()
    }

    /// Draw `image` in `body` at the current zoom. The background is filled
    /// around the destination so a resize does not wipe the bitmap before the
    /// stretch. The clip is the body, so a zoomed picture cannot cover the header.
    ///
    /// An opaque bitmap takes the `StretchDIBits` path and does not touch the
    /// pattern brush or the blend bitmap. A bitmap with transparent samples
    /// is blended over the checkerboard, which is filled only in the
    /// destination rectangle. If that blend cannot be created, the pixels are
    /// flattened over white and stretched, so a clear sample stays white.
    fn paint_image(dc: HDC, image: &Arc<DecodedImage>, body: &RECT, dpi: u32, view: ImageView) {
        let frame = ImageFrame {
            body: PxRect {
                left: body.left,
                top: body.top,
                right: body.right,
                bottom: body.bottom,
            },
            image_w: image.width,
            image_h: image.height,
            source_w: image.source_width,
            source_h: image.source_height,
            dpi,
        };
        let dest = image_view_rect(frame, view);
        let dest_w = dest.width();
        let dest_h = dest.height();
        let src_w = i32::try_from(image.width).unwrap_or(0);
        let src_h = i32::try_from(image.height).unwrap_or(0);
        let pixels = u64::from(image.width)
            .saturating_mul(u64::from(image.height))
            .saturating_mul(4);
        let drawable = dest_w > 0
            && dest_h > 0
            && src_w > 0
            && src_h > 0
            && pixels > 0
            && pixels <= image.bgra.len() as u64;
        if !drawable {
            release_image_blend();
            fill_rect(dc, body, rgb(255, 255, 255));
            return;
        }
        // Keep the zoomed bitmap inside the body. The header is already drawn.
        let clip = unsafe { SaveDC(dc) };
        if clip != 0 {
            let _ = unsafe { IntersectClipRect(dc, body.left, body.top, body.right, body.bottom) };
        }
        let saved = unsafe { SaveDC(dc) };
        if saved != 0 {
            let _ = unsafe { ExcludeClipRect(dc, dest.left, dest.top, dest.right, dest.bottom) };
        }
        fill_rect(dc, body, rgb(255, 255, 255));
        if saved != 0 {
            let _ = unsafe { RestoreDC(dc, saved) };
        }
        if image.fully_opaque {
            // No pattern brush and no blend DIB. Same stretch as before.
            release_image_blend();
            stretch_image_bgra(dc, image, dest, src_w, src_h);
        } else {
            paint_transparent_image(dc, image, body, dest, dpi);
        }
        if clip != 0 {
            let _ = unsafe { RestoreDC(dc, clip) };
        }
    }

    /// Checkerboard in the destination, then the premultiplied bitmap blended
    /// over it. The brush is the cached pattern. Pan only changes the origin.
    /// A failed blend does not stretch the premultiplied buffer: that would
    /// paint a clear pixel black.
    fn paint_transparent_image(
        dc: HDC,
        image: &Arc<DecodedImage>,
        body: &RECT,
        dest: PxRect,
        dpi: u32,
    ) {
        let body_px = PxRect {
            left: body.left,
            top: body.top,
            right: body.right,
            bottom: body.bottom,
        };
        if let Some(bounds) = checkerboard_bounds(body_px, dest) {
            if let Some((brush, cell)) = checker_brush_for(dc, dpi) {
                let (origin_x, origin_y) = checker_brush_origin(dest.left, dest.top, cell);
                let fill = RECT {
                    left: bounds.left,
                    top: bounds.top,
                    right: bounds.right,
                    bottom: bounds.bottom,
                };
                unsafe {
                    // The origin applies to the next selection. `FillRect`
                    // selects the cached brush. `UnrealizeObject` drops a
                    // previous realisation so a pan can move the phase.
                    let _ = UnrealizeObject(brush);
                    let _ = SetBrushOrgEx(dc, origin_x, origin_y, None);
                    let _ = FillRect(dc, &fill, brush);
                    let _ = SetBrushOrgEx(dc, 0, 0, None);
                }
            } else {
                fill_rect(
                    dc,
                    &RECT {
                        left: bounds.left,
                        top: bounds.top,
                        right: bounds.right,
                        bottom: bounds.bottom,
                    },
                    rgb(255, 255, 255),
                );
            }
        }
        let src_w = i32::try_from(image.width).unwrap_or(0);
        let src_h = i32::try_from(image.height).unwrap_or(0);
        if blend_premultiplied(dc, image, dest) {
            return;
        }
        let Some(stored) = stored_bgra(image, src_w, src_h) else {
            fill_dest_white(dc, dest);
            return;
        };
        // Allocated only when the blend DIB or `AlphaBlend` failed.
        match premultiplied_bgra_over_white(stored) {
            Ok(flat) => stretch_bgra_slice(dc, &flat, dest, src_w, src_h),
            Err(_) => fill_dest_white(dc, dest),
        }
    }

    fn stretch_image_bgra(dc: HDC, image: &DecodedImage, dest: PxRect, src_w: i32, src_h: i32) {
        let Some(stored) = stored_bgra(image, src_w, src_h) else {
            fill_dest_white(dc, dest);
            return;
        };
        stretch_bgra_slice(dc, stored, dest, src_w, src_h);
    }

    fn stored_bgra(image: &DecodedImage, src_w: i32, src_h: i32) -> Option<&[u8]> {
        let nbytes = (src_w as usize)
            .checked_mul(src_h as usize)?
            .checked_mul(4)?;
        image.bgra.get(..nbytes)
    }

    fn fill_dest_white(dc: HDC, dest: PxRect) {
        fill_rect(
            dc,
            &RECT {
                left: dest.left,
                top: dest.top,
                right: dest.right,
                bottom: dest.bottom,
            },
            rgb(255, 255, 255),
        );
    }

    /// `StretchDIBits` of opaque BGRA. The return value is ignored: a zero
    /// result has been reported for a blit that still drew, and painting
    /// white over that would blank the picture. A missing buffer fills the
    /// destination white instead, because the letterbox fill excluded it.
    fn stretch_bgra_slice(dc: HDC, bgra: &[u8], dest: PxRect, src_w: i32, src_h: i32) {
        let dest_w = dest.width();
        let dest_h = dest.height();
        if dest_w <= 0 || dest_h <= 0 || src_w <= 0 || src_h <= 0 {
            return;
        }
        let Some(nbytes) = (src_w as usize)
            .checked_mul(src_h as usize)
            .and_then(|n| n.checked_mul(4))
        else {
            fill_dest_white(dc, dest);
            return;
        };
        if bgra.len() < nbytes {
            fill_dest_white(dc, dest);
            return;
        }
        let mut info = BITMAPINFO::default();
        info.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        info.bmiHeader.biWidth = src_w;
        info.bmiHeader.biHeight = src_h.saturating_neg();
        info.bmiHeader.biPlanes = 1;
        info.bmiHeader.biBitCount = 32;
        info.bmiHeader.biCompression = BI_RGB.0;
        unsafe {
            let _ = SetStretchBltMode(dc, HALFTONE);
            let _ = SetBrushOrgEx(dc, 0, 0, None);
            let _ = StretchDIBits(
                dc,
                dest.left,
                dest.top,
                dest_w,
                dest_h,
                0,
                0,
                src_w,
                src_h,
                Some(bgra.as_ptr().cast()),
                &info,
                DIB_RGB_COLORS,
                SRCCOPY,
            );
        }
    }

    fn blend_premultiplied(dc: HDC, image: &Arc<DecodedImage>, dest: PxRect) -> bool {
        let Some((mem, src_w, src_h)) = image_blend_source(dc, image) else {
            return false;
        };
        let dest_w = dest.width();
        let dest_h = dest.height();
        if dest_w <= 0 || dest_h <= 0 || src_w <= 0 || src_h <= 0 {
            return false;
        }
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        // `AlphaBlend` returns `BOOL`, not `Result`.
        unsafe {
            AlphaBlend(
                dc, dest.left, dest.top, dest_w, dest_h, mem, 0, 0, src_w, src_h, blend,
            )
            .as_bool()
        }
    }

    /// Pattern brush for `dpi`, created on the first transparent paint and
    /// again only when [`checker_cell_px`] changes.
    fn checker_brush_for(dc: HDC, dpi: u32) -> Option<(HBRUSH, i32)> {
        let cell = checker_cell_px(dpi);
        let cached = with_app(|app| {
            app.checker.as_ref().and_then(|cached| {
                if cached.cell_px == cell && !cached.brush.is_invalid() {
                    Some(cached.brush)
                } else {
                    None
                }
            })
        });
        if let Some(brush) = cached {
            return Some((brush, cell));
        }
        let built = create_checker_brush(dc, cell)?;
        let previous = with_app_mut(|app| app.checker.replace(built));
        if let Some(previous) = previous {
            delete_checker_brush(previous);
        }
        let brush = with_app(|app| app.checker.as_ref().map(|cached| cached.brush))?;
        Some((brush, cell))
    }

    fn create_checker_brush(dc: HDC, cell: i32) -> Option<CheckerBrush> {
        let side = checker_pattern_side_px(cell)?;
        let mid_rects = checker_pattern_mid_rects(cell)?;
        if side <= 0 {
            return None;
        }
        unsafe {
            let mem = CreateCompatibleDC(dc);
            if mem.is_invalid() {
                return None;
            }
            let bitmap = CreateCompatibleBitmap(dc, side, side);
            if bitmap.is_invalid() {
                let _ = DeleteDC(mem);
                return None;
            }
            let previous = SelectObject(mem, bitmap);
            if previous.is_invalid() {
                let _ = DeleteObject(bitmap);
                let _ = DeleteDC(mem);
                return None;
            }
            fill_rect(
                mem,
                &RECT {
                    left: 0,
                    top: 0,
                    right: side,
                    bottom: side,
                },
                rgb_of(CHECKER_LIGHT),
            );
            for rect in mid_rects {
                fill_rect(
                    mem,
                    &RECT {
                        left: rect.left,
                        top: rect.top,
                        right: rect.right,
                        bottom: rect.bottom,
                    },
                    rgb_of(CHECKER_MID),
                );
            }
            let _ = SelectObject(mem, previous);
            let _ = DeleteDC(mem);
            let brush = CreatePatternBrush(bitmap);
            if brush.is_invalid() {
                let _ = DeleteObject(bitmap);
                return None;
            }
            Some(CheckerBrush {
                cell_px: cell,
                brush,
                bitmap,
            })
        }
    }

    fn discard_checker_brush() {
        if let Some(checker) = with_app_mut(|app| app.checker.take()) {
            delete_checker_brush(checker);
        }
    }

    fn delete_checker_brush(checker: CheckerBrush) {
        unsafe {
            // The brush references the bitmap. Delete the brush first.
            if !checker.brush.is_invalid() {
                let _ = DeleteObject(checker.brush);
            }
            if !checker.bitmap.is_invalid() {
                let _ = DeleteObject(checker.bitmap);
            }
        }
    }

    fn image_blend_source(dc: HDC, image: &Arc<DecodedImage>) -> Option<(HDC, i32, i32)> {
        let cached = with_app(|app| {
            app.image_blend.as_ref().and_then(|blend| {
                if Arc::ptr_eq(&blend.image, image) && !blend.mem.is_invalid() {
                    Some((blend.mem, blend.width, blend.height))
                } else {
                    None
                }
            })
        });
        if let Some(cached) = cached {
            return Some(cached);
        }
        let created = create_image_blend(dc, image)?;
        let previous = with_app_mut(|app| app.image_blend.replace(created));
        if let Some(previous) = previous {
            delete_image_blend(previous);
        }
        with_app(|app| {
            app.image_blend.as_ref().and_then(|blend| {
                if Arc::ptr_eq(&blend.image, image) && !blend.mem.is_invalid() {
                    Some((blend.mem, blend.width, blend.height))
                } else {
                    None
                }
            })
        })
    }

    fn create_image_blend(dc: HDC, image: &Arc<DecodedImage>) -> Option<ImageBlend> {
        let src_w = i32::try_from(image.width).ok()?;
        let src_h = i32::try_from(image.height).ok()?;
        if src_w <= 0 || src_h <= 0 {
            return None;
        }
        let nbytes = (src_w as usize)
            .checked_mul(src_h as usize)?
            .checked_mul(4)?;
        if image.bgra.len() < nbytes {
            return None;
        }
        unsafe {
            let mem = CreateCompatibleDC(dc);
            if mem.is_invalid() {
                return None;
            }
            let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
            let mut bmi = BITMAPINFO::default();
            bmi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
            bmi.bmiHeader.biWidth = src_w;
            bmi.bmiHeader.biHeight = src_h.saturating_neg();
            bmi.bmiHeader.biPlanes = 1;
            bmi.bmiHeader.biBitCount = 32;
            bmi.bmiHeader.biCompression = BI_RGB.0;
            let dib = match CreateDIBSection(
                mem,
                &bmi,
                DIB_RGB_COLORS,
                &mut bits,
                HANDLE::default(),
                0,
            ) {
                Ok(dib) if !dib.is_invalid() && !bits.is_null() => dib,
                Ok(dib) => {
                    if !dib.is_invalid() {
                        let _ = DeleteObject(dib);
                    }
                    let _ = DeleteDC(mem);
                    return None;
                }
                Err(_) => {
                    let _ = DeleteDC(mem);
                    return None;
                }
            };
            std::ptr::copy_nonoverlapping(image.bgra.as_ptr(), bits.cast::<u8>(), nbytes);
            let previous = SelectObject(mem, dib);
            if previous.is_invalid() {
                let _ = DeleteObject(dib);
                let _ = DeleteDC(mem);
                return None;
            }
            Some(ImageBlend {
                image: Arc::clone(image),
                mem,
                dib,
                previous,
                width: src_w,
                height: src_h,
            })
        }
    }

    fn release_image_blend() {
        if let Some(blend) = with_app_mut(|app| app.image_blend.take()) {
            delete_image_blend(blend);
        }
    }

    /// Drop the blend bitmap when `next` is not the image it was built for.
    /// `None` (text, Markdown, or a message) always drops it. The same `Arc`
    /// keeps the copy, so pan, zoom, and a refresh of that picture do not
    /// allocate it again.
    fn release_stale_image_blend(next: Option<&Arc<DecodedImage>>) {
        let stale = with_app(|app| {
            app.image_blend.as_ref().is_some_and(|blend| match next {
                Some(image) => !Arc::ptr_eq(&blend.image, image),
                None => true,
            })
        });
        if stale {
            release_image_blend();
        }
    }

    fn delete_image_blend(blend: ImageBlend) {
        unsafe {
            if !blend.mem.is_invalid() && !blend.previous.is_invalid() {
                let _ = SelectObject(blend.mem, blend.previous);
            }
            if !blend.dib.is_invalid() {
                let _ = DeleteObject(blend.dib);
            }
            if !blend.mem.is_invalid() {
                let _ = DeleteDC(blend.mem);
            }
        }
    }

    fn rgb_of(colour: spacepeek::Rgb) -> COLORREF {
        rgb(
            u32::from(colour.r),
            u32::from(colour.g),
            u32::from(colour.b),
        )
    }

    fn paint_message(dc: HDC, message: &str, area: RECT, font: HFONT) {
        let left = area.left;
        let right = area.right;
        let area_top = area.top;
        let area_h = (area.bottom - area.top).max(0);
        if right <= left || area_h <= 0 {
            return;
        }
        let mut wide: Vec<u16> = message.encode_utf16().collect();
        if wide.is_empty() {
            return;
        }
        let flags = DT_WORDBREAK | DT_NOPREFIX | DT_CENTER;
        let mut measure = RECT {
            left,
            top: area_top,
            right,
            bottom: area_top + area_h,
        };
        unsafe {
            let previous = if font.0.is_null() {
                HGDIOBJ::default()
            } else {
                SelectObject(dc, font)
            };
            let _ = SetBkMode(dc, TRANSPARENT);
            let _ = SetTextColor(dc, rgb(32, 32, 32));
            let _ = DrawTextW(dc, &mut wide, &mut measure, flags | DT_CALCRECT);
            let text_h = (measure.bottom - measure.top).max(0);
            let mut draw = if text_h >= area_h {
                RECT {
                    left,
                    top: area_top,
                    right,
                    bottom: area_top + area_h,
                }
            } else {
                let top = area_top + (area_h - text_h) / 2;
                RECT {
                    left,
                    top,
                    right,
                    bottom: top + text_h,
                }
            };
            let _ = DrawTextW(dc, &mut wide, &mut draw, flags);
            if !previous.is_invalid() {
                let _ = SelectObject(dc, previous);
            }
        }
    }

    /// Text stays where `paint_message` put it. The icon uses leftover space
    /// above that block so a late bitmap cannot move the words.
    ///
    /// `origin_x` / `origin_y` map DC-local layout into client coordinates for
    /// invalidation. Direct paints pass 0, 0. A memory-DC body paint passes
    /// the body's client origin.
    fn paint_reserved_shell_icon(
        hwnd: HWND,
        dc: HDC,
        message: &str,
        area: RECT,
        snap: &PaintSnap,
        origin_x: i32,
        origin_y: i32,
    ) {
        let area_w = (area.right - area.left).max(0);
        let text_h = measure_message_height(dc, message, area_w, snap.header_font);
        let dpi = dpi_for_anchor(hwnd);
        let body = PxRect {
            left: area.left,
            top: area.top,
            right: area.right,
            bottom: area.bottom,
        };
        let layout = layout_shell_icon_message(
            body,
            text_h,
            shell_icon_px(dpi),
            shell_icon_gap_px(dpi),
            shell_icon_min_px(dpi),
        );
        let client_icon = layout.icon.map(|rect| PxRect {
            left: rect.left.saturating_add(origin_x),
            top: rect.top.saturating_add(origin_y),
            right: rect.right.saturating_add(origin_x),
            bottom: rect.bottom.saturating_add(origin_y),
        });
        with_app_mut(|app| app.shell_icon.last_icon_rect = client_icon);
        if let (Some(dest), Some(pixels)) = (layout.icon, snap.shell_icon.as_deref()) {
            paint_shell_icon(dc, pixels, dest);
        }
    }

    fn measure_message_height(dc: HDC, message: &str, width: i32, font: HFONT) -> i32 {
        if width <= 0 || message.is_empty() {
            return 0;
        }
        let mut wide: Vec<u16> = message.encode_utf16().collect();
        let mut measure = RECT {
            left: 0,
            top: 0,
            right: width,
            bottom: 0,
        };
        let flags = DT_WORDBREAK | DT_NOPREFIX | DT_CENTER | DT_CALCRECT;
        unsafe {
            let previous = if font.0.is_null() {
                HGDIOBJ::default()
            } else {
                SelectObject(dc, font)
            };
            let _ = DrawTextW(dc, &mut wide, &mut measure, flags);
            if !previous.is_invalid() {
                let _ = SelectObject(dc, previous);
            }
        }
        (measure.bottom - measure.top).max(0)
    }

    fn paint_shell_icon(dc: HDC, pixels: &ShellIconPixels, dest: PxRect) {
        let dest_w = dest.width();
        let dest_h = dest.height();
        let src_w = pixels.width;
        let src_h = pixels.height;
        if dest_w <= 0 || dest_h <= 0 || src_w <= 0 || src_h <= 0 {
            return;
        }
        let expected = match (src_w as usize).checked_mul(src_h as usize) {
            Some(pixels_n) => match pixels_n.checked_mul(4) {
                Some(bytes) => bytes,
                None => return,
            },
            None => return,
        };
        if pixels.bgra.len() < expected {
            return;
        }
        let mem = unsafe { CreateCompatibleDC(dc) };
        if mem.is_invalid() {
            return;
        }
        let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
        let mut bmi = BITMAPINFO::default();
        bmi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        bmi.bmiHeader.biWidth = src_w;
        bmi.bmiHeader.biHeight = src_h.saturating_neg();
        bmi.bmiHeader.biPlanes = 1;
        bmi.bmiHeader.biBitCount = 32;
        bmi.bmiHeader.biCompression = BI_RGB.0;
        let dib =
            unsafe { CreateDIBSection(mem, &bmi, DIB_RGB_COLORS, &mut bits, HANDLE::default(), 0) };
        let Ok(dib) = dib else {
            unsafe {
                let _ = DeleteDC(mem);
            }
            return;
        };
        if bits.is_null() {
            unsafe {
                let _ = DeleteObject(dib);
                let _ = DeleteDC(mem);
            }
            return;
        }
        unsafe {
            std::ptr::copy_nonoverlapping(pixels.bgra.as_ptr(), bits.cast::<u8>(), expected);
        }
        let previous = unsafe { SelectObject(mem, dib) };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        unsafe {
            let _ = AlphaBlend(
                dc, dest.left, dest.top, dest_w, dest_h, mem, 0, 0, src_w, src_h, blend,
            );
        }
        if !previous.is_invalid() {
            unsafe {
                let _ = SelectObject(mem, previous);
            }
        }
        unsafe {
            let _ = DeleteObject(dib);
            let _ = DeleteDC(mem);
        }
    }

    fn draw_text(
        dc: HDC,
        text: &str,
        rect: &mut RECT,
        format: DRAW_TEXT_FORMAT,
        font: HFONT,
        color: COLORREF,
    ) {
        if text.is_empty() || rect.right <= rect.left || rect.bottom <= rect.top {
            return;
        }
        let mut wide: Vec<u16> = text.encode_utf16().collect();
        unsafe {
            let previous = if font.0.is_null() {
                HGDIOBJ::default()
            } else {
                SelectObject(dc, font)
            };
            let _ = SetBkMode(dc, TRANSPARENT);
            let _ = SetTextColor(dc, color);
            let _ = DrawTextW(dc, &mut wide, rect, format);
            if !previous.is_invalid() {
                let _ = SelectObject(dc, previous);
            }
        }
    }

    /// Light grey pill behind the ×. Darker than the header (`243`) and not
    /// the Windows red close button.
    fn paint_close_hover(dc: HDC, button: RECT, dpi: u32) {
        let inset = spacepeek::geometry::scale_for_dpi(4, dpi).max(1);
        let rect = RECT {
            left: button.left.saturating_add(inset),
            top: button.top.saturating_add(inset),
            right: button.right.saturating_sub(inset),
            bottom: button.bottom.saturating_sub(inset),
        };
        let radius = spacepeek::geometry::scale_for_dpi(6, dpi).max(1);
        fill_round_rect(dc, &rect, radius.saturating_mul(2), rgb(220, 220, 220));
    }

    fn fill_round_rect(dc: HDC, rect: &RECT, ellipse: i32, color: COLORREF) {
        if rect.right <= rect.left || rect.bottom <= rect.top {
            return;
        }
        let ellipse = ellipse.max(1);
        unsafe {
            let brush = CreateSolidBrush(color);
            if brush.is_invalid() {
                return;
            }
            let pen = CreatePen(PS_SOLID, 1, color);
            if pen.is_invalid() {
                let _ = DeleteObject(brush);
                return;
            }
            let old_brush = SelectObject(dc, brush);
            let old_pen = SelectObject(dc, pen);
            let _ = RoundRect(
                dc,
                rect.left,
                rect.top,
                rect.right,
                rect.bottom,
                ellipse,
                ellipse,
            );
            if !old_brush.is_invalid() {
                let _ = SelectObject(dc, old_brush);
            }
            if !old_pen.is_invalid() {
                let _ = SelectObject(dc, old_pen);
            }
            let _ = DeleteObject(brush);
            let _ = DeleteObject(pen);
        }
    }

    fn fill_rect(dc: HDC, rect: &RECT, color: COLORREF) {
        if rect.right <= rect.left || rect.bottom <= rect.top {
            return;
        }
        unsafe {
            let brush = CreateSolidBrush(color);
            if brush.is_invalid() {
                return;
            }
            let _ = FillRect(dc, rect, brush);
            let _ = DeleteObject(brush);
        }
    }

    fn rgb(r: u32, g: u32, b: u32) -> COLORREF {
        COLORREF(r | (g << 8) | (b << 16))
    }

    fn force_foreground(hwnd: HWND) {
        if hwnd.0.is_null() {
            return;
        }
        // Attach to the current foreground thread, not the target. When the
        // target is our preview it lives on this thread, so attaching to it
        // never runs and the foreground lock refuses SetForegroundWindow.
        let _attach = ForegroundAttach::to_current_foreground();
        unsafe {
            let _ = BringWindowToTop(hwnd);
            SetLastError(ERROR_SUCCESS);
            if !SetForegroundWindow(hwnd).as_bool() {
                let err = GetLastError().0;
                debug_log(&format!(
                    "Spacepeek: SetForegroundWindow failed (win32 {err})\n"
                ));
            }
            let _ = SetFocus(hwnd);
        }
    }

    /// Attaches this thread to the thread that owns the current foreground
    /// window, and detaches on drop so a later failure cannot leave them joined.
    struct ForegroundAttach {
        current: u32,
        foreground: u32,
        attached: bool,
    }

    impl ForegroundAttach {
        fn to_current_foreground() -> Self {
            unsafe {
                let foreground_hwnd = GetForegroundWindow();
                let foreground = if foreground_hwnd.0.is_null() {
                    0
                } else {
                    GetWindowThreadProcessId(foreground_hwnd, None)
                };
                let current = GetCurrentThreadId();
                let attached = foreground != 0
                    && foreground != current
                    && AttachThreadInput(current, foreground, true).as_bool();
                Self {
                    current,
                    foreground,
                    attached,
                }
            }
        }
    }

    impl Drop for ForegroundAttach {
        fn drop(&mut self) {
            if self.attached {
                unsafe {
                    let _ = AttachThreadInput(self.current, self.foreground, false);
                }
            }
        }
    }

    fn debug_log(text: &str) {
        let wide = utf16(text);
        unsafe {
            OutputDebugStringW(PCWSTR(wide.as_ptr()));
        }
    }

    unsafe fn selected_path_for(surface: ShellSurface, foreground: HWND) -> Option<PathBuf> {
        match surface {
            ShellSurface::Desktop => selected_desktop_path(),
            ShellSurface::Explorer | ShellSurface::Other => selected_explorer_path(foreground),
            ShellSurface::Dialog => selected_dialog_path(foreground, focus_hwnd(foreground)),
        }
    }

    /// Folder from the address breadcrumb, name from UI Automation, joined here.
    /// Any miss (virtual folder, no selection, ambiguous hidden extension,
    /// access denied) is [`None`]. The caller puts Space back when nothing
    /// is open yet.
    unsafe fn selected_dialog_path(dialog: HWND, focus: HWND) -> Option<PathBuf> {
        let text = dialog_address_text(dialog)?;
        let folder = folder_from_address_text(&text)?;
        let name = dialog_selected_name(dialog, focus)?;
        resolve_dialog_item(&folder, &name)
    }

    fn dialog_address_text(dialog: HWND) -> Option<String> {
        if dialog.0.is_null() {
            return None;
        }
        let mut hit = BreadcrumbHit {
            hwnd: HWND::default(),
        };
        unsafe {
            let _ = EnumChildWindows(
                dialog,
                Some(find_breadcrumb),
                LPARAM(&mut hit as *mut BreadcrumbHit as isize),
            );
        }
        if hit.hwnd.0.is_null() {
            return None;
        }
        window_text(hit.hwnd)
    }

    struct BreadcrumbHit {
        hwnd: HWND,
    }

    unsafe extern "system" fn find_breadcrumb(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let hit = &mut *(lparam.0 as *mut BreadcrumbHit);
        if class_eq(hwnd, CLASS_TOOLBAR) {
            let parent = GetParent(hwnd).unwrap_or_default();
            if class_eq(parent, CLASS_BREADCRUMB_PARENT) {
                hit.hwnd = hwnd;
                return BOOL(0);
            }
        }
        BOOL(1)
    }

    fn window_text(hwnd: HWND) -> Option<String> {
        if hwnd.0.is_null() {
            return None;
        }
        let reported = unsafe { GetWindowTextLengthW(hwnd) };
        if reported <= 0 {
            return None;
        }
        // `GetWindowTextW` also writes a NUL. A caption that does not fit is
        // rejected so a chopped path cannot be treated as the folder.
        let needed = (reported as usize).saturating_add(1);
        if needed > ADDRESS_TEXT_CAP {
            return None;
        }
        let mut buf = vec![0u16; needed];
        let n = unsafe { GetWindowTextW(hwnd, &mut buf) };
        if n <= 0 {
            return None;
        }
        let n = (n as usize).min(buf.len());
        let text = String::from_utf16_lossy(&buf[..n]);
        if text.is_empty() {
            None
        } else {
            Some(text)
        }
    }

    /// Cached on the UI thread. The first common-file-dialog resolution creates
    /// it. Explorer and the desktop never call this.
    fn dialog_automation() -> Option<IUIAutomation> {
        if let Some(existing) = with_app(|app| app.uia.clone()) {
            return Some(existing);
        }
        let created: IUIAutomation =
            unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok()? };
        if let Ok(newer) = created.cast::<IUIAutomation2>() {
            unsafe {
                let _ = newer.SetConnectionTimeout(UIA_CONNECTION_TIMEOUT_MS);
                let _ = newer.SetTransactionTimeout(UIA_TRANSACTION_TIMEOUT_MS);
            }
        }
        with_app_mut(|app| {
            if app.uia.is_none() {
                app.uia = Some(created.clone());
            }
            app.uia.clone()
        })
    }

    fn release_dialog_automation() {
        if APP.load(Ordering::Acquire).is_null() {
            return;
        }
        with_app_mut(|app| {
            app.uia = None;
        });
    }

    enum FocusedDialogItem {
        /// Not a selected list item in this dialog. Try the focus window.
        Skip,
        /// The focused list item was accepted. [`None`] is an empty name.
        Name(Option<String>),
    }

    unsafe fn dialog_selected_name(dialog: HWND, focus: HWND) -> Option<String> {
        let uia = dialog_automation()?;
        let dialog_pid = window_process_id(dialog)?;
        match focused_dialog_item(&uia, dialog_pid) {
            FocusedDialogItem::Name(name) => name,
            FocusedDialogItem::Skip => selection_name_from_focus(&uia, focus),
        }
    }

    fn window_process_id(hwnd: HWND) -> Option<u32> {
        if hwnd.0.is_null() {
            return None;
        }
        let mut pid = 0u32;
        let thread = unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
        if thread == 0 || pid == 0 {
            None
        } else {
            Some(pid)
        }
    }

    unsafe fn focused_dialog_item(uia: &IUIAutomation, dialog_pid: u32) -> FocusedDialogItem {
        let Ok(element) = uia.GetFocusedElement() else {
            return FocusedDialogItem::Skip;
        };
        if element.as_raw().is_null() {
            return FocusedDialogItem::Skip;
        }
        let Ok(control) = element.CurrentControlType() else {
            return FocusedDialogItem::Skip;
        };
        if control != UIA_ListItemControlTypeId {
            return FocusedDialogItem::Skip;
        }
        if selection_item_selected(&element) != Some(true) {
            return FocusedDialogItem::Skip;
        }
        let Ok(pid) = element.CurrentProcessId() else {
            return FocusedDialogItem::Skip;
        };
        if pid != dialog_pid as i32 {
            return FocusedDialogItem::Skip;
        }
        FocusedDialogItem::Name(element_name(&element))
    }

    unsafe fn selection_name_from_focus(uia: &IUIAutomation, focus: HWND) -> Option<String> {
        if focus.0.is_null() {
            return None;
        }
        let root = uia.ElementFromHandle(focus).ok()?;
        if root.as_raw().is_null() {
            return None;
        }
        let container = selection_container(uia, &root)?;
        let pattern = container
            .GetCurrentPatternAs::<IUIAutomationSelectionPattern>(UIA_SelectionPatternId)
            .ok()?;
        let items = pattern.GetCurrentSelection().ok()?;
        let len = items.Length().ok()?;
        if len <= 0 {
            return None;
        }
        let first = items.GetElement(0).ok()?;
        if first.as_raw().is_null() {
            return None;
        }
        element_name(&first)
    }

    unsafe fn selection_container(
        uia: &IUIAutomation,
        root: &IUIAutomationElement,
    ) -> Option<IUIAutomationElement> {
        if supports_selection(root) {
            return Some(root.clone());
        }
        let value = VARIANT::from(UIA_ListControlTypeId.0);
        let condition = uia
            .CreatePropertyCondition(UIA_ControlTypePropertyId, &value)
            .ok()?;
        let found = root.FindFirst(TreeScope_Descendants, &condition).ok()?;
        if found.as_raw().is_null() || !supports_selection(&found) {
            None
        } else {
            Some(found)
        }
    }

    unsafe fn supports_selection(element: &IUIAutomationElement) -> bool {
        element
            .GetCurrentPatternAs::<IUIAutomationSelectionPattern>(UIA_SelectionPatternId)
            .is_ok()
    }

    unsafe fn selection_item_selected(element: &IUIAutomationElement) -> Option<bool> {
        let pattern = element
            .GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(UIA_SelectionItemPatternId)
            .ok()?;
        Some(pattern.CurrentIsSelected().ok()?.as_bool())
    }

    unsafe fn element_name(element: &IUIAutomationElement) -> Option<String> {
        let name: BSTR = element.CurrentName().ok()?;
        if name.is_empty() {
            return None;
        }
        let text = String::from_utf16_lossy(name.as_wide());
        if text.is_empty() {
            None
        } else {
            Some(text)
        }
    }

    /// Desktop selection via `IShellWindows::FindWindowSW(CSIDL_DESKTOP)`.
    /// Only called when the origin is the desktop, so Explorer Space still
    /// walks `IShellWindows` by HWND and never pays for this lookup.
    unsafe fn selected_desktop_path() -> Option<PathBuf> {
        let shell: IShellWindows = CoCreateInstance(&ShellWindows, None, CLSCTX_ALL).ok()?;
        let loc = VARIANT::from(CSIDL_DESKTOP as i32);
        let root = VARIANT::default();
        let mut hwnd = 0i32;
        let dispatch = shell
            .FindWindowSW(&loc, &root, SWC_DESKTOP, &mut hwnd, SWFO_NEEDDISPATCH)
            .ok()?;
        let provider: IServiceProvider = dispatch.cast().ok()?;
        let browser: IShellBrowser = provider.QueryService(&SID_STopLevelBrowser).ok()?;
        path_from_browser(&browser)
    }

    unsafe fn selected_explorer_path(foreground: HWND) -> Option<PathBuf> {
        if foreground.0.is_null() {
            return None;
        }
        let shell: IShellWindows = CoCreateInstance(&ShellWindows, None, CLSCTX_ALL).ok()?;
        let count = shell.Count().ok()?;
        // Windows 11 tabs share the top-level HWND, so the first `IShellWindows`
        // match can be a background tab. The active tab is the first
        // `ShellTabWindowClass` child. No such child means older Explorer.
        let active_tab = active_tab_hwnd(foreground);
        let tabs = !active_tab.0.is_null();
        let mut first_match = None;
        for index in 0..count {
            let Some(web) = web_browser_at(&shell, index) else {
                continue;
            };
            let Ok(hwnd) = web.HWND() else {
                continue;
            };
            if !same_hwnd(hwnd.0, foreground) {
                continue;
            }
            if first_match.is_none() {
                first_match = Some(web.clone());
            }
            if !tabs {
                return path_from_web(&web);
            }
            let Some(browser) = top_level_browser(&web) else {
                continue;
            };
            let Ok(tab) = browser_tab_hwnd(&browser) else {
                continue;
            };
            if tab == active_tab {
                if let Some(path) = path_from_browser(&browser) {
                    return Some(path);
                }
                return path_from_automation(&web);
            }
        }
        if let Some(web) = first_match {
            // Fallback in case IOleWindow::GetWindow does not return the ShellTabWindowClass HWND on some Explorer build.
            return path_from_web(&web);
        }
        None
    }

    fn active_tab_hwnd(foreground: HWND) -> HWND {
        unsafe {
            FindWindowExW(foreground, None, w!("ShellTabWindowClass"), None).unwrap_or_default()
        }
    }

    unsafe fn web_browser_at(shell: &IShellWindows, index: i32) -> Option<IWebBrowser2> {
        let index = VARIANT::from(index);
        let dispatch = shell.Item(&index).ok()?;
        dispatch.cast().ok()
    }

    unsafe fn path_from_web(web: &IWebBrowser2) -> Option<PathBuf> {
        if let Some(browser) = top_level_browser(web) {
            if let Some(path) = path_from_browser(&browser) {
                return Some(path);
            }
        }
        path_from_automation(web)
    }

    unsafe fn top_level_browser(web: &IWebBrowser2) -> Option<IShellBrowser> {
        let provider: IServiceProvider = web.cast().ok()?;
        provider.QueryService(&SID_STopLevelBrowser).ok()
    }

    unsafe fn browser_tab_hwnd(browser: &IShellBrowser) -> windows::core::Result<HWND> {
        let ole = browser.cast::<IOleWindow>()?;
        ole.GetWindow()
    }

    unsafe fn path_from_browser(browser: &IShellBrowser) -> Option<PathBuf> {
        let view = browser.QueryActiveShellView().ok()?;
        path_from_view(&view)
    }

    fn same_hwnd(shell_hwnd: isize, foreground: HWND) -> bool {
        if shell_hwnd == 0 || foreground.0.is_null() {
            return false;
        }
        shell_hwnd == foreground.0 as isize || shell_hwnd as i32 == foreground.0 as isize as i32
    }

    unsafe fn path_from_view(view: &IShellView) -> Option<PathBuf> {
        let folder_view: IFolderView = view.cast().ok()?;
        // Ctrl+click leaves the focus rectangle on an item after deselecting it.
        // An empty selection is not a file to preview.
        let count = folder_view.ItemCount(SVGIO_SELECTION).ok()?;
        if count <= 0 {
            return None;
        }
        let (focused, focused_is_selected) = focused_candidate(&folder_view);
        let first_selected = if focused.is_some() && focused_is_selected {
            None
        } else {
            first_selection_path(&folder_view)
        };
        choose_selected(focused, focused_is_selected, first_selected)
    }

    unsafe fn focused_candidate(folder_view: &IFolderView) -> (Option<PathBuf>, bool) {
        let Ok(index) = folder_view.GetFocusedItem() else {
            return (None, false);
        };
        if index < 0 {
            return (None, false);
        }
        let Ok(pidl) = folder_view.Item(index) else {
            return (None, false);
        };
        if pidl.is_null() {
            return (None, false);
        }
        let selected = pidl_is_selected(folder_view, pidl);
        let path = if selected {
            path_from_pidl(folder_view, pidl)
        } else {
            None
        };
        ILFree(Some(pidl));
        (path, selected)
    }

    unsafe fn pidl_is_selected(folder_view: &IFolderView, pidl: *const ITEMIDLIST) -> bool {
        let Ok(view) = folder_view.cast::<IFolderView2>() else {
            return false;
        };
        match view.GetSelectionState(pidl) {
            Ok(state) => (state & (SVSI_SELECT.0 as u32)) != 0,
            Err(_) => false,
        }
    }

    unsafe fn first_selection_path(folder_view: &IFolderView) -> Option<PathBuf> {
        let items: IEnumIDList = folder_view.Items(SVGIO_SELECTION).ok()?;
        let mut pidl: *mut ITEMIDLIST = std::ptr::null_mut();
        let mut fetched = 0u32;
        let hr = items.Next(std::slice::from_mut(&mut pidl), Some(&mut fetched));
        if hr.is_ok() && fetched > 0 && !pidl.is_null() {
            let path = path_from_pidl(folder_view, pidl);
            ILFree(Some(pidl));
            path
        } else {
            if !pidl.is_null() {
                ILFree(Some(pidl));
            }
            None
        }
    }

    unsafe fn path_from_pidl(folder_view: &IFolderView, pidl: *mut ITEMIDLIST) -> Option<PathBuf> {
        if pidl.is_null() {
            return None;
        }
        let folder: IShellFolder = folder_view.GetFolder().ok()?;
        let item: IShellItem = SHCreateItemWithParent(None, &folder, pidl).ok()?;
        let name = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        if name.is_null() {
            return None;
        }
        let path = path_from_wide(name.as_wide());
        CoTaskMemFree(Some(name.0 as *const _));
        path
    }

    fn path_from_wide(wide: &[u16]) -> Option<PathBuf> {
        if wide.is_empty() {
            None
        } else {
            Some(PathBuf::from(OsString::from_wide(wide)))
        }
    }

    unsafe fn path_from_automation(web: &IWebBrowser2) -> Option<PathBuf> {
        let document = web.Document().ok()?;
        let dual: IShellFolderViewDual = document.cast().ok()?;
        let items = dual.SelectedItems().ok()?;
        let count = items.Count().ok()?;
        if count <= 0 {
            return None;
        }
        let first_selected = folder_item_at(&items, 0);
        let focused = dual
            .FocusedItem()
            .ok()
            .and_then(|item| folder_item_path(&item));
        let focused_is_selected = match &focused {
            Some(path) => selection_contains_path(&items, count, path),
            None => false,
        };
        choose_selected(focused, focused_is_selected, first_selected)
    }

    unsafe fn folder_item_at(items: &FolderItems, index: i32) -> Option<PathBuf> {
        let index = VARIANT::from(index);
        let item = items.Item(&index).ok()?;
        folder_item_path(&item)
    }

    unsafe fn selection_contains_path(items: &FolderItems, count: i32, path: &Path) -> bool {
        for index in 0..count {
            let variant = VARIANT::from(index);
            let Ok(item) = items.Item(&variant) else {
                continue;
            };
            if folder_item_path(&item).as_deref() == Some(path) {
                return true;
            }
        }
        false
    }

    unsafe fn folder_item_path(item: &FolderItem) -> Option<PathBuf> {
        let bstr = item.Path().ok()?;
        path_from_wide(bstr.as_wide())
    }

    fn register_class(
        instance: HINSTANCE,
        name: &str,
        style: WNDCLASS_STYLES,
    ) -> windows::core::Result<()> {
        let wide = utf16(name);
        let (small, large) = with_app(|app| (app.small_icon, app.large_icon));
        unsafe {
            let cursor = LoadCursorW(HINSTANCE::default(), IDC_ARROW)?;
            let brush = GetSysColorBrush(COLOR_WINDOW);
            // `hIconSm` is not on `WNDCLASSW`. Both sizes are set here so a
            // window created a moment later already has the Spacepeek icon.
            let class = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                style,
                lpfnWndProc: Some(wndproc),
                cbClsExtra: 0,
                cbWndExtra: 0,
                hInstance: instance,
                hIcon: large,
                hCursor: cursor,
                hbrBackground: brush,
                lpszMenuName: PCWSTR::null(),
                lpszClassName: PCWSTR(wide.as_ptr()),
                hIconSm: small,
            };
            if RegisterClassExW(&class) == 0 {
                return Err(windows::core::Error::from_win32());
            }
        }
        if name == PREVIEW_CLASS {
            with_app_mut(|app| {
                app.preview_class_small = small;
                app.preview_class_large = large;
            });
        }
        Ok(())
    }

    fn create_message_window(instance: HINSTANCE) -> windows::core::Result<HWND> {
        // A message-only window (`HWND_MESSAGE`) does not receive the broadcast
        // `TaskbarCreated` message, and `FindWindowW` (used by `--quit`) does not
        // see it. This top-level window is never shown.
        let class_name = utf16(MESSAGE_CLASS);
        let title = utf16("Spacepeek");
        unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW,
                PCWSTR(class_name.as_ptr()),
                PCWSTR(title.as_ptr()),
                WS_POPUP,
                0,
                0,
                0,
                0,
                HWND::default(),
                HMENU::default(),
                instance,
                None,
            )
        }
    }

    /// Monospace faces for text previews, in preference order. GDI substitutes
    /// when a face is missing, so the created font is kept only when its actual
    /// face name matches. `WM_DPICHANGED` recreates this through `swap_fonts`.
    const TEXT_FACES: [&str; 2] = ["Cascadia Mono", "Consolas"];

    fn create_ui_font(dpi: u32) -> HFONT {
        let height = -scaled_font_height(dpi);
        // FIXED_PITCH | FF_MODERN asks for a monospace substitute if the face is missing.
        let pitch = u32::from(FIXED_PITCH.0) | u32::from(FF_MODERN.0);
        let mut fallback = HFONT::default();
        for face in TEXT_FACES {
            let font = create_named_font(height, FW_NORMAL.0 as i32, pitch, face);
            if font.0.is_null() {
                continue;
            }
            if font_face_name(font).is_some_and(|actual| actual.eq_ignore_ascii_case(face)) {
                discard_font(fallback);
                return font;
            }
            if fallback.0.is_null() {
                fallback = font;
            } else {
                discard_font(font);
            }
        }
        fallback
    }

    fn create_named_font(height: i32, weight: i32, pitch: u32, face: &str) -> HFONT {
        let face = utf16(face);
        unsafe {
            CreateFontW(
                height,
                0,
                0,
                0,
                weight,
                0,
                0,
                0,
                u32::from(DEFAULT_CHARSET.0),
                0,
                0,
                u32::from(CLEARTYPE_QUALITY.0),
                pitch,
                PCWSTR(face.as_ptr()),
            )
        }
    }

    fn font_face_name(font: HFONT) -> Option<String> {
        unsafe {
            let dc = GetDC(HWND::default());
            if dc.is_invalid() {
                return None;
            }
            let previous = SelectObject(dc, font);
            let mut buf = [0u16; 64];
            let copied = GetTextFaceW(dc, Some(&mut buf));
            if !previous.is_invalid() {
                let _ = SelectObject(dc, previous);
            }
            let _ = ReleaseDC(HWND::default(), dc);
            if copied <= 1 {
                return None;
            }
            let len = usize::try_from(copied).unwrap_or(0).saturating_sub(1);
            let len = len.min(buf.len());
            String::from_utf16(&buf[..len]).ok()
        }
    }

    struct UiFonts {
        edit: HFONT,
        header: HFONT,
        detail: HFONT,
    }

    fn swap_fonts(dpi: u32) -> (UiFonts, StaleFonts) {
        let dpi = effective_dpi(dpi);
        with_app_mut(|app| {
            if app.font_dpi == dpi
                && !app.font.0.is_null()
                && !app.header_font.0.is_null()
                && !app.detail_font.0.is_null()
            {
                return (
                    UiFonts {
                        edit: app.font,
                        header: app.header_font,
                        detail: app.detail_font,
                    },
                    StaleFonts(UiFonts {
                        edit: HFONT::default(),
                        header: HFONT::default(),
                        detail: HFONT::default(),
                    }),
                );
            }
            let edit = create_ui_font(dpi);
            let ui_pitch = u32::from(VARIABLE_PITCH.0) | u32::from(FF_SWISS.0);
            let header = create_named_font(
                -scaled_header_font(dpi),
                FW_SEMIBOLD.0 as i32,
                ui_pitch,
                "Segoe UI",
            );
            let detail = create_named_font(
                -scaled_detail_font(dpi),
                FW_NORMAL.0 as i32,
                ui_pitch,
                "Segoe UI",
            );
            let stale_edit = replace_font(&mut app.font, edit);
            let stale_header = replace_font(&mut app.header_font, header);
            let stale_detail = replace_font(&mut app.detail_font, detail);
            if !app.font.0.is_null() && !app.header_font.0.is_null() && !app.detail_font.0.is_null()
            {
                app.font_dpi = dpi;
            }
            (
                UiFonts {
                    edit: app.font,
                    header: app.header_font,
                    detail: app.detail_font,
                },
                StaleFonts(UiFonts {
                    edit: stale_edit,
                    header: stale_header,
                    detail: stale_detail,
                }),
            )
        })
    }

    fn replace_font(slot: &mut HFONT, next: HFONT) -> HFONT {
        if next.0.is_null() {
            HFONT::default()
        } else {
            std::mem::replace(slot, next)
        }
    }

    fn apply_font(edit: HWND, font: HFONT) {
        if edit.0.is_null() || font.0.is_null() {
            return;
        }
        unsafe {
            let _ = SendMessageW(edit, WM_SETFONT, WPARAM(font.0 as usize), LPARAM(1));
        }
    }

    fn discard_font(font: HFONT) {
        if font.0.is_null() {
            return;
        }
        unsafe {
            let _ = DeleteObject(font);
        }
    }

    fn discard_current_font() {
        let (edit, header, detail) = with_app_mut(|app| {
            app.font_dpi = 0;
            (
                std::mem::take(&mut app.font),
                std::mem::take(&mut app.header_font),
                std::mem::take(&mut app.detail_font),
            )
        });
        discard_font(edit);
        discard_font(header);
        discard_font(detail);
    }

    /// Deletes fonts the window no longer uses. Drop runs after the new fonts
    /// have been selected into the controls.
    struct StaleFonts(UiFonts);

    impl Drop for StaleFonts {
        fn drop(&mut self) {
            discard_font(self.0.edit);
            discard_font(self.0.header);
            discard_font(self.0.detail);
        }
    }

    fn begin_shutdown(hwnd: HWND) {
        if SHUTTING_DOWN.swap(true, Ordering::AcqRel) {
            return;
        }
        with_app_mut(|app| {
            let _ = app.cancel.generate();
            app.state = PreviewState::Hidden;
            publish_session(
                &app.state,
                app.explorer_hwnd,
                app.desktop_host_hwnd,
                app.origin_dialog,
            );
        });
        sync_watch_timer();
        hide_preview(false);
        release_image_blend();
        discard_checker_brush();
        discard_current_font();
        remove_tray_icon(hwnd);
        unsafe {
            let _ = DestroyWindow(hwnd);
        }
        discard_icons();
    }

    fn register_taskbar_created() {
        let msg = unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) };
        TASKBAR_CREATED.store(msg, Ordering::Release);
    }

    fn add_tray_icon(hwnd: HWND) -> bool {
        unsafe {
            let mut data = tray_icon_data(hwnd);
            if !Shell_NotifyIconW(NIM_ADD, &data).as_bool() {
                let _ = Shell_NotifyIconW(NIM_DELETE, &data);
                if !Shell_NotifyIconW(NIM_ADD, &data).as_bool() {
                    debug_log("Spacepeek: notification icon was not added\n");
                    return false;
                }
            }
            data.Anonymous.uVersion = NOTIFYICON_VERSION_4;
            let version4 = Shell_NotifyIconW(NIM_SETVERSION, &data).as_bool();
            TRAY_V4.store(version4, Ordering::Release);
            if !version4 {
                debug_log("Spacepeek: notification icon version was not set\n");
            }
            true
        }
    }

    /// After the hook is installed and [`add_tray_icon`] has succeeded.
    /// One HKCU query. The DWORD is written only when `Shell_NotifyIconW`
    /// reports success, so a failed balloon can be tried on a later launch.
    fn maybe_show_first_run_balloon(hwnd: HWND) {
        if hwnd.0.is_null() {
            return;
        }
        if !should_show_first_run_balloon(read_first_run_flag()) {
            return;
        }
        if !show_first_run_balloon(hwnd) {
            debug_log("Spacepeek: first-run notification was not shown\n");
            return;
        }
        if !write_first_run_flag() {
            debug_log("Spacepeek: first-run flag was not saved\n");
        }
    }

    fn show_first_run_balloon(hwnd: HWND) -> bool {
        let mut data = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: TRAY_ID,
            uFlags: NIF_INFO,
            dwInfoFlags: NIIF_INFO,
            ..NOTIFYICONDATAW::default()
        };
        // Vista and later often ignore this. Ten seconds is the modest fallback.
        data.Anonymous.uTimeout = BALLOON_TIMEOUT_MS;
        if !copy_utf16_z(&mut data.szInfoTitle, BALLOON_TITLE)
            || !copy_utf16_z(&mut data.szInfo, BALLOON_BODY)
        {
            return false;
        }
        unsafe { Shell_NotifyIconW(NIM_MODIFY, &data).as_bool() }
    }

    /// `HKCU\Software\Spacepeek\FirstRunBalloonShown` when it is a DWORD.
    /// Does not create the key. `None` when it is missing or not a DWORD.
    fn read_first_run_flag() -> Option<u32> {
        let subkey = utf16(FIRST_RUN_SUBKEY);
        let name = utf16(FIRST_RUN_VALUE_NAME);
        unsafe {
            let mut key = HKEY::default();
            if RegOpenKeyExW(
                HKEY_CURRENT_USER,
                PCWSTR(subkey.as_ptr()),
                0,
                KEY_QUERY_VALUE,
                &mut key,
            ) != ERROR_SUCCESS
            {
                return None;
            }
            let mut raw = [0u8; 4];
            let mut size = raw.len() as u32;
            let mut kind = REG_NONE;
            let status = RegQueryValueExW(
                key,
                PCWSTR(name.as_ptr()),
                None,
                Some(&mut kind),
                Some(raw.as_mut_ptr()),
                Some(&mut size),
            );
            let _ = RegCloseKey(key);
            interpret_dword_flag(
                status == ERROR_SUCCESS,
                kind == REG_DWORD,
                size,
                u32::from_le_bytes(raw),
            )
        }
    }

    /// Create `HKCU\Software\Spacepeek` if needed and set the one DWORD.
    /// Nothing else is written, and nothing is written under HKLM.
    fn write_first_run_flag() -> bool {
        let subkey = utf16(FIRST_RUN_SUBKEY);
        let name = utf16(FIRST_RUN_VALUE_NAME);
        let raw = FIRST_RUN_SHOWN.to_le_bytes();
        unsafe {
            let mut key = HKEY::default();
            if RegCreateKeyExW(
                HKEY_CURRENT_USER,
                PCWSTR(subkey.as_ptr()),
                0,
                PCWSTR::null(),
                REG_OPTION_NON_VOLATILE,
                KEY_SET_VALUE,
                None,
                &mut key,
                None,
            ) != ERROR_SUCCESS
            {
                return false;
            }
            let status = RegSetValueExW(key, PCWSTR(name.as_ptr()), 0, REG_DWORD, Some(&raw));
            let _ = RegCloseKey(key);
            status == ERROR_SUCCESS
        }
    }

    fn remove_tray_icon(hwnd: HWND) {
        if hwnd.0.is_null() {
            return;
        }
        unsafe {
            let data = NOTIFYICONDATAW {
                cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
                hWnd: hwnd,
                uID: TRAY_ID,
                ..NOTIFYICONDATAW::default()
            };
            let _ = Shell_NotifyIconW(NIM_DELETE, &data);
        }
    }

    fn tray_icon_data(hwnd: HWND) -> NOTIFYICONDATAW {
        let mut data = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: TRAY_ID,
            uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP,
            uCallbackMessage: WM_SPACEPEEK_TRAY,
            ..NOTIFYICONDATAW::default()
        };
        data.hIcon = with_app(|app| app.small_icon);
        write_wide_z(&mut data.szTip, "Spacepeek");
        data
    }

    /// Point `hwnd`'s class and window icons at the pair currently stored.
    /// Does not load and does not destroy. The class change applies to every
    /// window of that class.
    fn set_window_icons(hwnd: HWND) {
        if hwnd.0.is_null() {
            return;
        }
        let (small, large) = with_app(|app| (app.small_icon, app.large_icon));
        unsafe {
            if !large.is_invalid() {
                let _ = SetClassLongPtrW(hwnd, GCLP_HICON, large.0 as isize);
                let _ = SendMessageW(
                    hwnd,
                    WM_SETICON,
                    WPARAM(ICON_BIG as usize),
                    LPARAM(large.0 as isize),
                );
            }
            if !small.is_invalid() {
                let _ = SetClassLongPtrW(hwnd, GCLP_HICONSM, small.0 as isize);
                let _ = SendMessageW(
                    hwnd,
                    WM_SETICON,
                    WPARAM(ICON_SMALL as usize),
                    LPARAM(small.0 as isize),
                );
                let _ = SendMessageW(
                    hwnd,
                    WM_SETICON,
                    WPARAM(ICON_SMALL2 as usize),
                    LPARAM(small.0 as isize),
                );
            }
        }
    }

    /// Point the preview class at the current pair. The returned handles are
    /// what the class used before. The caller destroys them if nothing else
    /// still stores them. Two calls with the same handle must destroy once.
    fn retarget_preview_class(hwnd: HWND) -> (HICON, HICON) {
        let previous = with_app_mut(|app| {
            let previous = (app.preview_class_small, app.preview_class_large);
            app.preview_class_small = app.small_icon;
            app.preview_class_large = app.large_icon;
            previous
        });
        set_window_icons(hwnd);
        previous
    }

    /// Reload when `dpi` is not the one already loaded. Two loader calls
    /// (small and large), then the message window, the preview window when
    /// it exists, and the tray. No file I/O: the image is already mapped
    /// in the executable.
    fn refresh_icons(dpi: u32) {
        let dpi = effective_dpi(dpi);
        let (instance, ready) = with_app(|app| {
            let ready =
                app.icon_dpi == dpi && !app.small_icon.is_invalid() && !app.large_icon.is_invalid();
            (app.instance, ready)
        });
        if ready {
            return;
        }
        let Some((small, large)) = load_icon_pair(instance, dpi) else {
            debug_log("Spacepeek: icon resource was not loaded\n");
            return;
        };
        let (msg, preview, old_small, old_large) = with_app_mut(|app| {
            let old_small = std::mem::replace(&mut app.small_icon, small);
            let old_large = std::mem::replace(&mut app.large_icon, large);
            app.icon_dpi = dpi;
            (app.msg_hwnd, app.preview_hwnd, old_small, old_large)
        });
        set_window_icons(msg);
        let previous = if preview.0.is_null() {
            (HICON::default(), HICON::default())
        } else {
            retarget_preview_class(preview)
        };
        // Tray learns the new icon before the old handle is destroyed.
        update_tray_icon(msg);
        drop_unique(&[old_small, old_large, previous.0, previous.1]);
    }

    fn load_icon_pair(instance: HINSTANCE, dpi: u32) -> Option<(HICON, HICON)> {
        let small = load_scaled_icon(instance, small_icon_px(dpi));
        let large = load_scaled_icon(instance, large_icon_px(dpi));
        if small.is_invalid() || large.is_invalid() {
            destroy_icon(small);
            destroy_icon(large);
            None
        } else {
            Some((small, large))
        }
    }

    /// Resource id 1. `LoadIconWithScaleDown` owns the returned icon, so it
    /// is destroyed on replace. `LoadImageW` is the same contract when
    /// comctl32 6 does not answer.
    fn load_scaled_icon(instance: HINSTANCE, px: i32) -> HICON {
        let name = embedded_icon_name();
        unsafe {
            match LoadIconWithScaleDown(instance, name, px, px) {
                Ok(icon) if !icon.is_invalid() => icon,
                _ => load_image_icon(instance, name, px),
            }
        }
    }

    fn load_image_icon(instance: HINSTANCE, name: PCWSTR, px: i32) -> HICON {
        unsafe {
            match LoadImageW(instance, name, IMAGE_ICON, px, px, IMAGE_FLAGS(0)) {
                Ok(handle) if !handle.0.is_null() => HICON(handle.0),
                _ => HICON::default(),
            }
        }
    }

    fn embedded_icon_name() -> PCWSTR {
        PCWSTR(std::ptr::without_provenance(usize::from(ICON_RESOURCE_ID)))
    }

    fn update_tray_icon(hwnd: HWND) {
        if hwnd.0.is_null() {
            return;
        }
        let small = with_app(|app| app.small_icon);
        if small.is_invalid() {
            return;
        }
        let mut data = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: TRAY_ID,
            uFlags: NIF_ICON,
            ..NOTIFYICONDATAW::default()
        };
        data.hIcon = small;
        let updated = unsafe { Shell_NotifyIconW(NIM_MODIFY, &data).as_bool() };
        if !updated {
            debug_log("Spacepeek: notification icon was not updated\n");
        }
    }

    /// Destroy each handle once, and only when the app no longer stores it.
    /// A handle still named by the preview class, or by the current pair,
    /// stays alive. Repeated entries in `icons` are destroyed at most once.
    fn drop_unique(icons: &[HICON]) {
        let mut seen = [HICON::default(); 4];
        for &icon in icons {
            if icon.is_invalid() || seen.contains(&icon) {
                continue;
            }
            let live = with_app(|app| {
                icon == app.small_icon
                    || icon == app.large_icon
                    || icon == app.preview_class_small
                    || icon == app.preview_class_large
            });
            if !live {
                destroy_icon(icon);
            }
            if let Some(slot) = seen.iter_mut().find(|slot| slot.is_invalid()) {
                *slot = icon;
            }
        }
    }

    fn destroy_icon(icon: HICON) {
        if icon.is_invalid() {
            return;
        }
        unsafe {
            let _ = DestroyIcon(icon);
        }
    }

    fn discard_icons() {
        let icons = with_app_mut(|app| {
            app.icon_dpi = 0;
            [
                std::mem::take(&mut app.small_icon),
                std::mem::take(&mut app.large_icon),
                std::mem::take(&mut app.preview_class_small),
                std::mem::take(&mut app.preview_class_large),
            ]
        });
        let mut destroyed = [HICON::default(); 4];
        for icon in icons {
            if icon.is_invalid() || destroyed.contains(&icon) {
                continue;
            }
            destroy_icon(icon);
            if let Some(slot) = destroyed.iter_mut().find(|slot| slot.is_invalid()) {
                *slot = icon;
            }
        }
    }

    fn write_wide_z(dst: &mut [u16], text: &str) {
        let max = dst.len().saturating_sub(1);
        for (slot, unit) in dst.iter_mut().zip(text.encode_utf16().take(max)) {
            *slot = unit;
        }
    }

    fn on_tray_message(hwnd: HWND, wparam: WPARAM, lparam: LPARAM) {
        let event = (lparam.0 as u32) & 0xffff;
        let version4 = TRAY_V4.load(Ordering::Acquire);
        if !tray_event_opens_menu(event, version4) {
            return;
        }
        let (x, y) = if version4 {
            // `GET_X_LPARAM` / `GET_Y_LPARAM` of wParam under NOTIFYICON_VERSION_4.
            lparam_xy(wparam.0)
        } else {
            cursor_pos()
        };
        show_exit_menu(hwnd, x, y);
    }

    fn tray_event_opens_menu(event: u32, version4: bool) -> bool {
        if version4 {
            // Version 4 also delivers the raw button-up messages. Handling both
            // opens the menu twice. `NIN_SELECT` is a left click; `WM_CONTEXTMENU`
            // is a right click and the keyboard menu key.
            event == WM_CONTEXTMENU || event == NIN_SELECT || event == NIN_KEYSELECT
        } else {
            event == WM_RBUTTONUP || event == WM_LBUTTONUP || event == WM_CONTEXTMENU
        }
    }

    fn lparam_xy(value: usize) -> (i32, i32) {
        let packed = value as u32;
        let x = packed as i16 as i32;
        let y = (packed >> 16) as i16 as i32;
        (x, y)
    }

    fn cursor_pos() -> (i32, i32) {
        let mut pt = POINT::default();
        if unsafe { GetCursorPos(&mut pt).is_ok() } {
            (pt.x, pt.y)
        } else {
            (0, 0)
        }
    }

    fn show_exit_menu(hwnd: HWND, x: i32, y: i32) {
        unsafe {
            let Ok(menu) = CreatePopupMenu() else {
                return;
            };
            if AppendMenuW(menu, MF_STRING, CMD_EXIT, w!("Exit Spacepeek")).is_err() {
                let _ = DestroyMenu(menu);
                return;
            }
            // The menu will not dismiss on an outside click unless this window
            // is foreground. `WM_NULL` is the documented task switch afterwards.
            let _ = SetForegroundWindow(hwnd);
            let selected = TrackPopupMenu(
                menu,
                TPM_RIGHTBUTTON | TPM_RETURNCMD | TPM_NONOTIFY,
                x,
                y,
                0,
                hwnd,
                None,
            );
            let _ = PostMessageW(hwnd, WM_NULL, WPARAM(0), LPARAM(0));
            let _ = DestroyMenu(menu);
            if selected.0 == CMD_EXIT as i32 {
                let _ = PostMessageW(hwnd, WM_CLOSE, WPARAM(0), LPARAM(0));
            }
        }
    }

    fn set_text(hwnd: HWND, text: &str) {
        if hwnd.0.is_null() {
            return;
        }
        let wide = utf16(text);
        unsafe {
            let _ = SetWindowTextW(hwnd, PCWSTR(wide.as_ptr()));
        }
    }

    fn utf16(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }
}
