//! The signed-in user's picture, cut to a circle for the rail.

/// Cuts a square picture (straight-alpha BGRA) to its circle, with a one-pixel soft edge.
pub(crate) fn round(bgra: &mut [u8], side: u32) {
    let radius = side as f32 / 2.0;
    for (i, px) in bgra.chunks_exact_mut(4).enumerate() {
        let (x, y) = ((i as u32 % side) as f32 + 0.5 - radius, (i as u32 / side) as f32 + 0.5 - radius);
        let inside = (radius - x.hypot(y) + 0.5).clamp(0.0, 1.0);
        px[3] = (f32::from(px[3]) * inside).round() as u8;
    }
}

/// The letter shown for a user with no picture.
pub(crate) fn initial(name: &str) -> String {
    name.chars().find(|c| c.is_alphanumeric()).map_or_else(String::new, |c| c.to_uppercase().collect())
}

#[cfg(target_os = "windows")]
pub(crate) use win::load;

#[cfg(target_os = "windows")]
mod win {
    use crate::log;
    use shelldata::Image;
    use windows::Win32::Foundation::{CloseHandle, GENERIC_READ, HANDLE, HLOCAL, LocalFree};
    use windows::Win32::Graphics::Imaging::{
        CLSID_WICImagingFactory, GUID_WICPixelFormat32bppBGRA, IWICImagingFactory, WICBitmapDitherTypeNone,
        WICBitmapInterpolationModeFant, WICBitmapPaletteTypeCustom, WICDecodeMetadataCacheOnDemand,
    };
    use windows::Win32::Security::Authorization::ConvertSidToStringSidW;
    use windows::Win32::Security::{GetTokenInformation, TOKEN_QUERY, TOKEN_USER, TokenUser};
    use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
    use windows::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW};
    use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
    use windows_core::{HSTRING, PWSTR, Result};

    /// The sizes Windows writes an account picture in.
    const SIZES: [u32; 6] = [32, 40, 48, 64, 96, 192];

    /// The picture at `px` pixels, None when the account has none. COM must be up.
    pub(crate) fn load(px: u32) -> Option<Image> {
        let size = SIZES.into_iter().find(|&s| s >= px).unwrap_or(SIZES[SIZES.len() - 1]);
        let path = picture_path(&user_sid()?, size)?;
        decode(&path, px).inspect_err(|e| log::line(&format!("start: account picture: {e}"))).ok()
    }

    fn user_sid() -> Option<String> {
        // SAFETY: reads this process's own token into an aligned buffer; the string is freed.
        unsafe {
            let mut token = HANDLE::default();
            OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).ok()?;
            let mut buf = [0u64; 32];
            let mut len = 0;
            let read = GetTokenInformation(token, TokenUser, Some(buf.as_mut_ptr().cast()), size_of_val(&buf) as u32, &mut len);
            let _ = CloseHandle(token);
            read.ok()?;
            let user = &*buf.as_ptr().cast::<TOKEN_USER>();
            let mut text = PWSTR::null();
            ConvertSidToStringSidW(user.User.Sid, &mut text).ok()?;
            let sid = text.to_string().ok();
            let _ = LocalFree(Some(HLOCAL(text.0.cast())));
            sid
        }
    }

    fn picture_path(sid: &str, size: u32) -> Option<String> {
        let key = HSTRING::from(format!(r"SOFTWARE\Microsoft\Windows\CurrentVersion\AccountPicture\Users\{sid}"));
        let value = HSTRING::from(format!("Image{size}"));
        let mut buf = [0u16; 520];
        let mut bytes = size_of_val(&buf) as u32;
        // SAFETY: reads a string into a buffer whose size is given.
        unsafe { RegGetValueW(HKEY_LOCAL_MACHINE, &key, &value, RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr().cast()), Some(&mut bytes)) }.ok().ok()?;
        let len = (bytes as usize / 2).saturating_sub(1).min(buf.len());
        Some(String::from_utf16_lossy(&buf[..len])).filter(|p| !p.is_empty())
    }

    fn decode(path: &str, px: u32) -> Result<Image> {
        // SAFETY: WIC objects used on this thread; the copy fills a buffer of the size asked.
        unsafe {
            let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
            let file = wic.CreateDecoderFromFilename(&HSTRING::from(path), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand)?;
            let scaler = wic.CreateBitmapScaler()?;
            scaler.Initialize(&file.GetFrame(0)?, px, px, WICBitmapInterpolationModeFant)?;
            let pixels = wic.CreateFormatConverter()?;
            pixels.Initialize(&scaler, &GUID_WICPixelFormat32bppBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom)?;
            let mut bgra = vec![0; (px * px * 4) as usize];
            pixels.CopyPixels(std::ptr::null(), px * 4, &mut bgra)?;
            super::round(&mut bgra, px);
            Ok(Image { width: px, height: px, bgra })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_picture_keeps_its_middle_and_loses_its_corners() {
        let side = 28;
        let mut bgra = vec![255; side * side * 4];
        round(&mut bgra, side as u32);
        let alpha = |x: usize, y: usize| bgra[(y * side + x) * 4 + 3];
        assert_eq!((alpha(14, 14), alpha(0, 0), alpha(27, 27)), (255, 0, 0));
        assert!(alpha(14, 0) > 200, "the edge touches the box");
        assert_eq!(alpha(3, 5), alpha(24, 22), "symmetric");
    }

    #[test]
    fn the_initial_skips_what_is_not_a_letter() {
        assert_eq!(initial(" élodie"), "É");
        assert_eq!(initial("-"), "");
    }
}
