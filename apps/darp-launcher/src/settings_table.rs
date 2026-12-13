//! The launcher's own copy of the F10 settings table
//! (`larp_game::settings::SETTINGS`): each option's key in `settings.ini`,
//! its page, label, one-line description, what it sets, the values offered,
//! when a change reaches the game, and the environment variable that wins
//! over the file.
//!
//! Why a copy: `larp-game` pulls in `larp-loader` on Windows, whose thread
//! callback (`.CRT$XLAV`) must never run in `Darp.exe`. So `larp-game` is a
//! dev-dependency only, and `table_matches_larp_game` checks this copy
//! against it field by field. The data lives in `settings_table_data.rs`,
//! written by the ignored test `regenerate_settings_table`:
//!
//! ```text
//! cargo test -p darp-launcher regenerate_settings_table -- --ignored
//! ```

/// The page of the F10 menu and the section of `settings.ini`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    /// Options whose effect is known, and the layer's own options.
    Picture,
    /// Fields the title reads whose effect on this host is not known.
    Untested,
}

/// When a changed value reaches the game (`larp_game`'s `When` without the
/// reason that `Start` carries there).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum When {
    /// While the game runs.
    Now,
    /// While the game runs, by the title's frame reset.
    Reset,
    /// At the next start.
    Start,
}

/// What an option sets: `larp_game::settings::Target` by variant name, without
/// payloads (`Fov(_)`, `Field { .. }` and `OutputSize { .. }` lose theirs).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TargetKind {
    OutputSize,
    Upscaler,
    UpscalerScale,
    FrameGenerator,
    FrameGeneration,
    Sharpening,
    Exposure,
    HudPlacement,
    HudScale,
    Reflex,
    Fov,
    AntiLag2,
    Field,
    HdrOutput,
    HdrPaperWhite,
    HdrPeakNits,
    TextureDetail,
    NvapiCvv,
    FirstPerson,
    Vignette,
    FilmGrain,
    LensFlares,
    WeatherFix,
    Language,
    /// Never in the current table: every `Target` variant has a kind of its
    /// own above. A new variant breaks the build of this module's tests
    /// until it is named here and in their `kind_of`.
    #[allow(dead_code, reason = "never in the current table, by design")]
    Other,
}

/// One value offered: its text in the file and the menu, and the number stored.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Choice {
    pub text: &'static str,
    pub value: f64,
}

/// One option of `settings.ini` and the F10 menu.
#[derive(Debug, Clone, Copy)]
pub struct Setting {
    /// The file's key.
    pub key: &'static str,
    pub page: Page,
    pub label: &'static str,
    /// What it does, in one line.
    pub about: &'static str,
    pub target: TargetKind,
    pub choices: &'static [Choice],
    /// Kept as `larp_game` has it (`table_matches_larp_game`); the launcher
    /// always says a change applies at the next launch.
    #[allow(dead_code, reason = "the launcher always says next launch")]
    pub when: When,
    /// An environment variable that sets the same thing and wins over the file.
    pub env: Option<&'static str>,
}

// `SETTINGS` (every option, in the order of the file and the menu) and
// `RENAMED_KEYS` ((old key, current key) of renamed options).
include!("settings_table_data.rs");

/// The keys of the launcher's seven quick settings. Checked against
/// `larp_game::settings::SETTINGS` 2026-12-12; `quick_keys_exist` keeps them honest.
pub const QUICK_KEYS: [&str; 7] = [
    "resolution",
    "frame_rate",
    "upscaler",
    "upscaler_mode",
    "upscaler_sharpening",
    "frame_generation",
    "hdr",
];

/// The current key of a renamed option's old key; none for any other key.
pub fn renamed_key(key: &str) -> Option<&'static str> {
    RENAMED_KEYS
        .iter()
        .find(|(old, _)| *old == key)
        .map(|&(_, new)| new)
}

/// The option with this key (a current key; an old one goes through
/// [`renamed_key`] first).
pub fn find(key: &str) -> Option<&'static Setting> {
    SETTINGS.iter().find(|s| s.key == key)
}

#[cfg(test)]
mod tests {
    use super::*;
    use larp_game::settings::Target;
    use std::fmt::Write as _;

    fn kind_of(t: &Target) -> TargetKind {
        match t {
            Target::OutputSize { .. } => TargetKind::OutputSize,
            Target::Upscaler => TargetKind::Upscaler,
            Target::UpscalerScale => TargetKind::UpscalerScale,
            Target::FrameGenerator => TargetKind::FrameGenerator,
            Target::FrameGeneration => TargetKind::FrameGeneration,
            Target::Sharpening => TargetKind::Sharpening,
            Target::Exposure => TargetKind::Exposure,
            Target::HudPlacement => TargetKind::HudPlacement,
            Target::HudScale => TargetKind::HudScale,
            Target::Reflex => TargetKind::Reflex,
            Target::Fov(_) => TargetKind::Fov,
            Target::AntiLag2 => TargetKind::AntiLag2,
            Target::Field { .. } => TargetKind::Field,
            Target::HdrOutput => TargetKind::HdrOutput,
            Target::HdrPaperWhite => TargetKind::HdrPaperWhite,
            Target::HdrPeakNits => TargetKind::HdrPeakNits,
            Target::TextureDetail => TargetKind::TextureDetail,
            Target::NvapiCvv => TargetKind::NvapiCvv,
            Target::FirstPerson => TargetKind::FirstPerson,
            Target::Vignette => TargetKind::Vignette,
            Target::FilmGrain => TargetKind::FilmGrain,
            Target::LensFlares => TargetKind::LensFlares,
            Target::WeatherFix => TargetKind::WeatherFix,
            Target::Language => TargetKind::Language,
        }
    }

    fn page_of(p: larp_game::settings::Page) -> Page {
        match p {
            larp_game::settings::Page::Picture => Page::Picture,
            larp_game::settings::Page::Untested => Page::Untested,
        }
    }

    fn when_of(w: &larp_game::settings::When) -> When {
        match w {
            larp_game::settings::When::Now => When::Now,
            larp_game::settings::When::Reset => When::Reset,
            larp_game::settings::When::Start(_) => When::Start,
        }
    }

    #[test]
    fn table_matches_larp_game() {
        let theirs = larp_game::settings::SETTINGS;
        assert_eq!(SETTINGS.len(), theirs.len());
        for (a, b) in SETTINGS.iter().zip(theirs) {
            assert_eq!(a.key, b.key);
            assert_eq!(a.label, b.label);
            assert_eq!(a.about, b.about);
            assert_eq!(a.env, b.env);
            assert_eq!(kind_of(&b.target), a.target);
            assert_eq!(page_of(b.page), a.page);
            assert_eq!(when_of(&b.when), a.when);
            assert_eq!(a.choices.len(), b.choices.len());
            for (x, y) in a.choices.iter().zip(b.choices) {
                assert_eq!(x.text, y.text);
                assert!((x.value - y.value).abs() < 1e-9);
                // The generator writes each value so that it reads back exactly.
                assert_eq!(x.value.to_bits(), y.value.to_bits(), "{} {}", a.key, x.text);
            }
        }
        assert_eq!(RENAMED_KEYS, larp_game::settings::RENAMED_KEYS);
        for &(old, _) in RENAMED_KEYS {
            assert_eq!(renamed_key(old), larp_game::settings::renamed_key(old));
        }
    }

    #[test]
    fn quick_keys_exist() {
        for k in QUICK_KEYS {
            assert!(find(k).is_some(), "{k}");
        }
    }

    /// Writes `settings_table_data.rs` from `larp_game::settings`.
    #[test]
    #[ignore = "writes src/settings_table_data.rs; run after larp_game::settings changes"]
    fn regenerate_settings_table() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("src")
            .join("settings_table_data.rs");
        std::fs::write(&path, generate()).expect("write settings_table_data.rs");
    }

    /// The text of `settings_table_data.rs`: LF line ends, strings as `{:?}`
    /// writes them, and each value as `{:?}` writes an `f64` (the shortest
    /// text that reads back as the same number).
    fn generate() -> String {
        let mut out = String::new();
        out.push_str(
            "// Generated by settings_table::tests::regenerate_settings_table. Do not edit.\n",
        );
        out.push_str("// Source: crates/larp-game/src/settings.rs (SETTINGS, RENAMED_KEYS).\n");
        out.push_str(
            "// Regenerate: cargo test -p darp-launcher regenerate_settings_table -- --ignored\n",
        );
        out.push('\n');
        // Kept as written, so that the file stays what this function writes.
        out.push_str("#[rustfmt::skip]\n");
        out.push_str("pub static SETTINGS: &[Setting] = &[\n");
        for s in larp_game::settings::SETTINGS {
            out.push_str("    Setting {\n");
            writeln!(out, "        key: {:?},", s.key).unwrap();
            writeln!(out, "        page: Page::{:?},", page_of(s.page)).unwrap();
            writeln!(out, "        label: {:?},", s.label).unwrap();
            writeln!(out, "        about: {:?},", s.about).unwrap();
            writeln!(out, "        target: TargetKind::{:?},", kind_of(&s.target)).unwrap();
            if s.choices.is_empty() {
                out.push_str("        choices: &[],\n");
            } else {
                out.push_str("        choices: &[\n");
                for c in s.choices {
                    assert!(c.value.is_finite(), "{} {}: {}", s.key, c.text, c.value);
                    writeln!(
                        out,
                        "            Choice {{ text: {:?}, value: {:?} }},",
                        c.text, c.value
                    )
                    .unwrap();
                }
                out.push_str("        ],\n");
            }
            writeln!(out, "        when: When::{:?},", when_of(&s.when)).unwrap();
            match s.env {
                Some(e) => writeln!(out, "        env: Some({e:?}),").unwrap(),
                None => out.push_str("        env: None,\n"),
            }
            out.push_str("    },\n");
        }
        out.push_str("];\n");
        out.push('\n');
        out.push_str("#[rustfmt::skip]\n");
        out.push_str("pub static RENAMED_KEYS: &[(&str, &str)] = &[\n");
        for (old, new) in larp_game::settings::RENAMED_KEYS {
            writeln!(out, "    ({old:?}, {new:?}),").unwrap();
        }
        out.push_str("];\n");
        out
    }
}
