//! When a preview draws a transparency grid, and how that grid is shaped.
//!
//! The Windows paint path caches one pattern brush per cell size. This module
//! does not touch GDI. It decides whether the backdrop is used, how large the
//! squares are at a given DPI, and where the brush origin sits so the grid
//! stays aligned with the image.
//!
//! Alignment: squares are a fixed number of screen pixels (they do not grow
//! when the picture is zoomed). The top-left corner of the image destination
//! is the corner of a light square, and panning moves that corner with the
//! picture. The pattern is clipped to the destination, then to the preview
//! body, so it does not cover the header or the letterbox around the picture.
//!
//! GDI draws brush pixel `((client - origin) mod period)` at that client
//! pixel, so brush pixel `(0, 0)` lands on `(origin_x, origin_y)`.
//! [`checker_brush_origin`] returns the origin that puts that light corner
//! on the destination's top-left. The origin stays in `0..period`. A negative
//! origin is not used: the Win32 remainder of a negative is toward zero.
//! The cached bitmap is not rebuilt for that shift.

use crate::geometry::{effective_dpi, scale_for_dpi, PxRect};

/// Logical square size at 96 DPI. Physical size is [`checker_cell_px`].
pub const CHECKER_CELL_LOGICAL_PX: i32 = 8;

/// Light square. Close to white so the grid stays quiet on a light preview.
pub const CHECKER_LIGHT: Rgb = Rgb {
    r: 247,
    g: 247,
    b: 247,
};

/// Mid square. A short step down from [`CHECKER_LIGHT`], not the loud
/// white-and-`#ccc` pair used by browser devtools.
pub const CHECKER_MID: Rgb = Rgb {
    r: 228,
    g: 228,
    b: 228,
};

/// One 8-bit colour. The pattern brush is grey, so the channels match.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rgb {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

/// Which surface is on screen. Only an image preview may draw the grid.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreviewSurface {
    Image,
    Text,
    Markdown,
    Message,
}

/// Opacity decided once, when the bitmap is decoded or rasterised.
///
/// Paint must not scan pixels again. [`ImageOpacity::NoAlpha`] means the
/// source had no alpha channel, so the samples were not inspected.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageOpacity {
    /// No alpha channel. The alpha byte was not read.
    NoAlpha,
    /// An alpha channel was present and every sample was 255.
    FullyOpaque,
    /// At least one sample has alpha below 255.
    HasTransparency,
}

impl ImageOpacity {
    /// The backdrop is skipped. Opaque bitmaps, including a PDF page that
    /// was packed onto white, take this path.
    pub const fn skips_checkerboard(self) -> bool {
        !matches!(self, Self::HasTransparency)
    }
}

/// The bytes are not a whole number of pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PixelPackError;

/// Draw the grid for this surface and this once-computed opacity.
///
/// Text, Markdown, and the message view (unsupported file, empty file,
/// folder) never draw it. An image draws it only when a sample is actually
/// transparent.
pub fn show_checkerboard(surface: PreviewSurface, opacity: ImageOpacity) -> bool {
    matches!(surface, PreviewSurface::Image) && matches!(opacity, ImageOpacity::HasTransparency)
}

/// Square side in physical pixels. 8 at 96 DPI, 16 at 192 DPI.
///
/// A DPI of 0 is treated as 96. The result is at least 1.
pub fn checker_cell_px(dpi: u32) -> i32 {
    let scaled = scale_for_dpi(CHECKER_CELL_LOGICAL_PX, effective_dpi(dpi));
    if scaled <= 0 {
        1
    } else {
        scaled
    }
}

/// Side of the tiled pattern bitmap: two cells. `None` when that product
/// does not fit in `i32`.
pub fn checker_pattern_side_px(cell_px: i32) -> Option<i32> {
    normalized_cell(cell_px).checked_mul(2)
}

/// The two mid-grey squares in one tile, in bitmap pixels.
///
/// The tile is [`checker_pattern_side_px`] on a side. The other two squares,
/// including the top-left, are [`CHECKER_LIGHT`]. `None` when the tile does
/// not fit in `i32`.
pub fn checker_pattern_mid_rects(cell_px: i32) -> Option<[PxRect; 2]> {
    let cell = normalized_cell(cell_px);
    let side = cell.checked_mul(2)?;
    Some([
        PxRect {
            left: cell,
            top: 0,
            right: side,
            bottom: cell,
        },
        PxRect {
            left: 0,
            top: cell,
            right: cell,
            bottom: side,
        },
    ])
}

/// Colour of the square under a point `x` pixels right and `y` pixels down
/// from the image destination's top-left.
///
/// `(0, 0)` is [`CHECKER_LIGHT`]. The next square on either axis is
/// [`CHECKER_MID`]. Negative coordinates stay on the same grid, so a
/// destination that starts off the top or left of the window still lines up.
pub fn checker_color_at(x_in_dest: i32, y_in_dest: i32, cell_px: i32) -> Rgb {
    let cell = normalized_cell(cell_px);
    let parity = x_in_dest.div_euclid(cell) ^ y_in_dest.div_euclid(cell);
    if parity & 1 == 0 {
        CHECKER_LIGHT
    } else {
        CHECKER_MID
    }
}

/// `SetBrushOrgEx` point that pins brush pixel `(0, 0)` to
/// `(dest_left, dest_top)` in client coordinates.
///
/// GDI shows brush pixel `((client - origin) mod period)` at that client
/// pixel. `period` is two cells. Both components are in `0..period` when
/// the period fits in `i32`. A cell size that overflows yields `(0, 0)`.
pub fn checker_brush_origin(dest_left: i32, dest_top: i32, cell_px: i32) -> (i32, i32) {
    let Some(period) = checker_pattern_side_px(cell_px) else {
        return (0, 0);
    };
    if period <= 1 {
        return (0, 0);
    }
    (
        brush_phase(dest_left, period),
        brush_phase(dest_top, period),
    )
}

/// Where the pattern is filled: the image destination clipped to the body.
///
/// The header is not part of `body`, and the letterbox around the picture is
/// not part of `dest`, so neither receives the grid. `None` when the two
/// rectangles do not overlap.
pub fn checkerboard_bounds(body: PxRect, dest: PxRect) -> Option<PxRect> {
    let left = body.left.max(dest.left);
    let top = body.top.max(dest.top);
    let right = body.right.min(dest.right);
    let bottom = body.bottom.min(dest.bottom);
    if right <= left || bottom <= top {
        None
    } else {
        Some(PxRect {
            left,
            top,
            right,
            bottom,
        })
    }
}

/// Straight RGBA (R, G, B, A) to premultiplied BGRA, plus the opacity flag.
///
/// When `has_alpha_channel` is false the alpha byte is not read and every
/// stored alpha is 255. The result is [`ImageOpacity::NoAlpha`]. When the
/// channel exists, one pass records whether any sample is below 255 and
/// premultiplies those samples. An opaque sample is stored unchanged.
pub fn straight_rgba_to_bgra(
    rgba: &[u8],
    has_alpha_channel: bool,
) -> Result<(Vec<u8>, ImageOpacity), PixelPackError> {
    if rgba.len() % 4 != 0 {
        return Err(PixelPackError);
    }
    let mut bgra = Vec::with_capacity(rgba.len());
    if !has_alpha_channel {
        for px in rgba.chunks_exact(4) {
            bgra.extend_from_slice(&[px[2], px[1], px[0], 255]);
        }
        return Ok((bgra, ImageOpacity::NoAlpha));
    }
    let mut fully_opaque = true;
    for px in rgba.chunks_exact(4) {
        let alpha = px[3];
        if alpha != 255 {
            fully_opaque = false;
        }
        if alpha == 255 {
            bgra.extend_from_slice(&[px[2], px[1], px[0], 255]);
        } else {
            bgra.push(premultiply_channel(px[2], alpha));
            bgra.push(premultiply_channel(px[1], alpha));
            bgra.push(premultiply_channel(px[0], alpha));
            bgra.push(alpha);
        }
    }
    let opacity = if fully_opaque {
        ImageOpacity::FullyOpaque
    } else {
        ImageOpacity::HasTransparency
    };
    Ok((bgra, opacity))
}

/// Premultiplied RGBA (tiny-skia / resvg) to premultiplied BGRA.
///
/// Channels are not multiplied again. Alpha 0 stores zero RGB so a later
/// blend cannot add leftover colour. Every sample at 255 is
/// [`ImageOpacity::FullyOpaque`]; an empty buffer is too, because there is
/// no transparent sample.
pub fn premultiplied_rgba_to_bgra(rgba: &[u8]) -> Result<(Vec<u8>, ImageOpacity), PixelPackError> {
    if rgba.len() % 4 != 0 {
        return Err(PixelPackError);
    }
    let mut fully_opaque = true;
    let mut bgra = Vec::with_capacity(rgba.len());
    for px in rgba.chunks_exact(4) {
        let alpha = px[3];
        if alpha != 255 {
            fully_opaque = false;
        }
        if alpha == 0 {
            bgra.extend_from_slice(&[0, 0, 0, 0]);
        } else {
            bgra.extend_from_slice(&[px[2], px[1], px[0], alpha]);
        }
    }
    let opacity = if fully_opaque {
        ImageOpacity::FullyOpaque
    } else {
        ImageOpacity::HasTransparency
    };
    Ok((bgra, opacity))
}

/// `(channel * alpha + 127) / 255`. An opaque channel stays itself.
pub fn premultiply_channel(channel: u8, alpha: u8) -> u8 {
    let channel = u16::from(channel);
    let alpha = u16::from(alpha);
    ((channel * alpha + 127) / 255) as u8
}

/// Premultiplied BGRA composited over opaque white.
///
/// `StretchDIBits` ignores alpha, so a clear sample `(0, 0, 0, 0)` would
/// paint black. Over white a premultiplied channel is `channel + (255 - alpha)`,
/// the same mix the PDF pack uses. The result is opaque BGRA. A length that
/// is not a whole number of pixels, or a buffer that cannot be reserved, is
/// [`PixelPackError`].
pub fn premultiplied_bgra_over_white(bgra: &[u8]) -> Result<Vec<u8>, PixelPackError> {
    if bgra.len() % 4 != 0 {
        return Err(PixelPackError);
    }
    let mut out = Vec::new();
    if out.try_reserve_exact(bgra.len()).is_err() {
        return Err(PixelPackError);
    }
    for px in bgra.chunks_exact(4) {
        let inv = 255 - px[3];
        out.push(px[0].saturating_add(inv));
        out.push(px[1].saturating_add(inv));
        out.push(px[2].saturating_add(inv));
        out.push(255);
    }
    Ok(out)
}

fn normalized_cell(cell_px: i32) -> i32 {
    if cell_px <= 0 {
        1
    } else {
        cell_px
    }
}

/// `origin` such that `(dest - origin) ≡ 0 (mod period)` and `origin` is in
/// `0..period`. `period` is at least 2.
fn brush_phase(dest: i32, period: i32) -> i32 {
    dest.rem_euclid(period)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backdrop_follows_opacity_and_ignores_other_surfaces() {
        assert!(show_checkerboard(
            PreviewSurface::Image,
            ImageOpacity::HasTransparency
        ));
        assert!(!show_checkerboard(
            PreviewSurface::Image,
            ImageOpacity::NoAlpha
        ));
        assert!(!show_checkerboard(
            PreviewSurface::Image,
            ImageOpacity::FullyOpaque
        ));
        for surface in [
            PreviewSurface::Text,
            PreviewSurface::Markdown,
            PreviewSurface::Message,
        ] {
            assert!(!show_checkerboard(surface, ImageOpacity::HasTransparency));
            assert!(!show_checkerboard(surface, ImageOpacity::NoAlpha));
            assert!(!show_checkerboard(surface, ImageOpacity::FullyOpaque));
        }
        // A PDF page is packed opaque. The flag skips the grid.
        assert!(ImageOpacity::FullyOpaque.skips_checkerboard());
        assert!(ImageOpacity::NoAlpha.skips_checkerboard());
        assert!(!ImageOpacity::HasTransparency.skips_checkerboard());
    }

    #[test]
    fn cell_size_scales_from_8_logical_pixels() {
        assert_eq!(CHECKER_CELL_LOGICAL_PX, 8);
        assert_eq!(checker_cell_px(96), 8);
        assert_eq!(checker_cell_px(192), 16);
        assert_eq!(checker_cell_px(0), 8);
        // 8 * 120 / 96 rounds half down via MulDiv: (960 + 48) / 96 = 10.
        assert_eq!(checker_cell_px(120), 10);
        assert!(checker_cell_px(u32::MAX) >= 1);
    }

    #[test]
    fn colours_are_a_quiet_grey_pair() {
        for colour in [CHECKER_LIGHT, CHECKER_MID] {
            assert_eq!(colour.r, colour.g);
            assert_eq!(colour.g, colour.b);
            assert!(colour.r >= 220, "{}", colour.r);
        }
        let gap = CHECKER_LIGHT.r - CHECKER_MID.r;
        assert!((8..=24).contains(&gap), "{gap}");
        assert_ne!(CHECKER_LIGHT, CHECKER_MID);
    }

    #[test]
    fn pattern_tile_matches_the_colour_helper() {
        let cell = 8;
        let side = checker_pattern_side_px(cell).unwrap();
        assert_eq!(side, 16);
        let mid = checker_pattern_mid_rects(cell).unwrap();
        assert_eq!(
            mid[0],
            PxRect {
                left: cell,
                top: 0,
                right: side,
                bottom: cell,
            }
        );
        assert_eq!(
            mid[1],
            PxRect {
                left: 0,
                top: cell,
                right: cell,
                bottom: side,
            }
        );
        for y in 0..side {
            for x in 0..side {
                let in_mid = mid.iter().any(|rect| {
                    x >= rect.left && x < rect.right && y >= rect.top && y < rect.bottom
                });
                let colour = checker_color_at(x, y, cell);
                if in_mid {
                    assert_eq!(colour, CHECKER_MID, "{x},{y}");
                } else {
                    assert_eq!(colour, CHECKER_LIGHT, "{x},{y}");
                }
            }
        }
        assert_eq!(checker_color_at(0, 0, cell), CHECKER_LIGHT);
        assert_eq!(checker_color_at(cell, 0, cell), CHECKER_MID);
        assert_eq!(checker_color_at(0, cell, cell), CHECKER_MID);
        assert_eq!(checker_color_at(cell, cell, cell), CHECKER_LIGHT);
        // The pixel just outside the destination, on the left, is the previous square.
        assert_eq!(checker_color_at(-1, 0, cell), CHECKER_MID);
        assert_eq!(checker_color_at(0, -1, cell), CHECKER_MID);
        assert!(checker_pattern_side_px(0).is_some());
        assert!(checker_pattern_mid_rects(-4).is_some());
        assert_eq!(checker_color_at(0, 0, 0), CHECKER_LIGHT);
    }

    #[test]
    fn brush_origin_pins_the_light_corner_to_the_image() {
        let cell = 8;
        let period = i64::from(checker_pattern_side_px(cell).unwrap());
        let samples = [-40, -1, 0, 1, 7, 8, 15, 16, 100, i32::MIN, i32::MAX];
        for dest_left in samples {
            for dest_top in [-8, 0, 3, 20, i32::MIN, i32::MAX] {
                let (ox, oy) = checker_brush_origin(dest_left, dest_top, cell);
                assert!((0..period).contains(&i64::from(ox)), "{ox}");
                assert!((0..period).contains(&i64::from(oy)), "{oy}");
                // Brush pixel at `client` is `(client - origin) mod period`.
                let mapped_x = i64::from(dest_left) - i64::from(ox);
                let mapped_y = i64::from(dest_top) - i64::from(oy);
                assert_eq!(mapped_x.rem_euclid(period), 0, "left {dest_left}");
                assert_eq!(mapped_y.rem_euclid(period), 0, "top {dest_top}");
                if let Some(into) = dest_left.checked_add(cell) {
                    let px = (i64::from(into) - i64::from(ox)).rem_euclid(period);
                    assert_eq!(px, i64::from(cell));
                    assert_eq!(
                        checker_color_at(i32::try_from(px).unwrap(), 0, cell),
                        CHECKER_MID
                    );
                }
            }
        }
        assert_eq!(checker_brush_origin(0, 0, 8), (0, 0));
        assert_eq!(checker_brush_origin(1, 0, 8), (1, 0));
        assert_eq!(checker_brush_origin(-1, 4, 8), (15, 4));
        // A cell that cannot form a tile does not invent a phase.
        assert_eq!(checker_brush_origin(3, 4, i32::MAX), (0, 0));
    }

    #[test]
    fn bounds_are_the_dest_clipped_to_the_body() {
        let body = PxRect {
            left: 0,
            top: 40,
            right: 400,
            bottom: 300,
        };
        let inside = PxRect {
            left: 20,
            top: 60,
            right: 220,
            bottom: 260,
        };
        assert_eq!(checkerboard_bounds(body, inside), Some(inside));
        // Zoomed past the header and the right edge. The header row is not filled.
        let zoomed = PxRect {
            left: -30,
            top: 10,
            right: 500,
            bottom: 280,
        };
        assert_eq!(
            checkerboard_bounds(body, zoomed),
            Some(PxRect {
                left: 0,
                top: 40,
                right: 400,
                bottom: 280,
            })
        );
        let above = PxRect {
            left: 0,
            top: 0,
            right: 100,
            bottom: 40,
        };
        assert_eq!(checkerboard_bounds(body, above), None);
        let empty = PxRect {
            left: 10,
            top: 10,
            right: 10,
            bottom: 20,
        };
        assert_eq!(checkerboard_bounds(body, empty), None);
        assert_eq!(checkerboard_bounds(empty, inside), None);
    }

    #[test]
    fn straight_pixels_skip_the_scan_when_there_is_no_alpha() {
        // Alpha byte is 0, but the source format has no alpha channel.
        let (bgra, opacity) = straight_rgba_to_bgra(&[10, 20, 30, 0, 1, 2, 3, 0], false).unwrap();
        assert_eq!(opacity, ImageOpacity::NoAlpha);
        assert!(opacity.skips_checkerboard());
        assert_eq!(bgra, vec![30, 20, 10, 255, 3, 2, 1, 255]);
    }

    #[test]
    fn straight_opaque_alpha_is_flagged_without_darkening() {
        let (bgra, opacity) = straight_rgba_to_bgra(&[10, 20, 30, 255], true).unwrap();
        assert_eq!(opacity, ImageOpacity::FullyOpaque);
        assert_eq!(bgra, vec![30, 20, 10, 255]);
        let (empty, opacity) = straight_rgba_to_bgra(&[], true).unwrap();
        assert_eq!(opacity, ImageOpacity::FullyOpaque);
        assert!(empty.is_empty());
    }

    #[test]
    fn straight_transparency_is_premultiplied_once() {
        // Opaque blue, clear blue, blue at alpha 128.
        let rgba = [
            0, 0, 255, 255, //
            0, 0, 255, 0, //
            0, 0, 255, 128, //
        ];
        let (bgra, opacity) = straight_rgba_to_bgra(&rgba, true).unwrap();
        assert_eq!(opacity, ImageOpacity::HasTransparency);
        assert!(!opacity.skips_checkerboard());
        assert_eq!(premultiply_channel(255, 128), 128);
        assert_eq!(bgra, vec![255, 0, 0, 255, 0, 0, 0, 0, 128, 0, 0, 128]);
        assert_eq!(straight_rgba_to_bgra(&[1, 2, 3], true), Err(PixelPackError));
        assert_eq!(
            straight_rgba_to_bgra(&[1, 2, 3], false),
            Err(PixelPackError)
        );
    }

    #[test]
    fn premultiplied_pixmap_keeps_coverage_and_clears_empty_pixels() {
        let (opaque, opacity) = premultiplied_rgba_to_bgra(&[10, 20, 30, 255]).unwrap();
        assert_eq!(opacity, ImageOpacity::FullyOpaque);
        assert_eq!(opaque, vec![30, 20, 10, 255]);
        // Stored colour is already multiplied. Do not multiply again.
        // Leftover RGB on a clear pixel is dropped.
        let (mixed, opacity) = premultiplied_rgba_to_bgra(&[0, 0, 128, 128, 9, 8, 7, 0]).unwrap();
        assert_eq!(opacity, ImageOpacity::HasTransparency);
        assert_eq!(mixed, vec![128, 0, 0, 128, 0, 0, 0, 0]);
        let (empty, opacity) = premultiplied_rgba_to_bgra(&[]).unwrap();
        assert_eq!(opacity, ImageOpacity::FullyOpaque);
        assert!(empty.is_empty());
        assert_eq!(premultiplied_rgba_to_bgra(&[1, 2, 3]), Err(PixelPackError));
    }

    #[test]
    fn premultiplied_over_white_keeps_opaque_and_lifts_clear_pixels() {
        // Opaque blue, clear, blue at alpha 128 (premultiplied B = 128).
        let src = [255, 0, 0, 255, 0, 0, 0, 0, 128, 0, 0, 128];
        let flat = premultiplied_bgra_over_white(&src).unwrap();
        assert_eq!(
            flat,
            vec![255, 0, 0, 255, 255, 255, 255, 255, 255, 127, 127, 255]
        );
        assert!(flat.chunks_exact(4).all(|px| px[3] == 255));
        assert_eq!(
            premultiplied_bgra_over_white(&[1, 2, 3]),
            Err(PixelPackError)
        );
        assert_eq!(
            premultiplied_bgra_over_white(&[]).unwrap(),
            Vec::<u8>::new()
        );
    }
}
