//! The faces the window draws with, built into the program (`assets/fonts`,
//! SIL Open Font License 1.1; `assets/README.md`), so no fonts folder has to
//! sit beside it: Squada One for display text and Barlow Semi Condensed
//! Medium for sentences and values (`ui::text` loads them into DirectWrite).

/// Each face's file name and its bytes.
pub static FONT_FILES: [(&str, &[u8]); 2] = [
    (
        "BarlowSemiCondensed-Medium.ttf",
        include_bytes!("../assets/fonts/BarlowSemiCondensed-Medium.ttf"),
    ),
    (
        "SquadaOne-Regular.ttf",
        include_bytes!("../assets/fonts/SquadaOne-Regular.ttf"),
    ),
];

#[cfg(test)]
mod tests {
    use super::FONT_FILES;

    #[test]
    fn fonts_are_embedded_truetype() {
        let names: Vec<&str> = FONT_FILES.iter().map(|f| f.0).collect();
        assert_eq!(
            names,
            ["BarlowSemiCondensed-Medium.ttf", "SquadaOne-Regular.ttf"]
        );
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
