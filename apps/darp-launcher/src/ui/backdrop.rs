//! What lies under the widgets, drawn once per window size and layout into an
//! off-screen bitmap: the background picture covering the window under its
//! tint (or the purple gradient of `background` when there is no picture),
//! the left column, and the glass boxes' shadows and Play's glow.

use windows::Win32::Graphics::Direct2D::Common::{
    D2D_SIZE_U, D2D1_ALPHA_MODE_IGNORE, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR, D2D1_BITMAP_PROPERTIES,
    D2D1_COMPATIBLE_RENDER_TARGET_OPTIONS_NONE, ID2D1Bitmap, ID2D1DeviceContext, ID2D1RenderTarget,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::core::{Interface, Result};

use super::d2d::{Brushes, Painter, color, d2d_rect};
use super::picture::{self, Image};
use super::theme as t;
use super::{RectF, background, widgets};

/// What a backdrop was drawn for: the client size, the unit, and the parts
/// of the layout it shows (`widgets::backdrop_parts`).
#[derive(Clone, Debug, PartialEq)]
pub(super) struct BackdropKey {
    pub(super) w: u32,
    pub(super) h: u32,
    pub(super) u: f32,
    pub(super) parts: Vec<(widgets::WidgetId, RectF)>,
}

/// The backdrop drawn into an off-screen bitmap of the window's size, made
/// with (and usable on) the window's target; `None` when that fails.
pub(super) fn backdrop(
    window: &Painter,
    picture: Option<(&ID2D1Bitmap, (u32, u32))>,
    widgets: &[widgets::Widget],
    client: RectF,
) -> Option<ID2D1Bitmap> {
    unsafe {
        let layer = window
            .rt
            .CreateCompatibleRenderTarget(
                None,
                None,
                None,
                D2D1_COMPATIBLE_RENDER_TARGET_OPTIONS_NONE,
            )
            .ok()?;
        let dc = layer.cast::<ID2D1DeviceContext>().ok();
        let brushes = Brushes::default();
        layer.BeginDraw();
        layer.Clear(Some(&color(t::rgb(t::BG_END))));
        draw_backdrop(
            &Painter {
                rt: &layer,
                dc: dc.as_ref(),
                text: window.text,
                brushes: &brushes,
                logos: window.logos,
                u: window.u,
                px: window.px,
            },
            picture,
            widgets,
            client,
        );
        layer.EndDraw(None, None).ok()?;
        layer.GetBitmap().ok()
    }
}

/// What lies under the widgets: the picture covering the window under its
/// tint, or without it the purple gradient; then the column, the glass
/// boxes' shadows and Play's glow (`widgets::draw_backdrop`).
pub(super) fn draw_backdrop(
    p: &Painter,
    picture: Option<(&ID2D1Bitmap, (u32, u32))>,
    widgets: &[widgets::Widget],
    client: RectF,
) {
    match picture {
        Some((bitmap, (iw, ih))) => {
            p.bitmap(bitmap, picture::cover_rect(iw as f32, ih as f32, client));
            let stops = t::TINT_STOPS.map(|(at, alpha)| (at, t::rgba(t::TINT, alpha)));
            p.gradient_across(client, &stops);
        }
        None => {
            let (w, h) = (client.w as u32, client.h as u32);
            if let Ok(bitmap) = gradient_bitmap(p.rt, w, h) {
                unsafe {
                    p.rt.DrawBitmap(
                        &bitmap,
                        Some(&d2d_rect(client)),
                        1.0,
                        D2D1_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR,
                        None,
                    )
                };
            }
        }
    }
    widgets::draw_backdrop(p, widgets);
}

/// The fallback background (`background::pixels`) for a `w`×`h` client area.
fn gradient_bitmap(rt: &ID2D1RenderTarget, w: u32, h: u32) -> Result<ID2D1Bitmap> {
    let pixels = background::pixels(w, h);
    let props = D2D1_BITMAP_PROPERTIES {
        pixelFormat: D2D1_PIXEL_FORMAT {
            format: DXGI_FORMAT_B8G8R8A8_UNORM,
            alphaMode: D2D1_ALPHA_MODE_IGNORE,
        },
        dpiX: 96.0,
        dpiY: 96.0,
    };
    unsafe {
        rt.CreateBitmap(
            D2D_SIZE_U {
                width: w,
                height: h,
            },
            Some(pixels.as_ptr().cast()),
            w * 4,
            &props,
        )
    }
}

/// The decoded picture as a bitmap of `rt`.
pub(super) fn picture_bitmap(rt: &ID2D1RenderTarget, image: &Image) -> Result<ID2D1Bitmap> {
    let props = D2D1_BITMAP_PROPERTIES {
        pixelFormat: D2D1_PIXEL_FORMAT {
            format: DXGI_FORMAT_B8G8R8A8_UNORM,
            alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
        },
        dpiX: 96.0,
        dpiY: 96.0,
    };
    unsafe {
        rt.CreateBitmap(
            D2D_SIZE_U {
                width: image.width,
                height: image.height,
            },
            Some(image.pixels.as_ptr().cast()),
            image.width * 4,
            &props,
        )
    }
}
