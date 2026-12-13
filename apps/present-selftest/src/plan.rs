//! What the self-test does and when, and the report it writes: everything that
//! needs no window or GPU, so it can be tested on its own.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// The swap chain the frames go through.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Swap chain at the monitor's size, in a borderless window that covers it.
    Native,
    /// A 3840x2160 swap chain stretched down to the same window: the composed
    /// path the title takes on a 1440p monitor.
    Scaled,
}

impl Mode {
    pub fn name(self) -> &'static str {
        match self {
            Mode::Native => "native",
            Mode::Scaled => "scaled",
        }
    }

    /// The swap chain's size for a monitor of `monitor` pixels.
    pub fn swap_chain(self, monitor: (u32, u32)) -> (u32, u32) {
        match self {
            Mode::Native => monitor,
            Mode::Scaled => (3840, 2160),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    pub mode: Mode,
    pub out: String,
    pub fps: u32,
    /// Shown but not presenting, so the capture is attached before the first present.
    pub lead: Duration,
    /// Presenting, before the pause and again after it.
    pub run: Duration,
    /// No presents at all.
    pub pause: Duration,
    /// Shown but not presenting before the exit, so the last rows are written.
    pub tail: Duration,
}

pub const USAGE: &str = "present-selftest --mode native|scaled --out <report.json> \
[--fps 60] [--lead-s 5] [--run-s 30] [--pause-s 20] [--tail-s 3]";

impl Plan {
    pub fn parse(args: &[String]) -> Result<Plan, String> {
        let mut mode = None;
        let mut out = None;
        let (mut fps, mut lead, mut run, mut pause, mut tail) = (60u32, 5.0f64, 30.0f64, 20.0f64, 3.0f64);
        let mut it = args.iter();
        while let Some(flag) = it.next() {
            let mut value = || it.next().cloned().ok_or_else(|| format!("{flag} needs a value"));
            let seconds = |v: String| -> Result<f64, String> {
                v.parse::<f64>()
                    .ok()
                    .filter(|s| s.is_finite() && *s >= 0.0)
                    .ok_or_else(|| format!("{flag}: not a number of seconds: {v}"))
            };
            match flag.as_str() {
                "--mode" => {
                    mode = Some(match value()?.as_str() {
                        "native" => Mode::Native,
                        "scaled" => Mode::Scaled,
                        other => return Err(format!("--mode: native or scaled, not {other}")),
                    })
                }
                "--out" => out = Some(value()?),
                "--fps" => {
                    let v = value()?;
                    fps = v.parse().ok().filter(|f| (1..=1000).contains(f)).ok_or_else(|| format!("--fps: 1 to 1000, not {v}"))?
                }
                "--lead-s" => lead = seconds(value()?)?,
                "--run-s" => run = seconds(value()?)?,
                "--pause-s" => pause = seconds(value()?)?,
                "--tail-s" => tail = seconds(value()?)?,
                other => return Err(format!("unknown argument {other}")),
            }
        }
        Ok(Plan {
            mode: mode.ok_or("--mode is required")?,
            out: out.ok_or("--out is required")?,
            fps,
            lead: Duration::from_secs_f64(lead),
            run: Duration::from_secs_f64(run),
            pause: Duration::from_secs_f64(pause),
            tail: Duration::from_secs_f64(tail),
        })
    }

    pub fn period(&self) -> Duration {
        Duration::from_secs_f64(1.0 / f64::from(self.fps))
    }

    /// Where `since` (time since the window was shown) falls in the plan.
    pub fn phase(&self, since: Duration) -> Phase {
        let mut edge = self.lead;
        if since < edge {
            return Phase::Lead;
        }
        edge += self.run;
        if since < edge {
            return Phase::Before;
        }
        edge += self.pause;
        if since < edge {
            return Phase::Pause;
        }
        edge += self.run;
        if since < edge {
            return Phase::After;
        }
        edge += self.tail;
        if since < edge { Phase::Tail } else { Phase::Done }
    }

    /// When the presenting phase that holds `since` began, as time since the window was shown.
    pub fn phase_start(&self, phase: Phase) -> Duration {
        match phase {
            Phase::Lead => Duration::ZERO,
            Phase::Before => self.lead,
            Phase::Pause => self.lead + self.run,
            Phase::After => self.lead + self.run + self.pause,
            Phase::Tail => self.lead + self.run + self.pause + self.run,
            Phase::Done => self.lead + self.run + self.pause + self.run + self.tail,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Lead,
    Before,
    Pause,
    After,
    Tail,
    Done,
}

impl Phase {
    pub fn presents(self) -> bool {
        matches!(self, Phase::Before | Phase::After)
    }
}

/// A UTC time the way larp.log writes one: `2026-12-08T03:56:53.943610Z`.
pub fn format_utc(t: SystemTime) -> String {
    let since = t.duration_since(UNIX_EPOCH).unwrap_or_default();
    let secs = since.as_secs();
    let (days, rem) = ((secs / 86_400) as i64, secs % 86_400);
    // Civil date from days since 1970-01-01 (H. Hinnant's `civil_from_days`).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{:06}Z",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60,
        since.subsec_micros()
    )
}

/// What the program saw, for the capture check to hold PresentMon's rows against.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Report {
    pub mode: String,
    pub monitor: (u32, u32),
    pub swap_chain: (u32, u32),
    pub fps: u32,
    pub presents_before: u64,
    pub presents_after: u64,
    pub first_present: Option<SystemTime>,
    pub last_present: Option<SystemTime>,
    /// The last present before the pause and the first after it.
    pub pause_from: Option<SystemTime>,
    pub pause_to: Option<SystemTime>,
    pub present_errors: u64,
    pub error: Option<String>,
}

impl Report {
    pub fn to_json(&self) -> String {
        let time = |t: Option<SystemTime>| t.map_or("null".to_owned(), |t| format!("\"{}\"", format_utc(t)));
        let pause_ms = match (self.pause_from, self.pause_to) {
            (Some(a), Some(b)) => b.duration_since(a).map_or("null".to_owned(), |d| format!("{:.3}", d.as_secs_f64() * 1000.0)),
            _ => "null".to_owned(),
        };
        let error = self.error.as_ref().map_or("null".to_owned(), |e| format!("\"{}\"", escape(e)));
        format!(
            "{{\n  \"program\": \"present-selftest\",\n  \"mode\": \"{}\",\n  \"monitor\": [{}, {}],\n  \
             \"swap_chain\": [{}, {}],\n  \"fps\": {},\n  \"presents\": {},\n  \"presents_before_pause\": {},\n  \
             \"presents_after_pause\": {},\n  \"first_present_utc\": {},\n  \"last_present_utc\": {},\n  \
             \"pause_from_utc\": {},\n  \"pause_to_utc\": {},\n  \"pause_ms\": {},\n  \"present_errors\": {},\n  \
             \"error\": {}\n}}\n",
            escape(&self.mode),
            self.monitor.0,
            self.monitor.1,
            self.swap_chain.0,
            self.swap_chain.1,
            self.fps,
            self.presents_before + self.presents_after,
            self.presents_before,
            self.presents_after,
            time(self.first_present),
            time(self.last_present),
            time(self.pause_from),
            time(self.pause_to),
            pause_ms,
            self.present_errors,
            error,
        )
    }
}

fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(s: &str) -> Vec<String> {
        s.split_whitespace().map(str::to_owned).collect()
    }

    #[test]
    fn parses_every_flag() {
        let plan = Plan::parse(&args("--mode scaled --out r.json --fps 30 --lead-s 2 --run-s 10 --pause-s 20 --tail-s 1")).unwrap();
        assert_eq!(plan.mode, Mode::Scaled);
        assert_eq!(plan.out, "r.json");
        assert_eq!(plan.fps, 30);
        assert_eq!(
            (plan.lead, plan.run, plan.pause, plan.tail),
            (Duration::from_secs(2), Duration::from_secs(10), Duration::from_secs(20), Duration::from_secs(1))
        );
    }

    #[test]
    fn defaults_and_required_flags() {
        let plan = Plan::parse(&args("--mode native --out r.json")).unwrap();
        assert_eq!((plan.fps, plan.run, plan.pause), (60, Duration::from_secs(30), Duration::from_secs(20)));
        assert!(Plan::parse(&args("--out r.json")).unwrap_err().contains("--mode"));
        assert!(Plan::parse(&args("--mode native")).unwrap_err().contains("--out"));
    }

    #[test]
    fn refuses_what_it_does_not_know() {
        assert!(Plan::parse(&args("--mode wide --out r")).is_err());
        assert!(Plan::parse(&args("--mode native --out r --fps 0")).is_err());
        assert!(Plan::parse(&args("--mode native --out r --run-s -1")).is_err());
        assert!(Plan::parse(&args("--mode native --out r --loud")).is_err());
        assert!(Plan::parse(&args("--mode native --out")).is_err());
    }

    #[test]
    fn phases_in_order_with_their_edges() {
        let plan = Plan::parse(&args("--mode native --out r --lead-s 5 --run-s 30 --pause-s 20 --tail-s 3")).unwrap();
        let at = |s: f64| plan.phase(Duration::from_secs_f64(s));
        assert_eq!(at(0.0), Phase::Lead);
        assert_eq!(at(4.999), Phase::Lead);
        assert_eq!(at(5.0), Phase::Before);
        assert_eq!(at(35.0), Phase::Pause);
        assert_eq!(at(55.0), Phase::After);
        assert_eq!(at(85.0), Phase::Tail);
        assert_eq!(at(88.0), Phase::Done);
        assert_eq!(plan.phase_start(Phase::After), Duration::from_secs(55));
        assert!(Phase::Before.presents() && Phase::After.presents() && !Phase::Pause.presents());
    }

    #[test]
    fn swap_chain_size_by_mode() {
        assert_eq!(Mode::Native.swap_chain((2560, 1440)), (2560, 1440));
        assert_eq!(Mode::Scaled.swap_chain((2560, 1440)), (3840, 2160));
    }

    #[test]
    fn utc_like_the_log() {
        let at = |s: u64, us: u32| format_utc(UNIX_EPOCH + Duration::new(s, us * 1000));
        assert_eq!(at(0, 0), "1970-01-01T00:00:00.000000Z");
        assert_eq!(at(1_796_702_213, 943_610), "2026-12-08T03:56:53.943610Z");
        assert_eq!(at(951_868_799, 0), "2000-02-29T23:59:59.000000Z");
        assert_eq!(at(1_735_603_200, 1), "2024-12-31T00:00:00.000001Z");
    }

    #[test]
    fn report_json_counts_and_pause() {
        let t0 = UNIX_EPOCH + Duration::from_secs(1_796_702_213);
        let report = Report {
            mode: "scaled".into(),
            monitor: (2560, 1440),
            swap_chain: (3840, 2160),
            fps: 60,
            presents_before: 1800,
            presents_after: 1799,
            first_present: Some(t0),
            last_present: Some(t0 + Duration::from_secs(80)),
            pause_from: Some(t0 + Duration::from_secs(30)),
            pause_to: Some(t0 + Duration::from_millis(50_016)),
            present_errors: 0,
            error: Some("a \"quoted\" error".into()),
        };
        let json = report.to_json();
        assert!(json.contains("\"presents\": 3599,"), "{json}");
        assert!(json.contains("\"pause_ms\": 20016.000,"), "{json}");
        assert!(json.contains("\"pause_from_utc\": \"2026-12-08T03:57:23.000000Z\","), "{json}");
        assert!(json.contains("\"error\": \"a \\\"quoted\\\" error\""), "{json}");
        assert!(Report::default().to_json().contains("\"first_present_utc\": null,"));
    }
}
