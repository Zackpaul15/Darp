//! AVX2 8-lane rANS arithmetic for BCPack payload rounds.
//!
//! The scalar scheduler in `bcpack.rs` still validates headers, tracks input
//! budgets and backpressure, handles fragment boundaries, and drives `< 8`
//! active lanes. Adapted from `LovelyCrybaby/thanos-larp` / Gimzzy / Texbirds
//! (GPL-3.0-or-later) for Darp's `Tables` and `Lane` layout.

use std::arch::x86_64::*;

use super::{Lane, Tables, bucket_of, decode_symbol_scalar};

/// Decodes every lane marked in `active` (each must have `phase == 3` and
/// `x > LOW`), processing 8 lanes per AVX2 iteration and any tail scalar.
///
/// # Safety
/// Caller must ensure `std::is_x86_feature_detected!("avx2")` is true and
/// every bit set in `active` indexes a valid lane in `lanes` with `x > LOW`.
#[target_feature(enable = "avx2")]
pub(super) unsafe fn decode_round(t: &Tables, lanes: &mut [Lane], mut active: u32) {
    while active.count_ones() >= 8 {
        let mut ids = [0usize; 8];
        let mut state = [0u32; 8];
        let mut offsets = [0u32; 8];
        let mut freqs = [0u32; 8];
        let mut recips = [0u32; 8];
        let mut bases = [0u32; 8];

        for i in 0..8 {
            let j = active.trailing_zeros() as usize;
            active &= active - 1;
            let lane = &lanes[j];
            let x = lane.x;
            let slot = x & 0xffff;
            let model = usize::from(lane.model);
            let b = bucket_of(t, lane.model, slot);
            ids[i] = j;
            state[i] = x >> 16;
            if b == 0 {
                // Bucket 0: symbol 0 owns slots 1 .. freq[0] - 1.
                offsets[i] = slot.wrapping_sub(1);
                freqs[i] = t.freq[model][0] - 1;
                recips[i] = 0;
                bases[i] = 0;
            } else {
                offsets[i] = slot - t.start[model][b];
                freqs[i] = t.freq[model][b];
                // When freq == 1, recip == 1u64 << 32 (low 32 bits == 0), handled by `unit & nonzero`.
                recips[i] = t.recip[model][b] as u32;
                bases[i] = 1u32 << (b - 1);
            }
        }

        let load = |a: &[u32; 8]| {
            // SAFETY: `a` has exactly 8 u32s (256 bits).
            unsafe { _mm256_loadu_si256(a.as_ptr().cast()) }
        };
        let offset = load(&offsets);
        let recip = load(&recips);
        let freq = load(&freqs);
        let even = _mm256_srli_epi64::<32>(_mm256_mul_epu32(offset, recip));
        let odd = _mm256_mul_epu32(
            _mm256_srli_epi64::<32>(offset),
            _mm256_srli_epi64::<32>(recip),
        );
        let q = _mm256_blend_epi32::<0xaa>(even, odd);
        let unit = _mm256_cmpeq_epi32(freq, _mm256_set1_epi32(1));
        let nonzero = _mm256_cmpgt_epi32(load(&bases), _mm256_setzero_si256());
        let q = _mm256_blendv_epi8(q, offset, _mm256_and_si256(unit, nonzero));
        // (state - q) * freq + offset == state * freq + (offset - q * freq)
        let next = _mm256_add_epi32(
            _mm256_mullo_epi32(_mm256_sub_epi32(load(&state), q), freq),
            offset,
        );
        let symbols = _mm256_add_epi32(load(&bases), q);

        // SAFETY: both arrays hold exactly 8 u32s (256 bits).
        unsafe {
            _mm256_storeu_si256(state.as_mut_ptr().cast(), next);
            _mm256_storeu_si256(bases.as_mut_ptr().cast(), symbols);
        }
        for i in 0..8 {
            let lane = &mut lanes[ids[i]];
            lane.x = state[i];
            lane.out = Some(bases[i] as u8);
        }
    }

    while active != 0 {
        let j = active.trailing_zeros() as usize;
        active &= active - 1;
        let lane = &mut lanes[j];
        let (sym, next) = decode_symbol_scalar(t, lane.model, lane.x);
        lane.x = next;
        lane.out = Some(sym);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn avx2_arithmetic_matches_scalar_for_all_models_and_masks() {
        if !std::is_x86_feature_detected!("avx2") {
            return;
        }
        let tables = Tables::parse_with(super::super::BUILTIN, false).unwrap();
        for model in 0..super::super::MODELS {
            for active in [0x00ffu32, 0x7f37, 0xffff] {
                for sample in 0..64u32 {
                    let mut lanes = [Lane::default(); 16];
                    let mut expected = [None; 16];
                    for (i, lane) in lanes.iter_mut().enumerate() {
                        lane.phase = 3;
                        lane.model = ((model + i) % super::super::MODELS) as u8;
                        let slot = 1 + (sample * 1177 + i as u32 * 373) % 65535;
                        lane.x = ((0x101 + sample * 1009) << 16) | slot;
                        if active & (1 << i) != 0 {
                            expected[i] = Some(decode_symbol_scalar(&tables, lane.model, lane.x));
                        }
                    }
                    // SAFETY: checked `is_x86_feature_detected!("avx2")` above; all active lanes have `x > LOW`.
                    unsafe { decode_round(&tables, &mut lanes, active) };
                    for (lane, exp) in lanes.iter().zip(expected) {
                        if let Some((sym, next)) = exp {
                            assert_eq!((lane.out, lane.x), (Some(sym), next));
                        } else {
                            assert_eq!(lane.out, None);
                        }
                    }
                }
            }
        }
    }
}
