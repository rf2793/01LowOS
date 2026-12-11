use std::ptr::null_mut;

use crate::sys::registry::{read_value, RegHive, RegValue};
use windows_sys::Win32::System::SystemInformation::{
    GetLogicalProcessorInformationEx, GetSystemInfo, RelationProcessorCore, SYSTEM_INFO,
    SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CpuTopology {
    pub logical_count: usize,
    pub physical_cores: usize,
    pub smt_enabled: bool,
}

impl CpuTopology {
    pub fn from_counts(logical_count: usize, physical_cores: usize) -> Self {
        let logical = logical_count.max(1).min(usize::BITS as usize);
        let physical = physical_cores.max(1);
        let smt_enabled = logical > physical;
        Self {
            logical_count: logical,
            physical_cores: physical,
            smt_enabled,
        }
    }
}

struct CoreRecord {
    efficiency_class: u8,
}

fn parse_processor_core_records(buf: &[u8]) -> Vec<CoreRecord> {
    const HEADER_SIZE: usize = 8;
    let mut records = Vec::new();
    let mut offset = 0usize;
    while offset + HEADER_SIZE <= buf.len() {
        let ptr =
            unsafe { buf.as_ptr().add(offset) as *const SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX };
        let relationship = unsafe { std::ptr::addr_of!((*ptr).Relationship).read_unaligned() };
        let size = unsafe { std::ptr::addr_of!((*ptr).Size).read_unaligned() as usize };
        if size < HEADER_SIZE || offset + size > buf.len() {
            break;
        }
        if relationship == RelationProcessorCore && size >= HEADER_SIZE + 2 {
            let efficiency_class = unsafe {
                std::ptr::addr_of!((*ptr).Anonymous.Processor.EfficiencyClass).read_unaligned()
            };
            records.push(CoreRecord { efficiency_class });
        }
        offset += size;
    }
    records
}

fn query_processor_core_records() -> Vec<CoreRecord> {
    unsafe {
        let mut len: u32 = 0;
        GetLogicalProcessorInformationEx(RelationProcessorCore, null_mut(), &mut len);
        if len == 0 {
            return Vec::new();
        }
        let mut buf = vec![0u8; len as usize];
        let ok = GetLogicalProcessorInformationEx(
            RelationProcessorCore,
            buf.as_mut_ptr() as *mut SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX,
            &mut len,
        );
        if ok == 0 {
            return Vec::new();
        }
        parse_processor_core_records(&buf[..buf.len().min(len as usize)])
    }
}

/// Detects logical threads, physical cores, and SMT state using Win32 system topology APIs.
pub fn detect_cpu_topology() -> CpuTopology {
    let logical_count = unsafe {
        let mut sys_info: SYSTEM_INFO = std::mem::zeroed();
        GetSystemInfo(&mut sys_info);
        sys_info.dwNumberOfProcessors.max(1) as usize
    };

    let records = query_processor_core_records();
    let physical_cores = if records.is_empty() {
        logical_count
    } else {
        records.len()
    };

    CpuTopology::from_counts(logical_count, physical_cores)
}

/// Returns true when the processor reports mixed core efficiency classes (hybrid P+E architecture).
pub fn is_heterogeneous_cpu() -> bool {
    let records = query_processor_core_records();
    let mut min_class: Option<u8> = None;
    let mut max_class: Option<u8> = None;
    for r in records {
        min_class = Some(min_class.map_or(r.efficiency_class, |m| m.min(r.efficiency_class)));
        max_class = Some(max_class.map_or(r.efficiency_class, |m| m.max(r.efficiency_class)));
    }
    matches!((min_class, max_class), (Some(lo), Some(hi)) if lo != hi)
}

/// Pure classifier for Dual-CCD AMD Ryzen X3D processors (e.g. 7900X3D, 7950X3D, 9900X3D, 9950X3D).
/// Single-CCD X3D models (5600X3D, 5700X3D, 5800X3D, 7600X3D, 7800X3D, 9800X3D) have <= 8 physical cores,
/// whereas Dual-CCD X3D models have > 8 physical cores and rely on amd3dvcacheSvc + Windows Balanced core parking.
pub fn is_dual_ccd_amd_x3d_from_info(
    vendor_identifier: &str,
    processor_brand: &str,
    physical_core_count: usize,
) -> bool {
    let is_amd = vendor_identifier
        .to_ascii_uppercase()
        .contains("AUTHENTICAMD")
        || processor_brand.to_ascii_uppercase().contains("AMD RYZEN");
    let is_x3d = processor_brand.to_ascii_uppercase().contains("X3D");
    is_amd && is_x3d && physical_core_count > 8
}

/// Reads CPU0 registry metadata + Win32 core count in <0.2ms without spawning PowerShell.
pub fn read_cpu_vendor_and_brand() -> (String, String) {
    let central_processor_zero = r"HARDWARE\DESCRIPTION\System\CentralProcessor\0";
    let vendor_identifier = match read_value(RegHive::Hklm, central_processor_zero, "VendorIdentifier") {
        Ok(Some(RegValue::String(text))) => text,
        _ => String::new(),
    };
    let processor_brand =
        match read_value(RegHive::Hklm, central_processor_zero, "ProcessorNameString") {
            Ok(Some(RegValue::String(text))) => text.trim().to_string(),
            _ => String::new(),
        };
    (vendor_identifier, processor_brand)
}

pub fn is_dual_ccd_amd_x3d() -> bool {
    let topology = detect_cpu_topology();
    let (vendor_identifier, processor_brand) = read_cpu_vendor_and_brand();
    is_dual_ccd_amd_x3d_from_info(&vendor_identifier, &processor_brand, topology.physical_cores)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_processor_core_records_reads_all_48_byte_records_including_last_core() {
        const RECORD_SIZE: usize = 48;
        let mut buf = vec![0u8; RECORD_SIZE * 8];
        for i in 0..8 {
            let base = i * RECORD_SIZE;
            buf[base..base + 4].copy_from_slice(&RelationProcessorCore.to_ne_bytes());
            buf[base + 4..base + 8].copy_from_slice(&(RECORD_SIZE as u32).to_ne_bytes());
            buf[base + 9] = if i == 7 { 1 } else { 0 };
        }
        let records = parse_processor_core_records(&buf);
        assert_eq!(records.len(), 8);
        assert_eq!(records[7].efficiency_class, 1);
    }

    #[test]
    fn detect_cpu_topology_live_sanity() {
        let topo = detect_cpu_topology();
        println!(
            "LIVE_TOPOLOGY logical={} physical={} smt={}",
            topo.logical_count, topo.physical_cores, topo.smt_enabled
        );
        assert!(topo.physical_cores >= 1 && topo.physical_cores <= topo.logical_count);
    }

    #[test]
    fn cpu_topology_from_counts_handles_smt_nosmt_and_single() {
        let no_smt = CpuTopology::from_counts(8, 8);
        assert!(!no_smt.smt_enabled);

        let smt = CpuTopology::from_counts(16, 8);
        assert!(smt.smt_enabled);

        let hybrid = CpuTopology::from_counts(20, 14);
        assert!(hybrid.smt_enabled);

        let single = CpuTopology::from_counts(1, 1);
        assert!(!single.smt_enabled);
    }

    #[test]
    fn dual_ccd_amd_x3d_classifier_distinguishes_9800x3d_from_9950x3d() {
        assert!(!is_dual_ccd_amd_x3d_from_info(
            "AuthenticAMD",
            "AMD Ryzen 7 9800X3D 8-Core Processor",
            8
        ));
        assert!(!is_dual_ccd_amd_x3d_from_info(
            "AuthenticAMD",
            "AMD Ryzen 9 9950X 16-Core Processor",
            16
        ));
        assert!(is_dual_ccd_amd_x3d_from_info(
            "AuthenticAMD",
            "AMD Ryzen 9 7950X3D 16-Core Processor",
            16
        ));
        assert!(is_dual_ccd_amd_x3d_from_info(
            "AuthenticAMD",
            "AMD Ryzen 9 9900X3D 12-Core Processor",
            12
        ));
        assert!(!is_dual_ccd_amd_x3d_from_info(
            "GenuineIntel",
            "Intel(R) Core(TM) i9-14900K",
            24
        ));
    }
}
