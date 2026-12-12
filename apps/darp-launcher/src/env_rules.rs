//! Settings an environment variable fixes, and the list of test switches.
//!
//! The runtime takes an option from its variable, if one is set to a value
//! the option takes, and then ignores `settings.ini` for that option
//! (`crates/larp-hle/src/settings.rs`, `env`). [`env_fix`] gives the same
//! answer, so that the launcher shows such a row as set by the variable,
//! and leaves a row editable when its variable is set to something the
//! runtime does not take (the runtime then reads the file).

use crate::settings_file::output_size_alias;
use crate::settings_table::{Setting, TargetKind};

/// What the environment does to one option.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EnvFix {
    /// No variable for this option is set: the file decides.
    Free,
    /// `var` is set to `text` (trimmed), a value the option takes: the
    /// runtime uses it and ignores the file.
    Fixed { var: &'static str, text: String },
    /// `var` is set, but blank or not a value the option takes: the runtime
    /// ignores it and reads the file.
    Ignored { var: &'static str },
}

/// What the environment does to `s`. `get` reads one variable; outside
/// tests pass `|name| std::env::var(name).ok()`, as the runtime reads them
/// (a name in any case on Windows; a value that is not Unicode counts as
/// unset).
///
/// The output size reads `LARP_NATIVE_OUTPUT`, then `LARP_NATIVE_SIZE`,
/// then its own variable, and the first one set decides, even when its
/// value is not taken.
pub fn env_fix(s: &Setting, get: impl Fn(&str) -> Option<String>) -> EnvFix {
    let Some(own) = s.env else {
        return EnvFix::Free;
    };
    let found = if s.target == TargetKind::OutputSize {
        ["LARP_NATIVE_OUTPUT", "LARP_NATIVE_SIZE", own]
            .into_iter()
            .find_map(|name| get(name).map(|text| (name, text)))
    } else {
        get(own).map(|text| (own, text))
    };
    let Some((var, text)) = found else {
        return EnvFix::Free;
    };
    // A blank value is never one an option takes, so it is ignored too.
    match value(s, &text) {
        Some(_) => EnvFix::Fixed {
            var,
            text: text.trim().to_owned(),
        },
        None => EnvFix::Ignored { var },
    }
}

/// The number the runtime takes from `text` for `s`, arm for arm a copy of
/// the runtime's `env` (`crates/larp-hle/src/settings.rs`).
fn value(s: &Setting, text: &str) -> Option<f64> {
    match s.target {
        // One of the option's own values, by its text, or a part of the
        // output's size.
        TargetKind::UpscalerScale => {
            let t = text.trim();
            choice(s, t).or_else(|| t.parse::<f64>().ok().filter(|v| (0.33..=1.0).contains(v)))
        }
        TargetKind::Field => text
            .trim()
            .parse::<u32>()
            .ok()
            .filter(|r| (1..=1000).contains(r))
            .map(f64::from),
        // One of the option's own values, by its text, or its number.
        TargetKind::Upscaler | TargetKind::FrameGenerator => match text.trim() {
            "0" if s.target == TargetKind::Upscaler => Some(0.0),
            "1" => Some(1.0),
            "2" => Some(2.0),
            "3" => Some(3.0),
            "4" if s.target == TargetKind::FrameGenerator => Some(4.0),
            t => choice(s, t),
        },
        // A strength from 0 to 1, or off.
        TargetKind::Sharpening => match text.trim() {
            t if t.eq_ignore_ascii_case("off") => Some(0.0),
            t => t.parse::<f64>().ok().filter(|v| (0.0..=1.0).contains(v)),
        },
        TargetKind::Exposure => match text.trim() {
            t if t.eq_ignore_ascii_case("off") => Some(0.0),
            t => t.parse::<f64>().ok().filter(|v| (-2.0..=2.0).contains(v)),
        },
        // One of the option's own values, by its text.
        TargetKind::HudPlacement | TargetKind::HudScale | TargetKind::Reflex | TargetKind::Fov => {
            choice(s, text.trim())
        }
        // Also the switch's old numbers: 0 off, 1 on.
        TargetKind::AntiLag2 => match text.trim() {
            "0" => Some(0.0),
            "1" => Some(1.0),
            t => choice(s, t),
        },
        // Or the variable's numbers: 0 none, 1 or 2 one picture to each
        // frame, 3 two, 4 three, 5 four, 6 five.
        TargetKind::FrameGeneration => match text.trim() {
            "0" => Some(0.0),
            "1" | "2" => Some(1.0),
            "3" => Some(2.0),
            "4" => Some(3.0),
            "5" => Some(4.0),
            "6" => Some(5.0),
            t => choice(s, t),
        },
        // One of the title's sizes, by its text or shorthand (`1440p`).
        TargetKind::OutputSize => choice(s, output_size_alias(text)),
        // The levels down, 0 to 2 (0 or 1 for a switch), or one of the
        // option's own values.
        TargetKind::TextureDetail | TargetKind::FirstPerson => match text.trim() {
            "0" => Some(0.0),
            "1" => Some(1.0),
            "2" if s.target == TargetKind::TextureDetail => Some(2.0),
            t => choice(s, t),
        },
        TargetKind::NvapiCvv
        | TargetKind::HdrOutput
        | TargetKind::Vignette
        | TargetKind::FilmGrain
        | TargetKind::LensFlares
        | TargetKind::WeatherFix => switch_value(text),
        // Nits, any number, brought within the variable's range.
        TargetKind::HdrPaperWhite => nits_value(text, 80.0, 500.0),
        TargetKind::HdrPeakNits => nits_value(text, 200.0, 10_000.0),
        TargetKind::Language => {
            let trimmed = text.trim();
            if trimmed.eq_ignore_ascii_case("auto") || trimmed.eq_ignore_ascii_case("system") {
                Some(-1.0)
            } else {
                language_tag(trimmed).and_then(|tag| choice(s, tag))
            }
        }
        // No such option in the table (`settings_table::TargetKind::Other`);
        // with no rule known, the row stays editable.
        TargetKind::Other => None,
    }
}

/// The value of the choice of `s` whose text is `t` (any ASCII case).
fn choice(s: &Setting, t: &str) -> Option<f64> {
    s.choices
        .iter()
        .find(|c| c.text.eq_ignore_ascii_case(t))
        .map(|c| c.value)
}

/// A switch's value as a variable gives it: `0`, `off`, `false`, `no` or
/// `1`, `on`, `true`, `yes`, any case, the spaces around it left out.
fn switch_value(text: &str) -> Option<f64> {
    match text.trim().to_ascii_lowercase().as_str() {
        "0" | "off" | "false" | "no" => Some(0.0),
        "1" | "on" | "true" | "yes" => Some(1.0),
        _ => None,
    }
}

/// A number of nits brought within `least` to `most`; none if it is no
/// finite number.
fn nits_value(text: &str, least: f64, most: f64) -> Option<f64> {
    text.trim()
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite())
        .map(|v| v.clamp(least, most))
}

/// The display languages and their aliases, in the runtime's order
/// (`larp_core::i18n`'s catalogs, built from `locales/*.json` sorted by
/// file name). `languages_match_the_locale_files` keeps this copy honest.
const LANGUAGES: &[(&str, &[&str])] = &[
    ("de", &["de-DE", "de-AT", "de-CH", "de-LI", "de-LU"]),
    ("en", &["en-US", "en-GB"]),
    ("es", &["es-ES", "es-MX", "es-419"]),
    ("fr", &["fr-FR", "fr-CA", "fr-BE", "fr-CH", "fr-LU"]),
    ("it", &["it-IT", "it-CH"]),
    ("pl", &["pl-PL"]),
    ("pt-BR", &["pt"]),
    ("ru", &["ru-RU", "ru-BY", "ru-KZ", "ru-UA"]),
    ("tr", &["tr-TR", "tr-CY"]),
    (
        "zh-CN",
        &["zh", "zh-Hans", "zh-Hans-CN", "zh-SG", "zh-Hans-SG"],
    ),
    ("zh-TW", &["zh-Hant", "zh-HK", "zh-MO", "zh-CHT"]),
];

/// The language tag a variable's text names, as `larp_core::i18n::language_tag`
/// finds it: the part before any `.` or `@`, `_` read as `-`, matched by tag
/// or alias in any case, and failing that with its last `-` part left off,
/// until one matches or none is left.
fn language_tag(tag: &str) -> Option<&'static str> {
    let tag = tag
        .trim()
        .split(['.', '@'])
        .next()
        .unwrap_or_default()
        .replace('_', "-");
    let mut candidate = tag.as_str();
    loop {
        if let Some(&(found, _)) = LANGUAGES.iter().find(|(t, aliases)| {
            t.eq_ignore_ascii_case(candidate)
                || aliases.iter().any(|a| a.eq_ignore_ascii_case(candidate))
        }) {
            return Some(found);
        }
        (candidate, _) = candidate.rsplit_once('-')?;
    }
}

/// Every `LARP_*` variable of `vars` (the name in any case, as Windows
/// reads names), as `NAME=value` with both as given, sorted.
///
/// For the launcher's own environment pass `std::env::vars_os()` with each
/// part converted lossily: `std::env::vars()` panics on a variable that is
/// not Unicode.
pub fn test_switches(vars: impl Iterator<Item = (String, String)>) -> Vec<String> {
    let mut out: Vec<String> = vars
        .filter(|(name, _)| {
            name.get(..5)
                .is_some_and(|p| p.eq_ignore_ascii_case("LARP_"))
        })
        .map(|(name, value)| format!("{name}={value}"))
        .collect();
    out.sort();
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings_table::{SETTINGS, find};

    /// A `get` that sees only `pairs`, never the process environment.
    fn vars(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let pairs: Vec<(String, String)> = pairs
            .iter()
            .map(|&(n, v)| (n.to_owned(), v.to_owned()))
            .collect();
        move |name| {
            pairs
                .iter()
                .find(|(n, _)| n == name)
                .map(|(_, v)| v.clone())
        }
    }

    fn fix(key: &str, pairs: &[(&str, &str)]) -> EnvFix {
        env_fix(
            find(key).unwrap_or_else(|| panic!("no option {key}")),
            vars(pairs),
        )
    }

    /// `key`'s own variable set to each of `values` is taken (`Fixed`
    /// with the trimmed text) or not (`Ignored`).
    fn check(key: &str, taken: &[&str], not_taken: &[&str]) {
        let var = find(key).unwrap().env.unwrap();
        for v in taken {
            assert_eq!(
                fix(key, &[(var, v)]),
                EnvFix::Fixed {
                    var,
                    text: v.trim().to_owned()
                },
                "{key}: {var}={v:?}"
            );
        }
        for v in not_taken {
            assert_eq!(
                fix(key, &[(var, v)]),
                EnvFix::Ignored { var },
                "{key}: {var}={v:?}"
            );
        }
    }

    #[test]
    fn the_briefs_cases() {
        assert_eq!(
            env_fix(
                find("resolution").unwrap(),
                vars(&[("LARP_NATIVE_SIZE", "1440p"), ("LARP_RESOLUTION", "1080p")])
            ),
            EnvFix::Fixed {
                var: "LARP_NATIVE_SIZE",
                text: "1440p".into()
            }
        );
        assert_eq!(
            env_fix(
                find("resolution").unwrap(),
                vars(&[("LARP_NATIVE_OUTPUT", "huge")])
            ),
            EnvFix::Ignored {
                var: "LARP_NATIVE_OUTPUT"
            }
        );
        assert!(matches!(
            env_fix(
                find("upscaler_sharpening").unwrap(),
                vars(&[("LARP_SHARPENING", "off")])
            ),
            EnvFix::Fixed { .. }
        ));
        assert!(matches!(
            env_fix(
                find("upscaler_sharpening").unwrap(),
                vars(&[("LARP_SHARPENING", "1.5")])
            ),
            EnvFix::Ignored { .. }
        ));
        assert!(matches!(
            env_fix(
                find("frame_generation").unwrap(),
                vars(&[("LARP_FRAME_GENERATION", "3")])
            ),
            EnvFix::Fixed { .. }
        ));
        assert_eq!(
            test_switches(
                vec![
                    ("LARP_D3D12_DRED".into(), "1".into()),
                    ("PATH".into(), "x".into())
                ]
                .into_iter()
            ),
            vec!["LARP_D3D12_DRED=1"]
        );
    }

    #[test]
    fn nothing_set_or_no_variable_is_free() {
        for s in SETTINGS {
            assert_eq!(env_fix(s, vars(&[])), EnvFix::Free, "{}", s.key);
        }
        // An option without a variable of its own ignores any variable
        // (no made-up `LARP_*` names here: switch-lint reads them as switches).
        let vignette = find("vignette").unwrap();
        assert_eq!(vignette.env, None);
        assert_eq!(env_fix(vignette, vars(&[("LARP_HDR", "on")])), EnvFix::Free);
        // Another option's variable does not fix this one.
        assert_eq!(
            fix("upscaler", &[("LARP_FRAME_GENERATOR", "fsr")]),
            EnvFix::Free
        );
    }

    #[test]
    fn resolution_takes_the_first_present_of_three_variables() {
        // Each alone.
        for var in ["LARP_NATIVE_OUTPUT", "LARP_NATIVE_SIZE", "LARP_RESOLUTION"] {
            assert_eq!(
                fix("resolution", &[(var, " 2560x1440 ")]),
                EnvFix::Fixed {
                    var,
                    text: "2560x1440".into()
                }
            );
            assert_eq!(
                fix("resolution", &[(var, "4K")]),
                EnvFix::Fixed {
                    var,
                    text: "4K".into()
                }
            );
            assert_eq!(
                fix("resolution", &[(var, "1234x567")]),
                EnvFix::Ignored { var }
            );
        }
        // The first present decides, valid or not.
        assert_eq!(
            fix(
                "resolution",
                &[
                    ("LARP_NATIVE_OUTPUT", "720p"),
                    ("LARP_NATIVE_SIZE", "1440p"),
                    ("LARP_RESOLUTION", "1080p")
                ]
            ),
            EnvFix::Fixed {
                var: "LARP_NATIVE_OUTPUT",
                text: "720p".into()
            }
        );
        assert_eq!(
            fix(
                "resolution",
                &[("LARP_NATIVE_SIZE", "junk"), ("LARP_RESOLUTION", "1080p")]
            ),
            EnvFix::Ignored {
                var: "LARP_NATIVE_SIZE"
            }
        );
        // Blank still counts as present, and is not taken.
        assert_eq!(
            fix(
                "resolution",
                &[("LARP_NATIVE_OUTPUT", " "), ("LARP_NATIVE_SIZE", "1440p")]
            ),
            EnvFix::Ignored {
                var: "LARP_NATIVE_OUTPUT"
            }
        );
    }

    #[test]
    fn a_blank_variable_is_ignored() {
        for s in SETTINGS {
            let Some(var) = s.env else { continue };
            for blank in ["", " ", "\t"] {
                assert_eq!(
                    env_fix(s, vars(&[(var, blank)])),
                    EnvFix::Ignored { var },
                    "{}: {var}={blank:?}",
                    s.key
                );
            }
        }
    }

    #[test]
    fn number_field() {
        check(
            "frame_rate",
            &["144", " 1 ", "1000", "+60"],
            &["0", "1001", "off", "60.5", "-1"],
        );
    }

    #[test]
    fn upscaler_and_frame_generator() {
        check(
            "upscaler",
            &["0", "1", "2", "3", "XeSS", " dlss ", "off"],
            &["4", "5", "auto"],
        );
        check(
            "frame_generator",
            &["1", "2", "3", "4", "Ditto", "mvfg"],
            &["0", "5", "off"],
        );
    }

    #[test]
    fn upscaler_scale() {
        check(
            "upscaler_mode",
            &[
                "quality",
                " Ultra Performance ",
                "NATIVE",
                "0.75",
                "0.33",
                "1",
            ],
            &["0.2", "1.01", "junk"],
        );
    }

    #[test]
    fn sharpening_and_exposure() {
        check(
            "upscaler_sharpening",
            &["off", "OFF", "0", "0.5", "1"],
            &["1.5", "-0.1", "NaN", "on"],
        );
        check(
            "exposure",
            &["off", "-2", "+1.5", "2.0", "0"],
            &["2.5", "-2.01", "inf", "on"],
        );
    }

    #[test]
    fn options_taken_by_their_text_only() {
        check("hud_placement", &["Screen Edges", "centered"], &["0", "1"]);
        check("hud_scale", &["75%", "150%"], &["0.75", "75"]);
        check("reflex", &["boost", "Off", "on"], &["0", "2"]);
    }

    #[test]
    fn anti_lag_takes_its_old_numbers() {
        check("antilag2", &["0", "1", "on", "OFF"], &["2", "yes"]);
    }

    #[test]
    fn frame_generation_takes_its_numbers() {
        check(
            "frame_generation",
            &["0", "1", "2", "3", "4", "5", "6", "2x", "Off"],
            &["7", "-1"],
        );
    }

    #[test]
    fn texture_detail_and_first_person() {
        check(
            "texture_detail",
            &["0", "1", "2", "full", "1 level down"],
            &["3", "off"],
        );
        check("first_person", &["0", "1", "on"], &["2", "yes"]);
    }

    #[test]
    fn switches() {
        let on_off = [
            "0", "off", " OFF ", "false", "no", "1", "on", "True", " yes\t",
        ];
        for key in ["hdr", "nvapi_cvv", "weather_fix"] {
            check(key, &on_off, &["2", "maybe", "0.5"]);
        }
    }

    #[test]
    fn hdr_nits_take_any_finite_number() {
        check(
            "hdr_paper_white",
            &[" 203 ", "175.5", "20", "5000"],
            &["bright", "NaN", "inf"],
        );
        check("hdr_peak_nits", &["1450", "50", "99999"], &["-inf", "lots"]);
    }

    #[test]
    fn language() {
        check(
            "language",
            &[
                "de",
                "DE",
                "de-DE",
                "de_AT.UTF-8",
                "fr-CA@euro",
                "pt",
                "pt-PT",
                "zh",
                "zh-Hant-TW",
                "zh-HK",
                "en-AU",
                "auto",
                "SYSTEM",
            ],
            &["ja", "klingon", "x-de", ".de"],
        );
    }

    /// The launcher's copy of the runtime's language tags and aliases
    /// (`larp_core::i18n`, built from `locales/*.json`) matches the files.
    #[test]
    fn languages_match_the_locale_files() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../locales");
        let mut files: Vec<_> = std::fs::read_dir(&dir)
            .unwrap_or_else(|e| panic!("{}: {e}", dir.display()))
            .map(|e| e.unwrap().path())
            .filter(|p| p.extension().is_some_and(|x| x == "json"))
            .collect();
        files.sort();
        let read: Vec<(String, Vec<String>)> = files
            .iter()
            .map(|p| {
                let text = std::fs::read_to_string(p).unwrap();
                (
                    json_string_after(&text, "\"tag\""),
                    json_strings_in_array_after(&text, "\"aliases\""),
                )
            })
            .collect();
        let ours: Vec<(String, Vec<String>)> = LANGUAGES
            .iter()
            .map(|(t, a)| ((*t).to_owned(), a.iter().map(|s| (*s).to_owned()).collect()))
            .collect();
        assert_eq!(ours, read);
    }

    /// The first JSON string after the first `key`'s colon.
    fn json_string_after(text: &str, key: &str) -> String {
        let rest = &text[text.find(key).unwrap() + key.len()..];
        let rest = rest.trim_start().strip_prefix(':').unwrap().trim_start();
        let rest = rest.strip_prefix('"').unwrap();
        rest[..rest.find('"').unwrap()].to_owned()
    }

    /// The strings of the JSON array after the first `key`'s colon (plain
    /// strings without escapes, as the alias lists are).
    fn json_strings_in_array_after(text: &str, key: &str) -> Vec<String> {
        let rest = &text[text.find(key).unwrap() + key.len()..];
        let rest = rest.trim_start().strip_prefix(':').unwrap().trim_start();
        let rest = rest.strip_prefix('[').unwrap();
        let array = &rest[..rest.find(']').unwrap()];
        assert!(!array.contains('\\'), "{key}: an escape");
        array
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| {
                s.strip_prefix('"')
                    .unwrap()
                    .strip_suffix('"')
                    .unwrap()
                    .to_owned()
            })
            .collect()
    }

    /// A value the runtime takes from each kind's variable.
    fn sample(kind: TargetKind) -> &'static str {
        match kind {
            TargetKind::OutputSize => "1080p",
            TargetKind::Upscaler => "fsr",
            TargetKind::UpscalerScale => "0.6",
            TargetKind::FrameGenerator => "4",
            TargetKind::FrameGeneration => "6",
            TargetKind::Sharpening => "0.35",
            TargetKind::Exposure => "-1.25",
            TargetKind::HudPlacement => "screen edges",
            TargetKind::HudScale => "125%",
            TargetKind::Reflex => "boost",
            TargetKind::Fov => "80",
            TargetKind::AntiLag2 => "1",
            TargetKind::Field => "90",
            TargetKind::HdrOutput
            | TargetKind::NvapiCvv
            | TargetKind::FirstPerson
            | TargetKind::Vignette
            | TargetKind::FilmGrain
            | TargetKind::LensFlares
            | TargetKind::WeatherFix => "on",
            TargetKind::HdrPaperWhite => "180",
            TargetKind::HdrPeakNits => "1100",
            TargetKind::TextureDetail => "2",
            TargetKind::Language => "es-MX",
            TargetKind::Other => panic!("an option of no known kind"),
        }
    }

    #[test]
    fn every_env_setting_has_a_rule() {
        let mut n = 0;
        for s in SETTINGS {
            let Some(var) = s.env else { continue };
            n += 1;
            let v = sample(s.target);
            assert_eq!(
                env_fix(s, vars(&[(var, v)])),
                EnvFix::Fixed {
                    var,
                    text: v.to_owned()
                },
                "{}: {var}={v}",
                s.key
            );
            // Every value the file offers, too (as the runtime's own test checks).
            for c in s.choices {
                assert_eq!(
                    env_fix(s, vars(&[(var, c.text)])),
                    EnvFix::Fixed {
                        var,
                        text: c.text.to_owned()
                    },
                    "{}: {var}={}",
                    s.key,
                    c.text
                );
            }
        }
        assert_eq!(n, 20);
    }

    #[test]
    fn test_switches_lists_larp_variables_sorted() {
        let got = test_switches(
            [
                ("Path", "C:\\x"),
                ("LARP_UPSCALER", "a=b"),
                ("larp_mixed_case", "1"),
                ("LARP_D3D12_DRED", "1"),
                ("LARPISH", "no"),
                ("LARP", "no"),
                ("LARP\u{e9}", "no"),
                ("XLARP_X", "no"),
                ("LARP_", ""),
            ]
            .into_iter()
            .map(|(n, v)| (n.to_owned(), v.to_owned())),
        );
        assert_eq!(
            got,
            vec![
                "LARP_=",
                "LARP_D3D12_DRED=1",
                "LARP_UPSCALER=a=b",
                "larp_mixed_case=1"
            ]
        );
        assert!(test_switches(std::iter::empty()).is_empty());
    }
}
