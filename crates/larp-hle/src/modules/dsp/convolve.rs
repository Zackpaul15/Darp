//! Uniformly partitioned overlap-add (OLA) convolution for `chad.dll` stereo
//! and 512-frame convolution streams, with AVX2+FMA FFT and spectral MAC.
//!
//! Ported from ReVIctory (`victory-hle/src/modules/dsp/convolve.rs`).
//!
//! The console's DSP takes impulse responses in the frequency domain
//! ([`Layout::Blocks`]): per channel, one channel after the other, blocks of
//! `P` complex values (real and imaginary interleaved), where block `k` holds
//! bins `0..P` of the `2P`-point FFT of taps `(k - 1) P .. (k + 1) P`
//! (the previous partition, then this one; taps before 0 are zero). The
//! Nyquist bin is omitted. A response of `S` partitions takes `S + 2` blocks;
//! a trailing block starting with `0xFFFFACE1` is a hardware reduction table
//! and is skipped.
//!
//! Because each block repeats the prior partition in its first half, the
//! omitted Nyquist bin is recovered exactly ([`blocks_to_samples`]) and
//! removed from the second half, yielding exact time-domain taps that are
//! then partitioned and convolved via overlap-add. Plain time-domain sample
//! responses ([`Layout::Samples`]) are also supported.

/// An in-place iterative radix-2 FFT over split real and imaginary parts.
pub(super) struct Fft {
    n: usize,
    /// Stage-contiguous twiddles for `half = 1, 2, 4, ..., n/2` at offset `half - 1`.
    cos: Vec<f32>,
    sin: Vec<f32>,
    neg_sin: Vec<f32>,
    /// Bit-reversal swap pairs `(i, rev[i])` with `i < rev[i]`.
    swaps: Vec<(u32, u32)>,
}

impl Fft {
    pub(super) fn new(n: usize) -> Fft {
        assert!(n.is_power_of_two() && n >= 2);
        let bits = n.trailing_zeros();
        let swaps: Vec<(u32, u32)> = (0..n as u32)
            .filter_map(|i| {
                let j = i.reverse_bits() >> (32 - bits);
                (i < j).then_some((i, j))
            })
            .collect();
        let mut cos = Vec::with_capacity(n - 1);
        let mut sin = Vec::with_capacity(n - 1);
        let mut neg_sin = Vec::with_capacity(n - 1);
        let mut half = 1usize;
        while half < n {
            for k in 0..half {
                let a = -std::f64::consts::PI * k as f64 / half as f64;
                let s = a.sin() as f32;
                cos.push(a.cos() as f32);
                sin.push(s);
                neg_sin.push(-s);
            }
            half *= 2;
        }
        Fft {
            n,
            cos,
            sin,
            neg_sin,
            swaps,
        }
    }

    /// Forward transform (no scaling); `inverse` conjugates the twiddles
    /// and scales by `1 / n`.
    pub(super) fn run(&self, re: &mut [f32], im: &mut [f32], inverse: bool) {
        let n = self.n;
        assert!(re.len() == n && im.len() == n);
        for &(i, j) in &self.swaps {
            re.swap(i as usize, j as usize);
            im.swap(i as usize, j as usize);
        }
        let sin_tbl = if inverse { &self.neg_sin } else { &self.sin };
        #[cfg(target_arch = "x86_64")]
        if std::arch::is_x86_feature_detected!("avx2")
            && std::arch::is_x86_feature_detected!("fma")
        {
            // SAFETY: runtime check confirmed AVX2 + FMA; `re` and `im` have length `n`.
            unsafe {
                fft_stages_avx2(n, re, im, &self.cos, sin_tbl, inverse);
            }
            return;
        }
        fft_stages_scalar(n, re, im, &self.cos, sin_tbl, inverse);
    }
}

#[inline]
fn fft_stages_small(n: usize, re: &mut [f32], im: &mut [f32], inverse: bool) {
    // Stage 1: len = 2, half = 1, twiddle = (1, 0).
    for start in (0..n).step_by(2) {
        let (ra, rb) = (re[start], re[start + 1]);
        let (ia, ib) = (im[start], im[start + 1]);
        re[start] = ra + rb;
        re[start + 1] = ra - rb;
        im[start] = ia + ib;
        im[start + 1] = ia - ib;
    }
    // Stage 2: len = 4, half = 2, twiddles = (1, 0) and (0, +/-1).
    if n >= 4 {
        if inverse {
            for start in (0..n).step_by(4) {
                let (ra0, rb0) = (re[start], re[start + 2]);
                let (ia0, ib0) = (im[start], im[start + 2]);
                re[start] = ra0 + rb0;
                re[start + 2] = ra0 - rb0;
                im[start] = ia0 + ib0;
                im[start + 2] = ia0 - ib0;

                let (ra1, rb1) = (re[start + 1], re[start + 3]);
                let (ia1, ib1) = (im[start + 1], im[start + 3]);
                re[start + 1] = ra1 - ib1;
                re[start + 3] = ra1 + ib1;
                im[start + 1] = ia1 + rb1;
                im[start + 3] = ia1 - rb1;
            }
        } else {
            for start in (0..n).step_by(4) {
                let (ra0, rb0) = (re[start], re[start + 2]);
                let (ia0, ib0) = (im[start], im[start + 2]);
                re[start] = ra0 + rb0;
                re[start + 2] = ra0 - rb0;
                im[start] = ia0 + ib0;
                im[start + 2] = ia0 - ib0;

                let (ra1, rb1) = (re[start + 1], re[start + 3]);
                let (ia1, ib1) = (im[start + 1], im[start + 3]);
                re[start + 1] = ra1 + ib1;
                re[start + 3] = ra1 - ib1;
                im[start + 1] = ia1 - rb1;
                im[start + 3] = ia1 + rb1;
            }
        }
    }
}

fn fft_stages_scalar(
    n: usize,
    re: &mut [f32],
    im: &mut [f32],
    cos: &[f32],
    sin: &[f32],
    inverse: bool,
) {
    fft_stages_small(n, re, im, inverse);
    let mut half = 4;
    while half < n {
        let len = half * 2;
        let wrs = &cos[half - 1..half - 1 + half];
        let wis = &sin[half - 1..half - 1 + half];
        for start in (0..n).step_by(len) {
            for k in 0..half {
                let (wr, wi) = (wrs[k], wis[k]);
                let (a, b) = (start + k, start + k + half);
                let tr = re[b] * wr - im[b] * wi;
                let ti = re[b] * wi + im[b] * wr;
                re[b] = re[a] - tr;
                im[b] = im[a] - ti;
                re[a] += tr;
                im[a] += ti;
            }
        }
        half = len;
    }
    if inverse {
        let scale = 1.0 / n as f32;
        re.iter_mut().chain(im.iter_mut()).for_each(|v| *v *= scale);
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn fft_stages_avx2(
    n: usize,
    re: &mut [f32],
    im: &mut [f32],
    cos: &[f32],
    sin: &[f32],
    inverse: bool,
) {
    use std::arch::x86_64::*;

    fft_stages_small(n, re, im, inverse);

    // Stage 3: len = 8, half = 4 (4-wide SSE/AVX butterfly).
    if n >= 8 {
        let wr = unsafe { _mm_loadu_ps(cos.as_ptr().add(3)) };
        let wi = unsafe { _mm_loadu_ps(sin.as_ptr().add(3)) };
        let rp = re.as_mut_ptr();
        let ip = im.as_mut_ptr();
        for start in (0..n).step_by(8) {
            unsafe {
                let ra = _mm_loadu_ps(rp.add(start));
                let ia = _mm_loadu_ps(ip.add(start));
                let rb = _mm_loadu_ps(rp.add(start + 4));
                let ib = _mm_loadu_ps(ip.add(start + 4));
                let tr = _mm_fmsub_ps(rb, wr, _mm_mul_ps(ib, wi));
                let ti = _mm_fmadd_ps(rb, wi, _mm_mul_ps(ib, wr));
                _mm_storeu_ps(rp.add(start), _mm_add_ps(ra, tr));
                _mm_storeu_ps(ip.add(start), _mm_add_ps(ia, ti));
                _mm_storeu_ps(rp.add(start + 4), _mm_sub_ps(ra, tr));
                _mm_storeu_ps(ip.add(start + 4), _mm_sub_ps(ia, ti));
            }
        }
    }

    // Stages with half >= 8: 8-wide AVX2+FMA butterflies.
    let mut half = 8usize;
    let rp = re.as_mut_ptr();
    let ip = im.as_mut_ptr();
    while half < n {
        let len = half * 2;
        let wrp = unsafe { cos.as_ptr().add(half - 1) };
        let wip = unsafe { sin.as_ptr().add(half - 1) };
        for start in (0..n).step_by(len) {
            let mut k = 0usize;
            while k < half {
                unsafe {
                    let wr = _mm256_loadu_ps(wrp.add(k));
                    let wi = _mm256_loadu_ps(wip.add(k));
                    let ra = _mm256_loadu_ps(rp.add(start + k));
                    let ia = _mm256_loadu_ps(ip.add(start + k));
                    let rb = _mm256_loadu_ps(rp.add(start + k + half));
                    let ib = _mm256_loadu_ps(ip.add(start + k + half));
                    let tr = _mm256_fmsub_ps(rb, wr, _mm256_mul_ps(ib, wi));
                    let ti = _mm256_fmadd_ps(rb, wi, _mm256_mul_ps(ib, wr));
                    _mm256_storeu_ps(rp.add(start + k), _mm256_add_ps(ra, tr));
                    _mm256_storeu_ps(ip.add(start + k), _mm256_add_ps(ia, ti));
                    _mm256_storeu_ps(rp.add(start + k + half), _mm256_sub_ps(ra, tr));
                    _mm256_storeu_ps(ip.add(start + k + half), _mm256_sub_ps(ia, ti));
                }
                k += 8;
            }
        }
        half = len;
    }

    if inverse {
        let scale = 1.0 / n as f32;
        if n >= 8 {
            let vs = _mm256_set1_ps(scale);
            let mut i = 0usize;
            while i < n {
                unsafe {
                    _mm256_storeu_ps(rp.add(i), _mm256_mul_ps(_mm256_loadu_ps(rp.add(i)), vs));
                    _mm256_storeu_ps(ip.add(i), _mm256_mul_ps(_mm256_loadu_ps(ip.add(i)), vs));
                }
                i += 8;
            }
        } else {
            re.iter_mut().chain(im.iter_mut()).for_each(|v| *v *= scale);
        }
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn mac_bins_avx2(
    re: &mut [f32],
    im: &mut [f32],
    xr: &[f32],
    xi: &[f32],
    hr: &[f32],
    hi: &[f32],
) {
    use std::arch::x86_64::*;

    let bins = re.len();
    let chunks = bins & !7;
    let rp = re.as_mut_ptr();
    let ip = im.as_mut_ptr();
    let xrp = xr.as_ptr();
    let xip = xi.as_ptr();
    let hrp = hr.as_ptr();
    let hip = hi.as_ptr();
    let mut b = 0usize;
    while b < chunks {
        unsafe {
            let ar = _mm256_loadu_ps(xrp.add(b));
            let ai = _mm256_loadu_ps(xip.add(b));
            let br = _mm256_loadu_ps(hrp.add(b));
            let bi = _mm256_loadu_ps(hip.add(b));
            let yr = _mm256_loadu_ps(rp.add(b));
            let yi = _mm256_loadu_ps(ip.add(b));
            let yr = _mm256_fnmadd_ps(ai, bi, _mm256_fmadd_ps(ar, br, yr));
            let yi = _mm256_fmadd_ps(ai, br, _mm256_fmadd_ps(ar, bi, yi));
            _mm256_storeu_ps(rp.add(b), yr);
            _mm256_storeu_ps(ip.add(b), yi);
        }
        b += 8;
    }
    while b < bins {
        let (ar, ai) = (xr[b], xi[b]);
        let (br, bi) = (hr[b], hi[b]);
        re[b] += ar * br - ai * bi;
        im[b] += ar * bi + ai * br;
        b += 1;
    }
}

/// How an impulse response is laid out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Layout {
    /// Time-domain samples; with two channels, `planar` is one channel after
    /// the other (else interleaved).
    Samples { planar: bool },
    /// The console's frequency-domain blocks (see module doc).
    Blocks,
}

/// The first word of a hardware reduction table block.
pub(super) const REDUCTION_SIGNATURE: u32 = 0xFFFF_ACE1;

/// Largest relative difference between repeated halves of blocks for a
/// response to be recognized as [`Layout::Blocks`].
const BLOCKS_MISMATCH: f32 = 0.02;

/// What [`analyse`] found in an impulse response.
#[derive(Debug, Clone, Copy)]
pub(super) struct Analysis {
    /// No NaN or infinity outside reduction tables.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(super) finite: bool,
    /// The layout it most likely has; `None` when it looks like neither.
    pub(super) layout: Option<Layout>,
    /// Read as blocks: `(blocks_per_channel, has_reduction_table, mismatch)`.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(super) blocks: Option<(usize, bool, f32)>,
}

/// Inspects `ir` (`channels` channels) for streams of `p`-frame blocks,
/// decoding at most `max_taps` per channel in a single pass. When
/// `known_planar` is true (e.g. `STEREO_RESPONSE`), time-domain fallback
/// always uses planar layout instead of guessing with [`looks_planar`].
pub(super) fn analyse(
    ir: &[f32],
    channels: usize,
    p: usize,
    max_taps: usize,
    known_planar: bool,
) -> (Analysis, Option<Taps>) {
    let blocks = blocks_to_samples(ir, channels, p, max_taps);
    let table = |i: usize| {
        let block = 2 * p;
        let per = ir.len() / channels.max(1);
        blocks.as_ref().is_some_and(|b| b.reduction) && per >= block && i % per >= per - block
    };
    let finite = ir
        .iter()
        .enumerate()
        .all(|(i, v)| v.is_finite() || table(i));
    let peak = ir
        .iter()
        .map(|v| if v.is_finite() { v.abs() } else { 0.0 })
        .fold(0.0f32, f32::max);
    let layout = if ir.is_empty() {
        None
    } else if blocks
        .as_ref()
        .is_some_and(|b| b.mismatch <= BLOCKS_MISMATCH)
    {
        Some(Layout::Blocks)
    } else if finite && peak <= 4.0 {
        Some(Layout::Samples {
            planar: channels == 2 && (known_planar || looks_planar(ir)),
        })
    } else {
        None
    };
    let analysis = Analysis {
        finite,
        layout,
        blocks: blocks.as_ref().map(|b| (b.blocks, b.reduction, b.mismatch)),
    };
    (analysis, blocks)
}

/// A response reconstructed from frequency-domain blocks.
pub(super) struct Taps {
    /// Per channel, one after the other, equal tap count per channel.
    pub(super) samples: Vec<f32>,
    /// Blocks per channel, reduction table included.
    pub(super) blocks: usize,
    pub(super) reduction: bool,
    /// Relative RMS mismatch between repeated partition halves.
    pub(super) mismatch: f32,
}

/// Reads `ir` (`channels` channels of [`Layout::Blocks`] for `p`-frame
/// streams) back into time-domain taps, stopping after `max_taps` per channel
/// so long IRs are never decoded past the cap; `None` when its length is not
/// whole blocks. Non-finite values are treated as zero.
pub(super) fn blocks_to_samples(
    ir: &[f32],
    channels: usize,
    p: usize,
    max_taps: usize,
) -> Option<Taps> {
    let channels = channels.clamp(1, 2);
    let block = 2 * p;
    let n = 2 * p;
    let per = ir.len() / channels;
    if p < 2 || !p.is_power_of_two() || per < block || !per.is_multiple_of(block) {
        return None;
    }
    let fft = Fft::new(n);
    let (mut re, mut im) = (vec![0.0f32; n], vec![0.0f32; n]);
    let sign = |j: usize| if j.is_multiple_of(2) { 1.0f32 } else { -1.0 };
    let finite = |v: f32| if v.is_finite() { v } else { 0.0 };
    let (mut residue, mut energy) = (0.0f64, 0.0f64);
    let mut reduction = false;
    let max_blocks = max_taps.div_ceil(p).max(1);
    let mut chans: Vec<Vec<f32>> = Vec::with_capacity(channels);
    for c in 0..channels {
        let chan = &ir[c * per..][..per];
        let mut count = per / block;
        if chan[(count - 1) * block].to_bits() == REDUCTION_SIGNATURE {
            reduction = true;
            count -= 1;
        }
        let decode_count = count.min(max_blocks);
        let mut prev = vec![0.0f32; p];
        let mut taps = Vec::with_capacity(decode_count * p);
        for k in 0..decode_count {
            let b = &chan[k * block..][..block];
            for j in 0..p {
                re[j] = finite(b[2 * j]);
                im[j] = finite(b[2 * j + 1]);
            }
            // Real signal: zero imaginary DC; Nyquist omitted.
            im[0] = 0.0;
            re[p] = 0.0;
            im[p] = 0.0;
            for j in 1..p {
                re[n - j] = re[j];
                im[n - j] = -im[j];
            }
            fft.run(&mut re, &mut im, true);
            // The omitted Nyquist bin contributes an alternating constant;
            // recover it from the first half against the known previous partition.
            let alt = (0..p).map(|j| (re[j] - prev[j]) * sign(j)).sum::<f32>() / p as f32;
            for j in 0..p {
                let d = re[j] - prev[j] - alt * sign(j);
                residue += (d * d) as f64;
            }
            for j in 0..p {
                prev[j] = re[p + j] - alt * sign(p + j);
                energy += (prev[j] * prev[j]) as f64;
            }
            taps.extend_from_slice(&prev);
        }
        chans.push(taps);
    }
    // Trim trailing silent partitions.
    let peak = chans.iter().flatten().fold(0.0f32, |m, v| m.max(v.abs()));
    let len = chans
        .iter()
        .map(|t| {
            t.iter()
                .rposition(|v| v.abs() > peak * 1e-6)
                .map_or(0, |i| i + 1)
        })
        .max()
        .unwrap_or(0)
        .div_ceil(p)
        .max(1)
        * p;
    let mut samples = Vec::with_capacity(len * channels);
    for t in &chans {
        samples.extend_from_slice(&t[..len.min(t.len())]);
        samples.resize(samples.len() + len.saturating_sub(t.len()), 0.0);
    }
    let mismatch = if energy > 0.0 {
        (residue / energy).sqrt() as f32
    } else if residue > 0.0 {
        f32::INFINITY
    } else {
        0.0
    };
    Some(Taps {
        samples,
        blocks: per / block,
        reduction,
        mismatch,
    })
}

/// Per-block linear output gain ramp, applied identically to every channel.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Ramp {
    pub(super) begin: f32,
    pub(super) end: f32,
}

impl Ramp {
    #[cfg(test)]
    pub(super) const ONE: Ramp = Ramp {
        begin: 1.0,
        end: 1.0,
    };

    #[inline]
    pub(super) fn at(&self, frame: usize, frames: usize) -> f32 {
        if self.begin == 1.0 && self.end == 1.0 {
            1.0
        } else {
            self.begin + frame as f32 * (self.end - self.begin) / frames as f32
        }
    }
}

/// Heuristic to distinguish planar vs interleaved stereo sample IRs.
fn looks_planar(ir: &[f32]) -> bool {
    let half = ir.len() / 2;
    let window = (half / 8).clamp(1, 2048);
    let energy = |s: &[f32]| s.iter().map(|v| v * v).sum::<f32>();
    let end_of_first = energy(&ir[half - window..half]);
    let start_of_second = energy(&ir[half..half + window]);
    start_of_second > 4.0 * end_of_first.max(f32::MIN_POSITIVE)
}

/// Uniformly partitioned overlap-add convolution state for 1 or 2 channels
/// and any power-of-two block size (`512`, `1024`, ...).
pub(super) struct Convolver {
    p: usize,
    fft: Fft,
    /// Stream channels (1 or 2).
    channels: usize,
    /// Partitions per response channel.
    parts: usize,
    /// Per response channel, partition spectra (bins `0..=p`).
    h_re: Vec<Vec<f32>>,
    h_im: Vec<Vec<f32>>,
    /// Per stream channel, circular history of `parts` input spectra, newest at `at`.
    x_re: Vec<Vec<f32>>,
    x_im: Vec<Vec<f32>>,
    at: usize,
    /// Per stream channel, second-half overlap tail from the previous block.
    tail: Vec<Vec<f32>>,
    re: Vec<f32>,
    im: Vec<f32>,
}

impl Convolver {
    /// Creates a convolver for `p`-frame blocks of `channels` channels with `ir`
    /// (`ir_channels` channels laid out as `layout`), keeping at most `max_taps`
    /// taps per channel (fading out the final partition if truncated).
    pub(super) fn new(
        ir: &[f32],
        ir_channels: usize,
        layout: Layout,
        p: usize,
        channels: usize,
        max_taps: usize,
    ) -> Convolver {
        let n = 2 * p;
        let fft = Fft::new(n);
        let bins = p + 1;
        let ir_channels = ir_channels.clamp(1, 2);
        let per_channel = ir.len() / ir_channels;
        let max_parts = max_taps.div_ceil(p).max(1);
        let (mut h_re, mut h_im) = (Vec::new(), Vec::new());
        let parts;
        match layout {
            Layout::Samples { planar } => {
                let taps = per_channel.min(max_parts * p);
                parts = taps.div_ceil(p).max(1);
                // Fade out the last partition when truncated to avoid a click.
                let fade_from = if taps < per_channel {
                    taps.saturating_sub(p)
                } else {
                    taps
                };
                for c in 0..ir_channels {
                    let tap = |i: usize| -> f32 {
                        let v = if ir_channels == 1 {
                            ir[i]
                        } else if planar {
                            ir[c * per_channel + i]
                        } else {
                            ir[i * 2 + c]
                        };
                        if i >= fade_from {
                            v * (taps - i) as f32 / (taps - fade_from) as f32
                        } else {
                            v
                        }
                    };
                    let (mut cre, mut cim) = (vec![0.0; parts * bins], vec![0.0; parts * bins]);
                    let (mut re, mut im) = (vec![0.0; n], vec![0.0; n]);
                    for k in 0..parts {
                        re.fill(0.0);
                        im.fill(0.0);
                        for (j, v) in re.iter_mut().take(p).enumerate() {
                            let i = k * p + j;
                            if i < taps {
                                *v = tap(i);
                            }
                        }
                        fft.run(&mut re, &mut im, false);
                        cre[k * bins..][..bins].copy_from_slice(&re[..bins]);
                        cim[k * bins..][..bins].copy_from_slice(&im[..bins]);
                    }
                    h_re.push(cre);
                    h_im.push(cim);
                }
            }
            Layout::Blocks => {
                let taps = blocks_to_samples(ir, ir_channels, p, max_taps);
                let samples = taps.map_or_else(|| vec![0.0; p * ir_channels], |t| t.samples);
                return Convolver::new(
                    &samples,
                    ir_channels,
                    Layout::Samples { planar: true },
                    p,
                    channels,
                    max_taps,
                );
            }
        }
        Convolver {
            p,
            fft,
            channels,
            parts,
            h_re,
            h_im,
            x_re: vec![vec![0.0; parts * bins]; channels],
            x_im: vec![vec![0.0; parts * bins]; channels],
            at: 0,
            tail: vec![vec![0.0; p]; channels],
            re: vec![0.0; n],
            im: vec![0.0; n],
        }
    }

    /// Builds a convolver directly from already-decoded planar [`Taps`],
    /// avoiding a second block decode on the mixer thread.
    pub(super) fn from_taps(
        taps: &Taps,
        ir_channels: usize,
        p: usize,
        channels: usize,
        max_taps: usize,
    ) -> Convolver {
        Convolver::new(
            &taps.samples,
            ir_channels,
            Layout::Samples { planar: true },
            p,
            channels,
            max_taps,
        )
    }

    pub(super) fn partitions(&self) -> usize {
        self.parts
    }

    /// Convolves one planar block (`p` frames per channel, one channel after
    /// the other), applying `ramp` to the output.
    pub(super) fn process(&mut self, input: &[f32], output: &mut [f32], ramp: Ramp) {
        let (p, bins, n) = (self.p, self.p + 1, 2 * self.p);
        self.at = (self.at + self.parts - 1) % self.parts;
        for c in 0..self.channels {
            let (re, im) = (&mut self.re, &mut self.im);
            re.fill(0.0);
            im.fill(0.0);
            re[..p].copy_from_slice(&input[c * p..][..p]);
            self.fft.run(re, im, false);
            let slot = self.at * bins;
            self.x_re[c][slot..][..bins].copy_from_slice(&re[..bins]);
            self.x_im[c][slot..][..bins].copy_from_slice(&im[..bins]);

            // Y = sum over partitions k of X[now - k] * H[k], bins 0..=p.
            let h = c.min(self.h_re.len() - 1);
            let (hr, hi) = (&self.h_re[h], &self.h_im[h]);
            let (xr, xi) = (&self.x_re[c], &self.x_im[c]);
            re[..bins].fill(0.0);
            im[..bins].fill(0.0);
            #[cfg(target_arch = "x86_64")]
            let use_avx2 = std::arch::is_x86_feature_detected!("avx2")
                && std::arch::is_x86_feature_detected!("fma");
            for k in 0..self.parts {
                let x = ((self.at + k) % self.parts) * bins;
                let hk = k * bins;
                #[cfg(target_arch = "x86_64")]
                if use_avx2 {
                    // SAFETY: runtime check confirmed AVX2 + FMA; slices have length `bins`.
                    unsafe {
                        mac_bins_avx2(
                            &mut re[..bins],
                            &mut im[..bins],
                            &xr[x..x + bins],
                            &xi[x..x + bins],
                            &hr[hk..hk + bins],
                            &hi[hk..hk + bins],
                        );
                    }
                    continue;
                }
                for b in 0..bins {
                    let (ar, ai) = (xr[x + b], xi[x + b]);
                    let (br, bi) = (hr[hk + b], hi[hk + b]);
                    re[b] += ar * br - ai * bi;
                    im[b] += ar * bi + ai * br;
                }
            }
            // Hermitian mirror for real-valued output.
            for b in 1..p {
                re[n - b] = re[b];
                im[n - b] = -im[b];
            }
            self.fft.run(re, im, true);
            let out = &mut output[c * p..][..p];
            let tail = &mut self.tail[c];
            for j in 0..p {
                out[j] = (re[j] + tail[j]) * ramp.at(j, p);
                tail[j] = re[p + j];
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn direct(x: &[f32], h: &[f32]) -> Vec<f32> {
        (0..x.len())
            .map(|i| {
                (0..h.len())
                    .filter(|&k| k <= i)
                    .map(|k| x[i - k] * h[k])
                    .sum()
            })
            .collect()
    }

    fn signal(len: usize, seed: u32) -> Vec<f32> {
        let mut s = seed;
        (0..len)
            .map(|_| {
                s = s.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (s >> 8) as f32 / (1 << 24) as f32 - 0.5
            })
            .collect()
    }

    fn to_blocks(h: &[f32], p: usize, reduction: bool) -> Vec<f32> {
        let fft = Fft::new(2 * p);
        let parts = h.len().div_ceil(p);
        let tap = |i: isize| -> f32 {
            if i < 0 {
                0.0
            } else {
                h.get(i as usize).copied().unwrap_or(0.0)
            }
        };
        let mut out = Vec::new();
        for k in 0..parts + 2 {
            let (mut re, mut im) = (vec![0.0; 2 * p], vec![0.0; 2 * p]);
            for (j, v) in re.iter_mut().enumerate() {
                *v = tap((k as isize - 1) * p as isize + j as isize);
            }
            fft.run(&mut re, &mut im, false);
            for b in 0..p {
                out.push(re[b]);
                out.push(if b == 0 { 0.0 } else { im[b] });
            }
        }
        if reduction {
            let mut table = vec![0.0f32; 2 * p];
            table[0] = f32::from_bits(REDUCTION_SIGNATURE);
            table[1] = f32::from_bits(0x000D_0020);
            out.extend(table);
        }
        out
    }

    #[test]
    fn fft_round_trips() {
        let fft = Fft::new(64);
        let x = signal(64, 1);
        let (mut re, mut im) = (x.clone(), vec![0.0; 64]);
        fft.run(&mut re, &mut im, false);
        assert!((re[0] - x.iter().sum::<f32>()).abs() < 1e-4);
        fft.run(&mut re, &mut im, true);
        for (a, b) in re.iter().zip(&x) {
            assert!((a - b).abs() < 1e-5);
        }
    }

    #[test]
    fn matches_direct_convolution_for_512_and_1024_frame_tails() {
        for p in [512usize, 1024] {
            // 3 partitions + partial 4th to verify multi-block overlap-add tails.
            let h = signal(p * 2 + 137, 7 + p as u32);
            let x = signal(p * 4, 3 + p as u32);
            let want = direct(&x, &h);
            let mut conv = Convolver::new(&h, 1, Layout::Samples { planar: false }, p, 1, 1 << 20);
            assert_eq!(conv.partitions(), 3);
            let mut got = vec![0.0; x.len()];
            for (i, block) in x.chunks(p).enumerate() {
                conv.process(block, &mut got[i * p..][..p], Ramp::ONE);
            }
            for (i, (a, b)) in got.iter().zip(&want).enumerate() {
                assert!((a - b).abs() < 5e-3, "p={p} sample {i}: {a} vs {b}");
            }
        }
    }

    #[test]
    fn stereo_left_only_and_right_only_channel_isolation() {
        let p = 512;
        let zeros = vec![0.0f32; p * 2];
        let mut impulse = vec![0.0f32; p * 2];
        impulse[5] = 0.75; // delayed impulse

        // Left-only IR: right channel output must stay silent even with right input.
        let ir_left_only: Vec<f32> = impulse.iter().chain(&zeros).copied().collect();
        let mut conv_l = Convolver::new(&ir_left_only, 2, Layout::Samples { planar: true }, p, 2, 1 << 20);
        let xl = signal(p, 101);
        let xr = signal(p, 202);
        let inp: Vec<f32> = xl.iter().chain(&xr).copied().collect();
        let mut out = vec![0.0f32; 2 * p];
        conv_l.process(&inp, &mut out, Ramp::ONE);
        assert!(out[p..].iter().all(|v| v.abs() < 1e-5), "right channel leaked");
        for i in 5..p {
            assert!((out[i] - 0.75 * xl[i - 5]).abs() < 1e-4, "left sample {i}");
        }

        // Right-only IR: left channel output must stay silent even with left input.
        let ir_right_only: Vec<f32> = zeros.iter().chain(&impulse).copied().collect();
        let mut conv_r = Convolver::new(&ir_right_only, 2, Layout::Samples { planar: true }, p, 2, 1 << 20);
        conv_r.process(&inp, &mut out, Ramp::ONE);
        assert!(out[..p].iter().all(|v| v.abs() < 1e-5), "left channel leaked");
        for i in 5..p {
            assert!((out[p + i] - 0.75 * xr[i - 5]).abs() < 1e-4, "right sample {i}");
        }
    }

    #[test]
    fn blocks_read_back_exactly_and_convolve_like_their_samples() {
        let p = 16;
        let h: Vec<f32> = signal(100, 9)
            .iter()
            .enumerate()
            .map(|(i, v)| v + if i % 2 == 0 { 0.3 } else { -0.3 })
            .collect();
        let ir = to_blocks(&h, p, true);
        let (a, decoded) = analyse(&ir, 1, p, 1 << 20, false);
        assert_eq!(a.layout, Some(Layout::Blocks));
        assert!(a.finite);
        let (count, reduction, mismatch) = a.blocks.unwrap();
        assert_eq!((count, reduction), (h.len().div_ceil(p) + 3, true));
        assert!(mismatch < 1e-4, "{mismatch}");
        let x = signal(p * 10, 2);
        let want = direct(&x, &h);
        let mut conv = Convolver::from_taps(&decoded.unwrap(), 1, p, 1, 1 << 20);
        let mut got = vec![0.0; x.len()];
        for (i, block) in x.chunks(p).enumerate() {
            conv.process(block, &mut got[i * p..][..p], Ramp::ONE);
        }
        for (a, b) in got.iter().zip(&want) {
            assert!((a - b).abs() < 1e-3, "{a} vs {b}");
        }
    }

    #[test]
    fn scalar_fft_matches_dispatch_fft() {
        let n = 128;
        let fft = Fft::new(n);
        let x = signal(n, 77);
        let (mut re_fast, mut im_fast) = (x.clone(), vec![0.0; n]);
        let (mut re_scalar, mut im_scalar) = (x.clone(), vec![0.0; n]);
        fft.run(&mut re_fast, &mut im_fast, false);
        for &(i, j) in &fft.swaps {
            re_scalar.swap(i as usize, j as usize);
            im_scalar.swap(i as usize, j as usize);
        }
        fft_stages_scalar(n, &mut re_scalar, &mut im_scalar, &fft.cos, &fft.sin, false);
        for i in 0..n {
            assert!((re_fast[i] - re_scalar[i]).abs() < 1e-4, "re[{i}]");
            assert!((im_fast[i] - im_scalar[i]).abs() < 1e-4, "im[{i}]");
        }
    }

    #[test]
    fn known_planar_overrides_heuristic_for_stereo_response() {
        // Equal-energy stereo planar IR where `looks_planar` heuristic would return false.
        let ir = vec![0.5f32; 2048];
        let (a, _) = analyse(&ir, 2, 512, 1 << 20, true);
        assert_eq!(a.layout, Some(Layout::Samples { planar: true }));
    }

    #[test]
    fn long_responses_are_truncated_with_a_fade() {
        let p = 16;
        let h = vec![1.0; p * 10];
        let conv = Convolver::new(&h, 1, Layout::Samples { planar: false }, p, 1, p * 3);
        assert_eq!(conv.partitions(), 3);
    }

    #[test]
    #[ignore = "microbenchmark: run in --release with -- --ignored --nocapture"]
    fn bench_stereo_6s_1024_block_ms() {
        let p = 1024usize;
        let max_taps = (6.0 * 48_000.0) as usize; // 288_000 taps (~282 partitions)
        let ir = signal(max_taps * 2, 42);
        let mut conv = Convolver::new(&ir, 2, Layout::Samples { planar: true }, p, 2, max_taps);
        let input = signal(2 * p, 99);
        let mut output = vec![0.0f32; 2 * p];
        for _ in 0..20 {
            conv.process(&input, &mut output, Ramp::ONE);
        }
        let iters = 200;
        let t0 = std::time::Instant::now();
        for _ in 0..iters {
            conv.process(std::hint::black_box(&input), &mut output, Ramp::ONE);
            std::hint::black_box(output[0]);
        }
        let ms = t0.elapsed().as_secs_f64() * 1e3 / iters as f64;
        eprintln!("6 s stereo 1024-frame convolution ({} partitions): {ms:.3} ms/block", conv.partitions());
        assert!(ms <= 1.0, "block time {ms:.3} ms exceeded 1.0 ms target");
    }
}
