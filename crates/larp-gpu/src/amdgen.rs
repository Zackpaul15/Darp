//! Discrete AMD Radeon generation lookup by PCI device ID (render-device logging).
//!
//! Adapted from `LovelyCrybaby/thanos-larp` / `AGVibecoder/Kestrel` (GPL-3.0-or-later).

/// Discrete AMD Radeon architecture generation identified by PCI device ID.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AmdGen {
    /// RX 5000 (Navi 10, 12, 14).
    Rdna1,
    /// RX 6000 (Navi 21, 22, 23, 24).
    Rdna2,
    /// RX 7000 (Navi 31, 32, 33).
    Rdna3,
    /// RX 9000 (Navi 48, 44).
    Rdna4,
}

impl AmdGen {
    pub(crate) fn name(self) -> &'static str {
        match self {
            AmdGen::Rdna1 => "RDNA 1 (RX 5000)",
            AmdGen::Rdna2 => "RDNA 2 (RX 6000)",
            AmdGen::Rdna3 => "RDNA 3 (RX 7000)",
            AmdGen::Rdna4 => "RDNA 4 (RX 9000)",
        }
    }
}

/// Returns the discrete AMD Radeon generation for `(vendor_id, device_id)`, or
/// `None` for non-AMD vendors, integrated GPUs, or unknown device IDs.
pub(crate) fn generation(vendor_id: u32, device_id: u32) -> Option<AmdGen> {
    if vendor_id != 0x1002 {
        return None;
    }
    match device_id {
        0x7310..=0x737f => Some(AmdGen::Rdna1),
        0x73a0..=0x73ff | 0x7420..=0x743f => Some(AmdGen::Rdna2),
        0x7440..=0x749f => Some(AmdGen::Rdna3),
        0x7500..=0x75ff => Some(AmdGen::Rdna4),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identifies_discrete_rdna_generations_and_ignores_non_amd() {
        assert_eq!(generation(0x1002, 0x731f), Some(AmdGen::Rdna1)); // RX 5700 XT
        assert_eq!(generation(0x1002, 0x73bf), Some(AmdGen::Rdna2)); // RX 6800 XT
        assert_eq!(generation(0x1002, 0x73df), Some(AmdGen::Rdna2)); // RX 6700 XT
        assert_eq!(generation(0x1002, 0x744c), Some(AmdGen::Rdna3)); // RX 7900 XTX
        assert_eq!(generation(0x1002, 0x7550), Some(AmdGen::Rdna4)); // RX 9070 XT
        assert_eq!(generation(0x1002, 0x164e), None); // integrated GPU
        assert_eq!(generation(0x10de, 0x7550), None); // NVIDIA vendor
    }
}
