//! The console's audio DSP (`chad.dll`): streams that convolve blocks of
//! float samples with an impulse response (reverb), or run other block
//! transforms, on a coprocessor.
//!
//! A title connects once with a memory block for the DSP, activates
//! streams, and submits one command per block (gains, an input and an
//! output buffer). Activation hands back a status block whose second word is
//! the ticket of the last completed command and whose fourth is its result;
//! the title checks it one block later and treats a late command as an
//! overrun. Commands complete when submitted here.
//!
//! Convolution streams are computed on the CPU:
//! - Mono 1024-sample frequency-domain streams use the scalar real-FFT
//!   overlap-save path ([`convolution`] + [`fft`]).
//! - Stereo (`channels == 2`, interleaved or deinterleaved, mono or stereo IR)
//!   and 512-frame (`frames == 0x200`) convolution streams use AVX2+FMA
//!   uniformly-partitioned overlap-add ([`convolve`]), capped at 6 s per IR
//!   with dry pass-through fallback for unrecognized IR layouts.
//! - Non-convolution block transforms or empty-IR streams output silence.
#![allow(non_snake_case)]
#![allow(clippy::not_unsafe_ptr_arg_deref)]

use std::ffi::c_void;
use std::sync::atomic::{AtomicU32, Ordering, fence};
use std::sync::{Mutex, OnceLock};

mod convolution;
mod convolve;
mod fft;

use convolution::ConvolutionState;
use convolve::{Convolver, Ramp};

use super::xasync::E_INVALIDARG;
use super::xgameruntime::{HRESULT, S_OK};
use crate::{HleModule, hle_export};

const E_POINTER: HRESULT = 0x8000_4003_u32 as i32;
const E_OUTOFMEMORY: HRESULT = 0x8007_000E_u32 as i32;

const CONVOLUTION: u32 = 1;
/// Option bits that need a stereo stream, and one convolution refuses.
const STEREO_OPTIONS: u32 = 2 | 8;
/// Stereo blocks are planar (one channel after the other); else interleaved.
const DEINTERLEAVED: u32 = 2;
/// The impulse response has two planar channels (`ir_floats` per channel).
const STEREO_RESPONSE: u32 = 8;
const NOT_FOR_CONVOLUTION: u32 = 4;

const BLOCK_SIZE: usize = 1024;
/// Console DSP sample rate (48 kHz) and 6 s maximum IR length on the mixer thread.
const DSP_RATE_HZ: f32 = 48_000.0;
const MAX_IR_SECONDS: f32 = 6.0;
const MAX_IR_TAPS: usize = (MAX_IR_SECONDS * DSP_RATE_HZ) as usize;

/// First N stream activations logged at info level; subsequent ones at debug.
static ACTIVATIONS: AtomicU32 = AtomicU32::new(0);
const LOGGED_ACTIVATIONS: u32 = 48;

/// Whether the CPU convolution reverb is enabled. Read once so the audio
/// command path does not query the process environment for every block.
fn reverb_enabled_value(value: Option<&str>) -> bool {
    !value.is_some_and(|v| {
        matches!(
            v.trim().to_ascii_lowercase().as_str(),
            "0" | "off" | "false" | "no"
        )
    })
}

fn reverb_enabled() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| {
        let enabled = reverb_enabled_value(std::env::var("LARP_DSP_REVERB").ok().as_deref());
        if !enabled {
            tracing::info!("audio DSP: CPU convolution reverb disabled; passing dry input through");
        }
        enabled
    })
}

/// Dry bypass for a convolution stream, preserving the DSP command's gain ramp.
fn dry_passthrough(input: &[f32], output: &mut [f32], gains: [f32; 2]) {
    let gain_step = (gains[1] - gains[0]) / (BLOCK_SIZE as f32);
    for i in 0..BLOCK_SIZE {
        output[i] = input[i] * (gains[0] + gain_step * i as f32);
    }
}

pub struct Dsp {
    max_streams: u32,
    active: Mutex<u32>,
}

/// What activation describes.
#[repr(C, packed)]
pub struct StreamDesc {
    kind: u32,
    options: u32,
    frames: u32,
    channels: u32,
    ir_floats: u32,
    ir: *const f32,
}

/// The status block a stream's owner polls.
#[repr(C)]
pub struct Status {
    submitted: u32,
    completed: u32,
    reserved: u32,
    result: HRESULT,
}

enum Work {
    Silence,
    Dry,
    Mono1024(Box<ConvolutionState>),
    Convolve(Box<Convolver>),
}

pub struct Stream {
    dsp: *mut Dsp,
    frames: u32,
    channels: u32,
    /// Stereo blocks interleaved (activated without `DEINTERLEAVED`).
    interleaved: bool,
    status: Box<Status>,
    work: Work,
    /// Reusable per-block scratch buffers (avoids in-place aliasing UB and heap churn).
    in_scratch: Vec<f32>,
    out_scratch: Vec<f32>,
}

fn build_work(desc: &StreamDesc) -> Work {
    let (kind, options, frames, channels, ir_floats, ir) = (
        desc.kind,
        desc.options,
        desc.frames,
        desc.channels,
        desc.ir_floats,
        desc.ir,
    );
    if kind != CONVOLUTION || ir.is_null() || ir_floats == 0 {
        return Work::Silence;
    }
    // Preserve the fast scalar real-FFT path for mono 1024-sample frequency-domain IRs.
    if channels == 1 && frames == BLOCK_SIZE as u32 {
        if let Some(state) = ConvolutionState::from_desc(desc) {
            return Work::Mono1024(Box::new(state));
        }
    }
    let known_planar = options & STEREO_RESPONSE != 0;
    let ir_channels = if known_planar { 2 } else { 1 };
    // SAFETY: `ir` is non-null with `ir_floats` floats per channel per `StreamDesc`.
    let ir_slice = unsafe { std::slice::from_raw_parts(ir, ir_floats as usize * ir_channels) };
    let p = frames as usize;
    let (analysis, decoded_blocks) =
        convolve::analyse(ir_slice, ir_channels, p, MAX_IR_TAPS, known_planar);
    let work = match analysis.layout {
        Some(convolve::Layout::Blocks) => {
            if let Some(taps) = decoded_blocks {
                Work::Convolve(Box::new(Convolver::from_taps(
                    &taps,
                    ir_channels,
                    p,
                    channels as usize,
                    MAX_IR_TAPS,
                )))
            } else {
                Work::Dry
            }
        }
        Some(layout) => Work::Convolve(Box::new(Convolver::new(
            ir_slice,
            ir_channels,
            layout,
            p,
            channels as usize,
            MAX_IR_TAPS,
        ))),
        // Unrecognized non-empty IR: pass dry rather than silencing the submix.
        None => Work::Dry,
    };
    let (what, partitions) = match &work {
        Work::Convolve(c) => ("convolved", c.partitions()),
        Work::Dry => ("dry", 0),
        _ => ("silence", 0),
    };
    let id = ACTIVATIONS.fetch_add(1, Ordering::Relaxed);
    if id < LOGGED_ACTIVATIONS {
        tracing::info!(
            stream = id,
            options,
            frames,
            channels,
            ir_channels,
            ir_floats,
            layout = ?analysis.layout,
            partitions,
            what,
            "audio DSP convolution stream"
        );
    } else {
        tracing::debug!(
            stream = id,
            options,
            frames,
            channels,
            ir_channels,
            ir_floats,
            layout = ?analysis.layout,
            partitions,
            what,
            "audio DSP convolution stream"
        );
    }
    work
}

/// One block of work.
#[repr(C)]
pub struct Command {
    gains: [f32; 2],
    input: *const f32,
    output: *mut f32,
    reserved: u64,
}

pub extern "system" fn XDspConnectWithMaximumStreamLimit(
    base: *mut c_void,
    base_length: u32,
    ir_seconds: u32,
    max_streams: u32,
    max_channels: u32,
    out: *mut *mut Dsp,
) -> HRESULT {
    if base.is_null()
        || !(0x1_0000..=0x1F40_0000).contains(&base_length)
        || ir_seconds > 0x80
        || max_streams > 0x100
        || max_channels > 2
    {
        return E_INVALIDARG;
    }
    if out.is_null() {
        return E_POINTER;
    }
    tracing::debug!(
        base_length,
        ir_seconds,
        max_streams,
        max_channels,
        "audio DSP: connected"
    );
    let dsp = Box::new(Dsp {
        max_streams,
        active: Mutex::new(0),
    });
    // SAFETY: checked non-null.
    unsafe { out.write(Box::into_raw(dsp)) };
    S_OK
}

pub extern "system" fn XDspDisconnect(dsp: *mut Dsp) -> HRESULT {
    if dsp.is_null() {
        return E_INVALIDARG;
    }
    // SAFETY: made by `XDspConnectWithMaximumStreamLimit`; disconnected
    // once, after its streams.
    drop(unsafe { Box::from_raw(dsp) });
    S_OK
}

fn valid(desc: &StreamDesc) -> bool {
    let (kind, options, frames, channels) = (desc.kind, desc.options, desc.frames, desc.channels);
    let shape = if kind == CONVOLUTION {
        (1..=2).contains(&channels)
            && matches!(frames, 0x200 | 0x400)
            && options & NOT_FOR_CONVOLUTION == 0
    } else {
        channels == 1 && matches!(frames, 0x200 | 0x400 | 0x800)
    };
    shape && (options & STEREO_OPTIONS == 0 || channels == 2)
}

pub extern "system" fn XDspActivate(
    dsp: *mut Dsp,
    desc: *const StreamDesc,
    status: *mut *const Status,
    stream: *mut *mut Stream,
) -> HRESULT {
    if status.is_null() || stream.is_null() {
        return E_POINTER;
    }
    if dsp.is_null() || desc.is_null() {
        return E_INVALIDARG;
    }
    // SAFETY: checked non-null; the title passes its description.
    let desc = unsafe { &*desc };
    if !valid(desc) {
        return E_INVALIDARG;
    }
    let (kind, options, frames, channels) = (desc.kind, desc.options, desc.frames, desc.channels);
    tracing::trace!(
        kind,
        options,
        frames,
        channels,
        "audio DSP stream: activated"
    );
    {
        // SAFETY: a connection from `XDspConnectWithMaximumStreamLimit`.
        let dsp = unsafe { &*dsp };
        let mut active = dsp.active.lock().unwrap_or_else(|e| e.into_inner());
        if *active >= dsp.max_streams {
            return E_OUTOFMEMORY;
        }
        *active += 1;
    }
    let work = build_work(desc);
    let samples = (desc.frames * desc.channels) as usize;
    let new = Box::new(Stream {
        dsp,
        frames: desc.frames,
        channels: desc.channels,
        interleaved: desc.channels == 2 && options & DEINTERLEAVED == 0,
        status: Box::new(Status {
            submitted: 0,
            completed: 0,
            reserved: 0,
            result: S_OK,
        }),
        work,
        in_scratch: vec![0.0f32; samples],
        out_scratch: vec![0.0f32; samples],
    });
    // SAFETY: checked non-null.
    unsafe {
        status.write(&*new.status);
        stream.write(Box::into_raw(new));
    }
    S_OK
}

pub extern "system" fn XDspDeactivate(stream: *mut Stream) -> HRESULT {
    if stream.is_null() {
        return E_INVALIDARG;
    }
    // SAFETY: made by `XDspActivate`; deactivated once.
    let stream = unsafe { Box::from_raw(stream) };
    // SAFETY: the connection outlives its streams.
    let dsp = unsafe { &*stream.dsp };
    *dsp.active.lock().unwrap_or_else(|e| e.into_inner()) -= 1;
    S_OK
}

/// Processes one block and publishes completion: mono 1024-sample streams use
/// the scalar real-FFT path; stereo and 512-frame streams use AVX2+FMA OLA
/// convolution; non-convolution or empty-IR streams output silence.
pub extern "system" fn XDspSubmitCommand(
    stream: *mut Stream,
    command: *const Command,
    ticket: *mut u32,
) -> HRESULT {
    if stream.is_null() || command.is_null() {
        return E_INVALIDARG;
    }
    // SAFETY: a stream from `XDspActivate`, the title's command.
    let (stream, command) = unsafe { (&mut *stream, &*command) };
    if !command.output.is_null() {
        let frames = stream.frames as usize;
        let channels = stream.channels as usize;
        let samples = frames * channels;
        let has_input = !command.input.is_null();
        if has_input {
            // SAFETY: copy input into `in_scratch` before mutating `output`
            // because the title submits in-place (`input == output`). Replace
            // non-finite samples with 0.0 so a transient NaN/Inf cannot poison
            // the convolution history ring or overlap tail for 6 s.
            let raw_in = unsafe { std::slice::from_raw_parts(command.input, samples) };
            let finite = |v: f32| if v.is_finite() { v } else { 0.0 };
            stream.in_scratch.resize(samples, 0.0);
            if stream.interleaved {
                let (left, right) = stream.in_scratch.split_at_mut(frames);
                for (i, pair) in raw_in.chunks_exact(2).enumerate() {
                    left[i] = finite(pair[0]);
                    right[i] = finite(pair[1]);
                }
            } else {
                for (dst, &src) in stream.in_scratch.iter_mut().zip(raw_in) {
                    *dst = finite(src);
                }
            }
        }
        stream.out_scratch.resize(samples, 0.0);
        let ramp = Ramp {
            begin: command.gains[0],
            end: command.gains[1],
        };
        match (&mut stream.work, has_input) {
            (Work::Mono1024(conv), true) if reverb_enabled() => {
                conv.process(&stream.in_scratch, &mut stream.out_scratch, command.gains);
            }
            (Work::Convolve(conv), true) if reverb_enabled() => {
                conv.process(&stream.in_scratch, &mut stream.out_scratch, ramp);
            }
            // The reverb bypass (upstream #2023): the mono 1024-frame stream passes dry as
            // upstream's does; every other stream takes the dry path below.
            (Work::Mono1024(_), true) => {
                dry_passthrough(&stream.in_scratch, &mut stream.out_scratch, command.gains);
            }
            (Work::Dry | Work::Convolve(_), true) => {
                for ch in 0..channels {
                    let base = ch * frames;
                    let inp = &stream.in_scratch[base..base + frames];
                    let out = &mut stream.out_scratch[base..base + frames];
                    for (i, (o, &v)) in out.iter_mut().zip(inp).enumerate() {
                        *o = v * ramp.at(i, frames);
                    }
                }
            }
            _ => {
                stream.out_scratch.fill(0.0);
            }
        }
        // SAFETY: the title's output buffer holds one block of the stream.
        let output = unsafe { std::slice::from_raw_parts_mut(command.output, samples) };
        if stream.interleaved {
            let (left, right) = stream.out_scratch.split_at(frames);
            for (i, pair) in output.chunks_exact_mut(2).enumerate() {
                pair[0] = left[i];
                pair[1] = right[i];
            }
        } else {
            output.copy_from_slice(&stream.out_scratch);
        }
    }
    let status = &mut *stream.status;
    let next = status.submitted.wrapping_add(1);
    // SAFETY: the status block is read by title code on other threads; the
    // release fence ensures output samples are visible before `completed`.
    unsafe {
        std::ptr::write_volatile(&mut status.submitted, next);
        std::ptr::write_volatile(&mut status.result, S_OK);
        fence(Ordering::Release);
        std::ptr::write_volatile(&mut status.completed, next);
    }
    if !ticket.is_null() {
        // SAFETY: optional out parameter.
        unsafe { ticket.write(next) };
    }
    S_OK
}

pub(crate) fn module() -> HleModule {
    HleModule {
        name: "dsp",
        dlls: &["chad.dll"],
        exports: vec![
            hle_export!(XDspConnectWithMaximumStreamLimit),
            hle_export!(XDspDisconnect),
            hle_export!(XDspActivate),
            hle_export!(XDspDeactivate),
            hle_export!(XDspSubmitCommand),
        ],
    }
}

#[cfg(test)]
pub(super) fn test_desc(kind: u32, frames: u32, channels: u32, ir: &[f32]) -> StreamDesc {
    StreamDesc {
        kind,
        options: 0,
        frames,
        channels,
        ir_floats: ir.len() as u32,
        ir: if ir.is_empty() {
            std::ptr::null()
        } else {
            ir.as_ptr()
        },
    }
}

#[cfg(test)]
mod tests {
    use super::fft::{FFT_SIZE, IFFT_SCALE};
    use super::*;

    #[test]
    fn reverb_switch_defaults_on_and_accepts_off_values() {
        assert!(reverb_enabled_value(None));
        assert!(reverb_enabled_value(Some("1")));
        assert!(reverb_enabled_value(Some("true")));
        assert!(!reverb_enabled_value(Some("0")));
        assert!(!reverb_enabled_value(Some("off")));
        assert!(!reverb_enabled_value(Some(" false ")));
    }

    #[test]
    fn dry_bypass_preserves_input_and_gain_ramp() {
        let input = vec![1.0f32; BLOCK_SIZE];
        let mut output = vec![0.0f32; BLOCK_SIZE];
        dry_passthrough(&input, &mut output, [0.25, 0.75]);
        assert!((output[0] - 0.25).abs() < 1e-6);
        assert!((output[BLOCK_SIZE - 1] - (0.25 + 0.5 * 1023.0 / 1024.0)).abs() < 1e-6);
    }

    #[test]
    fn unsupported_modes_output_silence_and_publish_completion() {
        let mut dsp_mem = vec![0u8; 0x1_0000];
        let mut dsp = std::ptr::null_mut();
        let hr = XDspConnectWithMaximumStreamLimit(
            dsp_mem.as_mut_ptr().cast(),
            dsp_mem.len() as u32,
            1,
            4,
            2,
            &mut dsp,
        );
        assert_eq!(hr, S_OK);
        assert!(!dsp.is_null());

        for (kind, frames, channels, ir) in [
            (CONVOLUTION, BLOCK_SIZE as u32, 2, &[][..]),
            (2, BLOCK_SIZE as u32, 1, &[][..]),
        ] {
            let desc = test_desc(kind, frames, channels, ir);
            let mut status_ptr = std::ptr::null();
            let mut stream = std::ptr::null_mut();
            assert_eq!(XDspActivate(dsp, &desc, &mut status_ptr, &mut stream), S_OK);
            assert!(!status_ptr.is_null());
            assert!(!stream.is_null());

            let samples = (frames * channels) as usize;
            let input = vec![1.0f32; samples];
            let mut output = vec![1.0f32; samples + 16];
            let cmd = Command {
                gains: [1.0, 1.0],
                input: input.as_ptr(),
                output: output.as_mut_ptr(),
                reserved: 0,
            };
            let mut ticket = 0u32;
            assert_eq!(XDspSubmitCommand(stream, &cmd, &mut ticket), S_OK);
            assert_eq!(ticket, 1);
            assert!(output[..samples].iter().all(|&s| s == 0.0));
            assert!(output[samples..].iter().all(|&s| s == 1.0));

            // SAFETY: `status_ptr` points to the stream's live status block until deactivation.
            let status = unsafe { &*status_ptr };
            assert_eq!(status.submitted, 1);
            assert_eq!(status.completed, 1);
            assert_eq!(status.result, S_OK);

            assert_eq!(XDspDeactivate(stream), S_OK);
        }

        assert_eq!(XDspDisconnect(dsp), S_OK);
    }

    #[test]
    fn active_mono_convolution_runs_through_submit_command() {
        let mut dsp_mem = vec![0u8; 0x1_0000];
        let mut dsp = std::ptr::null_mut();
        assert_eq!(
            XDspConnectWithMaximumStreamLimit(
                dsp_mem.as_mut_ptr().cast(),
                dsp_mem.len() as u32,
                1,
                4,
                2,
                &mut dsp,
            ),
            S_OK
        );

        let mut ir = vec![0.0f32; FFT_SIZE];
        ir[2 * 4] = 1.0;
        let desc = test_desc(CONVOLUTION, BLOCK_SIZE as u32, 1, &ir);
        let mut status_ptr = std::ptr::null();
        let mut stream = std::ptr::null_mut();
        assert_eq!(XDspActivate(dsp, &desc, &mut status_ptr, &mut stream), S_OK);

        let mut input = vec![0.0f32; BLOCK_SIZE];
        input[0] = 1.0;
        let mut output = vec![0.0f32; BLOCK_SIZE];
        let cmd = Command {
            gains: [0.25, 0.75],
            input: input.as_ptr(),
            output: output.as_mut_ptr(),
            reserved: 0,
        };
        let mut ticket = 0u32;
        assert_eq!(XDspSubmitCommand(stream, &cmd, &mut ticket), S_OK);
        assert_eq!(ticket, 1);

        // SAFETY: `status_ptr` points to the stream's live status block until deactivation.
        let status = unsafe { &*status_ptr };
        assert_eq!(
            (status.submitted, status.completed, status.result),
            (1, 1, S_OK)
        );

        for (i, &sample) in output.iter().enumerate() {
            let n = (BLOCK_SIZE + i) as f32;
            let gain = 0.25 + 0.5 * (i as f32 / BLOCK_SIZE as f32);
            let expected = 2.0
                * (2.0 * std::f32::consts::PI * 4.0 * n / FFT_SIZE as f32).cos()
                * IFFT_SCALE
                * gain;
            assert!(
                (sample - expected).abs() < 1e-5,
                "sample {i}: {sample} vs {expected}"
            );
        }

        assert_eq!(XDspDeactivate(stream), S_OK);
        assert_eq!(XDspDisconnect(dsp), S_OK);
    }

    #[test]
    fn stereo_interleaved_and_deinterleaved_convolution_works_in_place() {
        let mut dsp_mem = vec![0u8; 0x1_0000];
        let mut dsp = std::ptr::null_mut();
        assert_eq!(
            XDspConnectWithMaximumStreamLimit(
                dsp_mem.as_mut_ptr().cast(),
                dsp_mem.len() as u32,
                24,
                8,
                2,
                &mut dsp,
            ),
            S_OK
        );

        // 1) Deinterleaved stereo 1024-frame with mono delay-3 IR, in-place.
        let mut ir = vec![0.0f32; 0x800];
        ir[3] = 0.5;
        let desc = StreamDesc {
            kind: CONVOLUTION,
            options: DEINTERLEAVED,
            frames: 0x400,
            channels: 2,
            ir_floats: ir.len() as u32,
            ir: ir.as_ptr(),
        };
        let (mut status_ptr, mut stream) = (std::ptr::null(), std::ptr::null_mut());
        assert_eq!(XDspActivate(dsp, &desc, &mut status_ptr, &mut stream), S_OK);
        let mut block: Vec<f32> = (0..0x800).map(|i| (i % 7) as f32 / 7.0).collect();
        let original = block.clone();
        let cmd = Command {
            gains: [1.0, 1.0],
            input: block.as_ptr(),
            output: block.as_mut_ptr(),
            reserved: 0,
        };
        let mut ticket = 0;
        assert_eq!(XDspSubmitCommand(stream, &cmd, &mut ticket), S_OK);
        for ch in 0..2 {
            let (got, sent) = (&block[ch * 0x400..][..0x400], &original[ch * 0x400..][..0x400]);
            assert!(got[..3].iter().all(|v| v.abs() < 1e-5));
            for i in 3..0x400 {
                assert!((got[i] - 0.5 * sent[i - 3]).abs() < 1e-4);
            }
        }
        assert_eq!(XDspDeactivate(stream), S_OK);

        // 2) Interleaved stereo 512-frame with stereo block-format IR + gain ramp, in-place.
        let p = 0x200usize;
        let blocks = 4;
        let per = blocks * 2 * p;
        let mut stereo_ir = vec![0.0f32; 2 * per];
        let tau = 2.0 * std::f64::consts::PI;
        for (c, (delay, gain)) in [(0usize, 1.0f64), (2, 0.5)].into_iter().enumerate() {
            for b in 0..p {
                for (k, at) in [(0usize, p + delay), (1, delay)] {
                    let a = -tau * (at * b) as f64 / (2 * p) as f64;
                    stereo_ir[c * per + k * 2 * p + 2 * b] = (gain * a.cos()) as f32;
                    stereo_ir[c * per + k * 2 * p + 2 * b + 1] =
                        if b == 0 { 0.0 } else { (gain * a.sin()) as f32 };
                }
            }
        }
        let desc2 = StreamDesc {
            kind: CONVOLUTION,
            options: STEREO_RESPONSE,
            frames: p as u32,
            channels: 2,
            ir_floats: per as u32,
            ir: stereo_ir.as_ptr(),
        };
        assert_eq!(XDspActivate(dsp, &desc2, &mut status_ptr, &mut stream), S_OK);
        let left = |j: usize| 0.25 + (j % 5) as f32 / 10.0;
        let right = |j: usize| (j % 7) as f32 / 7.0 - 0.5;
        let mut inter: Vec<f32> = (0..p).flat_map(|j| [left(j), right(j)]).collect();
        let cmd2 = Command {
            gains: [1.0, 0.0],
            input: inter.as_ptr(),
            output: inter.as_mut_ptr(),
            reserved: 0,
        };
        assert_eq!(XDspSubmitCommand(stream, &cmd2, &mut ticket), S_OK);
        for j in 0..p {
            let scale = 1.0 - j as f32 / p as f32;
            let want_r = if j >= 2 { 0.5 * right(j - 2) } else { 0.0 };
            assert!((inter[2 * j] - left(j) * scale).abs() < 1e-3, "left {j}");
            assert!((inter[2 * j + 1] - want_r * scale).abs() < 1e-3, "right {j}");
        }
        assert_eq!(XDspDeactivate(stream), S_OK);
        assert_eq!(XDspDisconnect(dsp), S_OK);
    }

    #[test]
    fn non_finite_input_samples_are_sanitized_before_convolution() {
        let mut dsp_mem = vec![0u8; 0x1_0000];
        let mut dsp = std::ptr::null_mut();
        assert_eq!(
            XDspConnectWithMaximumStreamLimit(
                dsp_mem.as_mut_ptr().cast(),
                dsp_mem.len() as u32,
                2,
                4,
                2,
                &mut dsp,
            ),
            S_OK
        );
        // Short time-domain mono 1024 IR (< 2048 floats): unit impulse.
        let mut ir = vec![0.0f32; 64];
        ir[0] = 1.0;
        let desc = test_desc(CONVOLUTION, BLOCK_SIZE as u32, 1, &ir);
        let (mut status_ptr, mut stream) = (std::ptr::null(), std::ptr::null_mut());
        assert_eq!(XDspActivate(dsp, &desc, &mut status_ptr, &mut stream), S_OK);

        let mut block = vec![0.5f32; BLOCK_SIZE];
        block[0] = f32::NAN;
        block[17] = f32::INFINITY;
        let cmd = Command {
            gains: [1.0, 1.0],
            input: block.as_ptr(),
            output: block.as_mut_ptr(),
            reserved: 0,
        };
        let mut ticket = 0;
        assert_eq!(XDspSubmitCommand(stream, &cmd, &mut ticket), S_OK);
        assert!(block.iter().all(|v| v.is_finite()), "output must remain finite");
        assert!(block[0].abs() < 1e-5);
        assert!((block[1] - 0.5).abs() < 1e-4);

        assert_eq!(XDspDeactivate(stream), S_OK);
        assert_eq!(XDspDisconnect(dsp), S_OK);
    }
}

/// Sizes and offsets matching GDK `xdspaudio.h`.
#[cfg(test)]
mod abi {
    use super::*;

    #[test]
    fn layouts_match_the_console() {
        assert_layout!(StreamDesc, 28, {
            kind: 0,
            options: 4,
            frames: 8,
            channels: 12,
            ir_floats: 16,
            ir: 20,
        });
        assert_layout!(Status, 16, {
            submitted: 0,
            completed: 4,
            reserved: 8,
            result: 12,
        });
        assert_layout!(Command, 32, {
            gains: 0,
            input: 8,
            output: 16,
            reserved: 24,
        });
    }
}
