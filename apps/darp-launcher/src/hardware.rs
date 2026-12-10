use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW};
use windows::Win32::System::SystemInformation::{
    FIRMWARE_TABLE_PROVIDER, GetPhysicallyInstalledSystemMemory, GetSystemFirmwareTable,
};
use windows::core::w;

pub fn processor_name() -> Option<String> {
    let mut name = [0u16; 256];
    let mut bytes = std::mem::size_of_val(&name) as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            w!("HARDWARE\\DESCRIPTION\\System\\CentralProcessor\\0"),
            w!("ProcessorNameString"),
            RRF_RT_REG_SZ,
            None,
            Some(name.as_mut_ptr().cast()),
            Some(&mut bytes),
        )
    };
    if status != ERROR_SUCCESS {
        return None;
    }
    let end = name.iter().position(|&c| c == 0).unwrap_or(name.len());
    let name = String::from_utf16_lossy(&name[..end]);
    let name = compact_processor_name(&name);
    Some(name).filter(|name| !name.is_empty())
}

fn compact_processor_name(name: &str) -> String {
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    if let Some((model, suffix)) = name.strip_suffix(" Processor").and_then(|n| n.rsplit_once(' '))
        && suffix.strip_suffix("-Core").is_some_and(|n| n.parse::<u32>().is_ok())
    {
        return model.to_owned();
    }
    name
}

pub fn memory_label() -> String {
    let mut kib = 0;
    let installed = unsafe { GetPhysicallyInstalledSystemMemory(&mut kib) }.ok().map(|()| kib);
    ram_label(installed, installed.and_then(|_| memory_type()))
}

fn memory_type() -> Option<&'static str> {
    const SMBIOS: FIRMWARE_TABLE_PROVIDER = FIRMWARE_TABLE_PROVIDER(u32::from_be_bytes(*b"RSMB"));
    let size = unsafe { GetSystemFirmwareTable(SMBIOS, 0, None) } as usize;
    if !(16..=1024 * 1024).contains(&size) {
        return None;
    }
    let mut data = vec![0; size];
    let read = unsafe { GetSystemFirmwareTable(SMBIOS, 0, Some(&mut data)) } as usize;
    parse_memory_type(data.get(8..read)?)
}

fn parse_memory_type(mut data: &[u8]) -> Option<&'static str> {
    let mut found = None;
    while data.len() >= 4 && data[0] != 127 {
        let length = data[1] as usize;
        if length < 4 {
            return None;
        }
        let record = data.get(..length)?;
        // SMBIOS type 17 has device capacity at 0x0c and memory type at 0x12.
        if record[0] == 17 && record.len() > 0x12 {
            let capacity = u16::from_le_bytes([record[0x0c], record[0x0d]]);
            if capacity != 0 {
                let kind = match record[0x12] {
                    0x18 => "DDR3",
                    0x1a => "DDR4",
                    0x1e => "LPDDR4",
                    0x22 => "DDR5",
                    0x23 => "LPDDR5",
                    _ => return None,
                };
                if found.is_some_and(|previous| previous != kind) {
                    return None;
                }
                found = Some(kind);
            }
        }
        let strings = &data[length..];
        let end = strings.windows(2).position(|pair| pair == [0, 0])?;
        data = &strings[end + 2..];
    }
    found
}

fn ram_label(kib: Option<u64>, memory_type: Option<&str>) -> String {
    let Some(kib) = kib.filter(|&kib| kib != 0) else {
        return "Unavailable".to_owned();
    };
    let size = format!("{:.0} GB", kib as f64 / (1024.0 * 1024.0));
    match memory_type {
        Some(kind) => format!("{size} {kind}"),
        None => size,
    }
}

pub fn gpu_label(name: &str, vram_mib: u64) -> String {
    match vram_mib {
        0 => name.to_owned(),
        1..=1023 => format!("{name} · {vram_mib} MB VRAM"),
        _ => format!("{name} · {:.0} GB VRAM", vram_mib as f64 / 1024.0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_report_capacity_without_guessing_missing_values() {
        assert_eq!(compact_processor_name(" AMD Ryzen 7 7800X3D  8-Core Processor "), "AMD Ryzen 7 7800X3D");
        assert_eq!(compact_processor_name("Intel(R) Core(TM) Ultra 7 265K"), "Intel(R) Core(TM) Ultra 7 265K");
        assert_eq!(ram_label(Some(48 * 1024 * 1024), Some("DDR5")), "48 GB DDR5");
        assert_eq!(ram_label(Some(32 * 1024 * 1024), None), "32 GB");
        assert_eq!(ram_label(None, Some("DDR5")), "Unavailable");
        assert_eq!(gpu_label("Radeon RX 9070 XT", 16_191), "Radeon RX 9070 XT · 16 GB VRAM");
        assert_eq!(gpu_label("Intel Graphics", 128), "Intel Graphics · 128 MB VRAM");
        assert_eq!(gpu_label("Integrated graphics", 0), "Integrated graphics");
    }

    #[test]
    fn memory_type_ignores_empty_slots_and_rejects_mixed_or_truncated_data() {
        let device = |size, kind| {
            let mut data = [0; 0x15];
            data[..2].copy_from_slice(&[17, 0x13]);
            data[0x0c] = size;
            data[0x12] = kind;
            data
        };
        let empty = device(0, 0);
        let ddr5 = device(16, 0x22);
        let ddr4 = device(8, 0x1a);
        assert_eq!(parse_memory_type(&[empty, ddr5].concat()), Some("DDR5"));
        assert_eq!(parse_memory_type(&[ddr5, ddr4].concat()), None);
        assert_eq!(parse_memory_type(&ddr5[..12]), None);
    }
}
