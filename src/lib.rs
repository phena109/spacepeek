/// Build version string.
///
/// Taken from `SPACEPEEK_BUILD_VERSION` when that environment variable is set
/// to a non-empty value at compile time, otherwise from `CARGO_PKG_VERSION`.
pub const VERSION: &str = env!("SPACEPEEK_VERSION");

pub mod balloon;
pub mod checkerboard;
pub mod chrome;
pub mod cli;
pub mod dialog;
pub mod geometry;
pub mod icon;
pub mod image_preview;
pub mod image_view;
pub mod keys;
pub mod listing;
pub mod markdown;
pub mod pdf;
#[cfg(windows)]
pub mod pdf_win;
pub mod preview;
pub mod selection;
pub mod shell_icon;
pub mod state;
pub mod svg;
pub mod svg_zoom;
pub mod zip_cd;

pub use balloon::{
    copy_utf16_z, interpret_dword_flag, should_show_first_run_balloon, BALLOON_BODY,
    BALLOON_TIMEOUT_MS, BALLOON_TITLE, FIRST_RUN_SHOWN, FIRST_RUN_SUBKEY, FIRST_RUN_VALUE_NAME,
};
pub use checkerboard::{
    checker_brush_origin, checker_cell_px, checker_color_at, checker_pattern_mid_rects,
    checker_pattern_side_px, checkerboard_bounds, premultiplied_bgra_over_white,
    premultiplied_rgba_to_bgra, premultiply_channel, show_checkerboard, straight_rgba_to_bgra,
    ImageOpacity, PixelPackError, PreviewSurface, Rgb, CHECKER_CELL_LOGICAL_PX, CHECKER_LIGHT,
    CHECKER_MID,
};
pub use chrome::{
    chrome_for_error, chrome_for_text, close_button_bounds, double_click_action, hit_test,
    min_physical_size, pointer_over_close, scaled_close_width, scaled_detail_font,
    scaled_header_font, scaled_header_height, scaled_header_pad, ChromeLayout, DoubleClickAction,
    HeaderText, HitZone, LogicalSize, Presented, SizeMemory, WindowKind,
};
pub use cli::{parse_command, Command};
pub use dialog::{
    folder_from_address_text, resolve_dialog_item, resolve_dialog_item_limited, DIALOG_DIR_SCAN_CAP,
};
pub use geometry::{
    center_anchored_size, effective_dpi, place_preview, preview_placement, scaled_font_height,
    scaled_preview_size, Placement, PxRect, PxSize, SizeGrip, LOGICAL_FONT_HEIGHT,
    LOGICAL_PREVIEW_HEIGHT, LOGICAL_PREVIEW_WIDTH,
};
pub use icon::{large_icon_px, small_icon_px, ICON_RESOURCE_ID};
pub use image_preview::{
    decode_image, fit_size, format_image_details, image_dest_rect, sniff_image, DecodedImage,
    ImageError, ImageFormat, ImageLimits,
};
pub use image_view::{
    apply_image_command, image_view_rect, pack_screen_point, reconcile_image_view,
    reset_for_new_image, unpack_screen_point, wheel_zoom_command, ImageCommand, ImageFrame,
    ImageView,
};
pub use keys::{
    classify_shell_surface, classify_typeahead_vk, decide_hook_key, esc_action, hook_key_from_vk,
    is_desktop_foreground_class, is_desktop_host_class, nav_reload_due, nav_reload_remaining,
    should_intercept_esc, should_intercept_space, typeahead_for_decision, typeahead_window_ms,
    wheel_scroll_dy, DesktopSelection, EscAction, EscQuery, FocusContext, HookContext,
    HookDecision, HookKey, KeyPhase, Modifiers, NavKey, RepeatFilter, ScrollHold, ScrollOp,
    SessionPhase, ShellSurface, TrackedKey, Typeahead, TypeaheadKey, ZoomHold, ZoomKey, ZoomOp,
    CLASS_CABINET, CLASS_DEF_VIEW, CLASS_DESKTOP_LIST, CLASS_DIALOG, CLASS_EDIT,
    CLASS_EXPLORER_LIST, CLASS_PREVIEW, CLASS_PROGMAN, CLASS_TASKBAR, CLASS_WORKERW,
    DESKTOP_LIST_TITLE, DESKTOP_SELECTION_TIMEOUT_MS, NAV_RELOAD_DELAY_MS,
};
pub use markdown::{
    document_to_rtf, escape_rtf, heading_half_points, is_markdown_path, parse_markdown,
    render_markdown, should_render_markdown, MdBlock, MdBlockKind, MdDocument, MdRun, MdStyle,
    MARKDOWN_MAX_BYTES, MARKDOWN_MAX_LINES,
};
pub use pdf::{
    classify_pdf_open_failure, contains_pdf_encrypt, extensionless_pdf, format_pdf_header,
    format_pdf_pages, gate_pdf_bitmap, gate_pdf_file, is_pdf_engine_unavailable, is_pdf_path,
    pack_bgra_rows, pdf_error_from_hresult, pdf_error_from_io, pdf_error_from_win32,
    pdf_job_decision, pdf_page_pixels, pdf_sample_alpha, preview_from_page, read_encrypt_probe,
    settle_pdf_job, sniff_pdf, step_pdf_view, PdfError, PdfGate, PdfJobDecision, PdfJobPhase,
    PdfJobSnap, PdfLimits, PdfPagePx, PdfSampleAlpha, PdfSettle, PdfTarget, PdfView, PdfViewEffect,
    PdfViewEvent, PDF_ENCRYPT_SCAN_WINDOW, PDF_MAX_FILE_BYTES, PDF_MAX_PIXELS, PDF_TIMEOUT,
};
pub use preview::{
    fallback_type_name, format_byte_size, format_compact_size, format_quick_info, format_size_line,
    format_truncation_notice, is_html_path, load_text_preview, message_with_quick_info,
    preview_error_from_pdf, preview_text, CancelToken, DeniedKind, Generation, Preview,
    PreviewError, PreviewLimits, QuickInfo, Truncation, DEFAULT_MAX_BYTES, HTML_SOURCE_STATUS,
    MAX_LINE_UTF16,
};
pub use selection::{
    choose_selected, is_selection_pointer_message, nonempty_path, should_reload_after_pointer,
    should_reload_after_shell_event, SelectionTarget,
};
pub use shell_icon::{
    accept_shell_icon_result, icon_inflight_timed_out, icon_mask_stride, icon_spawn_decision,
    layout_shell_icon_message, shell_icon_gap_px, shell_icon_min_px, shell_icon_pixel_size_ok,
    shell_icon_px, shell_icon_size_still_wanted, shell_image_list_id, should_fetch_shell_icon,
    should_keep_shell_icon_pixels, should_request_shell_icon, should_retry_icon_request,
    tick_elapsed_ms, IconSpawn, ShellIconLayout, ShellIconPixels, SHELL_ICON_TIMEOUT_MS,
    SHELL_ICON_WORKER_CAP,
};
pub use state::{
    gate_show, session_phase, step, Effect, Event, PreviewState, ShowGate, ShowOutcome,
};
pub use svg::{
    ensure_system_fonts, inflate_svgz, is_svg_path, render_svg, render_svg_at_size, sniff_svg,
    svg_output_size, svg_target_from_client, svg_target_from_opening, xml_element_depth, SvgError,
    SvgLimits, SvgOutputSize, SvgTarget, SVGZ_MAX_DECOMPRESSED_BYTES, SVG_LOADER_STACK,
    SVG_MAX_EMBEDDED_PIXELS, SVG_MAX_EMBEDDED_PIXELS_TOTAL, SVG_MAX_FILE_BYTES, SVG_MAX_NESTING,
    SVG_MAX_NODES, SVG_MAX_PIXELS, SVG_PARSE_BUDGET, SVG_SNIFF_BYTES,
};
pub use svg_zoom::{
    cap_svg_render_size, svg_display_pixels, svg_sharp_max_pixels, svg_zoom_plan, SvgZoomEffect,
    SvgZoomEvent, SvgZoomPlan, SvgZoomSession, SvgZoomSnap, SVG_ZOOM_SETTLE_MS,
};
