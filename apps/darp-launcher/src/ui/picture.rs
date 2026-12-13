//! The background picture: Darp's own artwork (`assets/background.jpg`,
//! `assets/README.md`), built into the program, decoded once with WIC and
//! drawn to cover the window.

use windows::Win32::Foundation::E_INVALIDARG;
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppPBGRA, IWICImagingFactory,
    WICBitmapDitherTypeNone, WICBitmapPaletteTypeMedianCut, WICDecodeMetadataCacheOnDemand,
};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
    CoUninitialize,
};
use windows::core::{Error, Result};

use super::RectF;

/// The picture as built into the program: a 1672×941 sRGB JPEG.
pub static JPEG: &[u8] = include_bytes!("../../assets/background.jpg");

/// A decoded picture: premultiplied BGRA, rows top down, `width * 4` bytes
/// each.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

/// Decodes image file `bytes` (any format WIC reads) into [`Image`].
///
/// Starts COM on this thread for the call when it is not running yet (and
/// stops it again); every WIC object is released before that.
pub fn decode(bytes: &[u8]) -> Result<Image> {
    decode_limited(bytes, u32::MAX)
}

/// As [`decode`], refusing a picture wider or taller than `max_side`
/// pixels before its pixels are made (a picture the owner chose, R40); the
/// error's message gives its size.
pub fn decode_limited(bytes: &[u8], max_side: u32) -> Result<Image> {
    if bytes.is_empty() {
        return Err(Error::from(E_INVALIDARG));
    }
    // S_OK or S_FALSE: this call owes one CoUninitialize. RPC_E_CHANGED_MODE:
    // COM already runs here in the other model, which WIC also works in.
    let com = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok();
    let result = decode_with_com(bytes, max_side);
    if com {
        unsafe { CoUninitialize() };
    }
    result
}

fn decode_with_com(bytes: &[u8], max_side: u32) -> Result<Image> {
    unsafe {
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let stream = factory.CreateStream()?;
        // The stream reads `bytes` in place; it is released before they are.
        stream.InitializeFromMemory(bytes)?;
        let decoder = factory.CreateDecoderFromStream(
            &stream,
            std::ptr::null(),
            WICDecodeMetadataCacheOnDemand,
        )?;
        let frame = decoder.GetFrame(0)?;
        let (mut frame_w, mut frame_h) = (0u32, 0u32);
        frame.GetSize(&mut frame_w, &mut frame_h)?;
        if frame_w > max_side || frame_h > max_side {
            return Err(Error::new(
                E_INVALIDARG,
                format!(
                    "the picture is {frame_w} × {frame_h} pixels; at most {max_side} a side is taken"
                ),
            ));
        }
        let converter = factory.CreateFormatConverter()?;
        converter.Initialize(
            &frame,
            &GUID_WICPixelFormat32bppPBGRA,
            WICBitmapDitherTypeNone,
            None,
            0.0,
            WICBitmapPaletteTypeMedianCut,
        )?;
        let (mut width, mut height) = (0u32, 0u32);
        converter.GetSize(&mut width, &mut height)?;
        let stride = width
            .checked_mul(4)
            .ok_or_else(|| Error::from(E_INVALIDARG))?;
        let len = (stride as usize)
            .checked_mul(height as usize)
            .filter(|&n| n > 0)
            .ok_or_else(|| Error::from(E_INVALIDARG))?;
        let mut pixels = vec![0u8; len];
        converter.CopyPixels(std::ptr::null(), stride, &mut pixels)?;
        Ok(Image {
            width,
            height,
            pixels,
        })
    }
}

/// Where a `image_w`×`image_h` picture goes to cover `client`: as small as
/// it can be while filling it, aspect kept, centred; what overflows is cut
/// off by the window's edges.
pub fn cover_rect(image_w: f32, image_h: f32, client: RectF) -> RectF {
    let (cx, cy) = (client.x + client.w / 2.0, client.y + client.h / 2.0);
    if image_w <= 0.0 || image_h <= 0.0 {
        return RectF::new(cx, cy, 0.0, 0.0);
    }
    let scale = (client.w / image_w).max(client.h / image_h);
    let (w, h) = (image_w * scale, image_h * scale);
    RectF::new(cx - w / 2.0, cy - h / 2.0, w, h)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cover_rect_fills_the_client_keeps_the_aspect_and_centres() {
        let (iw, ih) = (1672.0, 941.0);
        for (w, h) in [
            (1080.0, 604.0),
            (800.0, 520.0),
            (1620.0, 906.0),
            // A tall window: the sides are cut.
            (520.0, 900.0),
        ] {
            let client = RectF::new(0.0, 0.0, w, h);
            let r = cover_rect(iw, ih, client);
            let e = 0.01;
            assert!(
                r.x <= e && r.y <= e && r.right() >= w - e && r.bottom() >= h - e,
                "{w}x{h}: {r:?} does not cover"
            );
            assert!((r.w / r.h - iw / ih).abs() < 1e-4, "{w}x{h}: aspect {r:?}");
            assert!((r.x + r.w / 2.0 - w / 2.0).abs() < e, "{w}x{h}: {r:?}");
            assert!((r.y + r.h / 2.0 - h / 2.0).abs() < e, "{w}x{h}: {r:?}");
            // No larger than it must be: one side fits exactly.
            assert!(
                (r.w - w).abs() < e || (r.h - h).abs() < e,
                "{w}x{h}: {r:?} is larger than needed"
            );
        }
        // 1080×604 is a little wider than the picture: full width, a few
        // pixels cut at the top and bottom.
        let r = cover_rect(iw, ih, RectF::new(0.0, 0.0, 1080.0, 604.0));
        assert_eq!(r.w, 1080.0);
        assert!(r.h > 604.0 && r.h < 610.0, "{r:?}");
        // The client's own origin is kept.
        let r = cover_rect(iw, ih, RectF::new(10.0, 20.0, 800.0, 520.0));
        assert!((r.x + r.w / 2.0 - 410.0).abs() < 0.01 && (r.y + r.h / 2.0 - 280.0).abs() < 0.01);
        // A picture with no size covers nothing.
        assert_eq!(
            cover_rect(0.0, 0.0, RectF::new(0.0, 0.0, 800.0, 520.0)).w,
            0.0
        );
    }

    #[test]
    fn decode_refuses_bytes_that_are_not_a_picture() {
        assert!(decode(&[]).is_err());
        assert!(decode(b"not a picture at all").is_err());
        // A JPEG cut short after its header.
        assert!(decode(&JPEG[..64]).is_err());
    }

    #[test]
    fn a_limited_decode_refuses_a_picture_larger_than_its_limit() {
        assert!(decode_limited(JPEG, 1671).is_err(), "1672 wide");
        assert!(decode_limited(JPEG, 1000).is_err());
        let image = decode_limited(JPEG, 1672).expect("at the limit");
        assert_eq!((image.width, image.height), (1672, 941));
        assert!(decode_limited(b"not a picture", 8192).is_err());
    }

    #[test]
    fn the_built_in_picture_decodes_to_its_full_size() {
        let image = decode(JPEG).expect("the built-in JPEG decodes");
        assert_eq!((image.width, image.height), (1672, 941));
        assert_eq!(image.pixels.len(), 1672 * 941 * 4);
        assert!(image.pixels.chunks_exact(4).all(|p| p[3] == 255), "opaque");
    }
}
