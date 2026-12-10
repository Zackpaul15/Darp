use std::os::windows::ffi::OsStrExt;
use std::path::Path;

use windows::Win32::Graphics::Gdi::{AddFontResourceExW, FR_PRIVATE, RemoveFontResourceExW};
use windows::core::PCWSTR;

const FILES: [&str; 3] = [
    "BarlowCondensed-Bold.ttf",
    "BarlowSemiCondensed-Medium.ttf",
    "BarlowSemiCondensed-SemiBold.ttf",
];

pub struct LocalFonts(Vec<Vec<u16>>);

impl LocalFonts {
    pub fn load(root: &Path) -> Self {
        let mut loaded = Self(Vec::new());
        let directories = [root.join("runtime/launcher/fonts"), root.join("fonts")];
        if let Some(dir) = directories.iter().find(|dir| FILES.iter().all(|file| dir.join(file).is_file())) {
            for file in FILES {
                let path: Vec<_> = dir.join(file).as_os_str().encode_wide().chain([0]).collect();
                if unsafe { AddFontResourceExW(PCWSTR(path.as_ptr()), FR_PRIVATE, None) } > 0 {
                    loaded.0.push(path);
                }
            }
        }
        loaded
    }

    pub fn has_barlow(&self) -> bool {
        self.0.len() == FILES.len()
    }
}

impl Drop for LocalFonts {
    fn drop(&mut self) {
        for path in &self.0 {
            let _ = unsafe { RemoveFontResourceExW(PCWSTR(path.as_ptr()), FR_PRIVATE.0, None) };
        }
    }
}
