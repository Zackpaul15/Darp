//! The owner's own background picture (ruling R40): a copy of a PNG, JPEG or
//! BMP the owner chose, kept as `<root>\darp-background.<ext>` beside
//! `game-dir.txt`. The chosen file is only read: it is checked (at most
//! [`MAX_BYTES`], decodes with the WIC wrapper, at most [`MAX_SIDE`] pixels a
//! side) and its bytes written to the copy. "Use default" deletes the copy.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::ui::content::size_text;
use crate::ui::picture::{Image, decode_limited};

/// The largest file taken.
pub const MAX_BYTES: u64 = 20 * 1024 * 1024;
/// The longest side taken, in pixels.
pub const MAX_SIDE: u32 = 8192;
/// The copy's name without its extension.
pub const STEM: &str = "darp-background";
/// The extensions taken, lowercase; the copy keeps the chosen file's.
pub const EXTENSIONS: [&str; 4] = ["png", "jpg", "jpeg", "bmp"];

/// The limits a picture is checked against.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub max_bytes: u64,
    pub max_side: u32,
}

pub const LIMITS: Limits = Limits {
    max_bytes: MAX_BYTES,
    max_side: MAX_SIDE,
};

/// The copy in `root`, if there is one.
pub fn installed(root: &Path) -> Option<PathBuf> {
    copies(root).into_iter().find(|p| p.is_file())
}

/// Every name the copy can have in `root`.
fn copies(root: &Path) -> Vec<PathBuf> {
    EXTENSIONS
        .iter()
        .map(|ext| root.join(format!("{STEM}.{ext}")))
        .collect()
}

/// `path`'s extension in lowercase, if it is one taken.
fn extension(path: &Path) -> Option<&'static str> {
    let ext = path.extension()?.to_str()?;
    EXTENSIONS
        .iter()
        .copied()
        .find(|e| e.eq_ignore_ascii_case(ext))
}

/// Reads and checks the picture at `path`: its bytes decoded.
pub fn check(path: &Path, limits: Limits) -> Result<Image, String> {
    read_checked(path, limits).map(|(_, image)| image)
}

/// The bytes of the picture at `path` and the picture they make.
fn read_checked(path: &Path, limits: Limits) -> Result<(Vec<u8>, Image), String> {
    if extension(path).is_none() {
        return Err("Darp takes PNG, JPEG or BMP pictures.".to_owned());
    }
    let too_big = || {
        format!(
            "The picture is larger than {}.",
            size_text(limits.max_bytes)
        )
    };
    let meta = fs::metadata(path).map_err(|e| format!("Could not read the picture: {e}"))?;
    if !meta.is_file() {
        return Err("That is not a file.".to_owned());
    }
    if meta.len() > limits.max_bytes {
        return Err(too_big());
    }
    let bytes = fs::read(path).map_err(|e| format!("Could not read the picture: {e}"))?;
    // It may have grown since it was looked at.
    if bytes.len() as u64 > limits.max_bytes {
        return Err(too_big());
    }
    let image = decode_limited(&bytes, limits.max_side)
        .map_err(|e| format!("Darp could not use this picture: {}", e.message()))?;
    Ok((bytes, image))
}

/// Checks `src` and copies it to `<root>\darp-background.<ext>`, replacing
/// any earlier copy; `src` is only read. Returns the copy and the decoded
/// picture.
pub fn install(root: &Path, src: &Path, limits: Limits) -> Result<(PathBuf, Image), String> {
    let (bytes, image) = read_checked(src, limits)?;
    let ext = extension(src).ok_or("Darp takes PNG, JPEG or BMP pictures.")?;
    let copy = root.join(format!("{STEM}.{ext}"));
    // Written whole beside the copy first, then put in its place: a failed
    // write leaves the copy there as it was.
    let part = root.join(format!("{STEM}.{ext}.partial"));
    let written = fs::write(&part, &bytes).and_then(|()| fs::rename(&part, &copy));
    if let Err(e) = written {
        let _ = fs::remove_file(&part);
        return Err(format!(
            "Could not copy the picture into Darp's folder: {e}"
        ));
    }
    for other in copies(root) {
        if other != copy {
            let _ = fs::remove_file(other);
        }
    }
    Ok((copy, image))
}

/// Deletes the copy (any extension). Nothing else in `root` is touched.
pub fn remove(root: &Path) -> io::Result<()> {
    for copy in copies(root) {
        match fs::remove_file(&copy) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::picture::JPEG;
    use std::fs;

    fn scratch(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "darp-launcher-background-{tag}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn custom_background_is_checked_copied_and_removed() {
        let dir = scratch("install");
        let root = dir.join("Darp");
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("game-dir.txt"), b"D:\\game").unwrap();
        let mine = dir.join("Mine.JPG");
        fs::write(&mine, JPEG).unwrap();
        let before = fs::metadata(&mine).unwrap().modified().unwrap();
        assert_eq!(installed(&root), None);

        // Copied beside game-dir.txt with its extension in lowercase; the
        // chosen file is untouched.
        let (copy, image) = install(&root, &mine, LIMITS).expect("installed");
        assert_eq!(copy, root.join("darp-background.jpg"));
        assert_eq!(fs::read(&copy).unwrap(), JPEG);
        assert_eq!((image.width, image.height), (1672, 941));
        assert_eq!(fs::read(&mine).unwrap(), JPEG);
        assert_eq!(fs::metadata(&mine).unwrap().modified().unwrap(), before);
        assert_eq!(installed(&root), Some(copy.clone()));
        assert!(check(&copy, LIMITS).is_ok());

        // Refused, and the copy there stays: too big, too wide, not a
        // picture, not one of the kinds taken.
        let small = Limits {
            max_bytes: 1000,
            max_side: MAX_SIDE,
        };
        let err = install(&root, &mine, small).unwrap_err();
        assert!(err.contains("larger than"), "{err}");
        let narrow = Limits {
            max_bytes: MAX_BYTES,
            max_side: 1000,
        };
        let err = install(&root, &mine, narrow).unwrap_err();
        assert!(err.contains("1672"), "{err}");
        let text = dir.join("notes.png");
        fs::write(&text, b"not a picture").unwrap();
        assert!(install(&root, &text, LIMITS).is_err());
        let gif = dir.join("anim.gif");
        fs::write(&gif, JPEG).unwrap();
        assert!(install(&root, &gif, LIMITS).is_err());
        assert_eq!(fs::read(&copy).unwrap(), JPEG);
        assert!(install(&root, &dir.join("gone.png"), LIMITS).is_err());

        // A copy of another kind replaces the first: one copy only.
        let png = dir.join("pic.png");
        fs::write(&png, JPEG).unwrap(); // WIC reads by content.
        let (copy2, _) = install(&root, &png, LIMITS).expect("installed");
        assert_eq!(copy2, root.join("darp-background.png"));
        assert!(!copy.exists());
        assert_eq!(installed(&root), Some(copy2.clone()));

        // A broken copy is found but fails its check (the window then draws
        // the built-in picture).
        fs::write(&copy2, b"broken").unwrap();
        assert!(check(&copy2, LIMITS).is_err());

        // Use default: the copy goes; game-dir.txt and the chosen files stay.
        remove(&root).unwrap();
        assert_eq!(installed(&root), None);
        assert!(root.join("game-dir.txt").is_file() && mine.is_file() && png.is_file());
        remove(&root).unwrap();
        let _ = fs::remove_dir_all(&dir);
    }
}
