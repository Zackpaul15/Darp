//! The Barlow and Squada One faces, built into the program (`assets/fonts`,
//! SIL Open Font License 1.1; `assets/README.md`), so no fonts folder has to
//! sit beside it.

use windows::Win32::Foundation::HANDLE;
use windows::Win32::Graphics::Gdi::{AddFontMemResourceEx, RemoveFontMemResourceEx};

/// Each face's file name and its bytes.
pub static FONT_FILES: [(&str, &[u8]); 4] = [
    (
        "BarlowCondensed-Bold.ttf",
        include_bytes!("../assets/fonts/BarlowCondensed-Bold.ttf"),
    ),
    (
        "BarlowSemiCondensed-Medium.ttf",
        include_bytes!("../assets/fonts/BarlowSemiCondensed-Medium.ttf"),
    ),
    (
        "BarlowSemiCondensed-SemiBold.ttf",
        include_bytes!("../assets/fonts/BarlowSemiCondensed-SemiBold.ttf"),
    ),
    (
        "SquadaOne-Regular.ttf",
        include_bytes!("../assets/fonts/SquadaOne-Regular.ttf"),
    ),
];

/// The faces of `FONT_FILES` registered for GDI, private to this process,
/// and removed again when this is dropped.
pub struct LocalFonts(Vec<HANDLE>);

impl LocalFonts {
    pub fn load() -> Self {
        let mut loaded = Self(Vec::new());
        for (_, bytes) in FONT_FILES {
            let Ok(size) = u32::try_from(bytes.len()) else {
                continue;
            };
            // GDI writes the number of faces it added here. The binding
            // types it `*const`, so it is passed as a raw pointer.
            let mut count = 0u32;
            // The bytes are static, so they outlive the registration.
            let handle =
                unsafe { AddFontMemResourceEx(bytes.as_ptr().cast(), size, None, &raw mut count) };
            if !handle.is_invalid() && count > 0 {
                loaded.0.push(handle);
            }
        }
        loaded
    }

    /// Whether every face was registered.
    pub fn has_barlow(&self) -> bool {
        self.0.len() == FONT_FILES.len()
    }
}

impl Drop for LocalFonts {
    fn drop(&mut self) {
        for handle in &self.0 {
            let _ = unsafe { RemoveFontMemResourceEx(*handle) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::FONT_FILES;

    #[test]
    fn fonts_are_embedded_truetype() {
        let names: Vec<&str> = FONT_FILES.iter().map(|f| f.0).collect();
        assert!(names.contains(&"SquadaOne-Regular.ttf"), "{names:?}");
        assert_eq!(FONT_FILES.len(), 4);
        for (name, bytes) in FONT_FILES {
            assert!(!bytes.is_empty(), "{name} is empty");
            assert_eq!(
                bytes[..4],
                [0x00, 0x01, 0x00, 0x00],
                "{name} is not TrueType"
            );
        }
    }
}
