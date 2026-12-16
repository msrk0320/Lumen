//! Live GPU VRAM and utilization telemetry via optional `nvml.dll` (NVIDIA)
//! with a safe Win32 `dxgi.dll` fallback for AMD/Intel GPUs and graceful `None`
//! when no hardware GPU is available.
use serde::Serialize;

const BYTES_PER_GIB: f64 = 1024.0 * 1024.0 * 1024.0;

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct GpuTelemetry {
    pub name: String,
    pub vram_used_bytes: Option<u64>,
    pub vram_total_bytes: u64,
    pub vram_used_percent: Option<f64>,
    pub utilization_percent: Option<u32>,
    pub summary: String,
    /// `"nvml"` or `"dxgi"`.
    pub source: String,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct GpuCandidate {
    pub name: String,
    pub vram_used_bytes: Option<u64>,
    pub vram_total_bytes: u64,
    pub utilization_percent: Option<u32>,
    pub source: &'static str,
    pub is_software: bool,
}

/// Converts a byte count to GiB (binary GB, matching Windows/NVML GPU memory specs).
pub fn bytes_to_gb(bytes: u64) -> f64 {
    bytes as f64 / BYTES_PER_GIB
}

/// Computes used VRAM percentage in `0.0..=100.0`, or `None` when live usage is unavailable.
pub fn vram_used_percent(used: Option<u64>, total: u64) -> Option<f64> {
    let u = used?;
    if total == 0 {
        return None;
    }
    Some(((u as f64 / total as f64) * 100.0).clamp(0.0, 100.0))
}

/// Formats a compact human-readable VRAM string (e.g. `"4.8 / 12.0 GB"` or `"16.0 GB"`).
pub fn format_vram_summary(used: Option<u64>, total: u64) -> String {
    let total_gb = bytes_to_gb(total);
    match used {
        Some(used) => format!("{:.1} / {:.1} GB", bytes_to_gb(used), total_gb),
        None => format!("{total_gb:.1} GB"),
    }
}

pub(crate) fn select_primary_gpu(candidates: Vec<GpuCandidate>) -> Option<GpuTelemetry> {
    candidates
        .into_iter()
        .filter(|c| !c.is_software && c.vram_total_bytes > 0)
        .max_by_key(|c| c.vram_total_bytes)
        .map(|c| {
            let pct = vram_used_percent(c.vram_used_bytes, c.vram_total_bytes)
                .map(|p| (p * 10.0).round() / 10.0);
            let summary = format_vram_summary(c.vram_used_bytes, c.vram_total_bytes);
            GpuTelemetry {
                name: c.name.trim().to_owned(),
                vram_used_bytes: c.vram_used_bytes,
                vram_total_bytes: c.vram_total_bytes,
                vram_used_percent: pct,
                utilization_percent: c.utilization_percent.map(|u| u.min(100)),
                summary,
                source: c.source.to_owned(),
            }
        })
}

pub(crate) fn probe_gpu_with<N, D>(nvml: N, dxgi: D) -> Option<GpuTelemetry>
where
    N: FnOnce() -> Option<GpuTelemetry>,
    D: FnOnce() -> Option<GpuTelemetry>,
{
    nvml().or_else(dxgi)
}

/// Probes the primary hardware GPU using NVML first and falling back to DXGI.
/// Returns `None` gracefully if no hardware GPU or driver interface is available.
pub fn probe_gpu() -> Option<GpuTelemetry> {
    #[cfg(windows)]
    {
        probe_gpu_with(win::probe_nvml, win::probe_dxgi)
    }
    #[cfg(not(windows))]
    {
        None
    }
}

#[cfg(windows)]
mod win {
    use super::{GpuCandidate, GpuTelemetry, select_primary_gpu};
    use std::ffi::{CStr, c_void};

    const DXGI_ADAPTER_FLAG_SOFTWARE: u32 = 2;
    const DXGI_MEMORY_SEGMENT_GROUP_LOCAL: u32 = 0;
    const MAX_ENUM_GPUS: u32 = 8;

    #[repr(C)]
    struct NvmlMemory {
        total: u64,
        free: u64,
        used: u64,
    }

    #[repr(C)]
    struct NvmlUtilization {
        gpu: u32,
        memory: u32,
    }

    #[repr(C)]
    struct Guid {
        data1: u32,
        data2: u16,
        data3: u16,
        data4: [u8; 8],
    }

    #[repr(C)]
    struct Luid {
        low_part: u32,
        high_part: i32,
    }

    #[repr(C)]
    struct DxgiAdapterDesc1 {
        description: [u16; 128],
        vendor_id: u32,
        device_id: u32,
        sub_sys_id: u32,
        revision: u32,
        dedicated_video_memory: usize,
        dedicated_system_memory: usize,
        shared_system_memory: usize,
        adapter_luid: Luid,
        flags: u32,
    }

    #[repr(C)]
    struct DxgiQueryVideoMemoryInfo {
        budget: u64,
        current_usage: u64,
        available_for_reservation: u64,
        current_reservation: u64,
    }

    const IID_IDXGI_FACTORY1: Guid = Guid {
        data1: 0x770a_ae78,
        data2: 0xf26f,
        data3: 0x4dba,
        data4: [0xa8, 0x29, 0x25, 0x3c, 0x83, 0xd1, 0xb3, 0x87],
    };

    const IID_IDXGI_ADAPTER3: Guid = Guid {
        data1: 0x6459_67a4,
        data2: 0x1392,
        data3: 0x4310,
        data4: [0xa7, 0x98, 0x80, 0x53, 0xce, 0x3e, 0x93, 0xfd],
    };

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn LoadLibraryA(name: *const u8) -> isize;
        fn GetProcAddress(module: isize, name: *const u8) -> *const c_void;
        fn FreeLibrary(module: isize) -> i32;
    }

    struct LibGuard(isize);

    impl Drop for LibGuard {
        fn drop(&mut self) {
            if self.0 != 0 {
                unsafe {
                    FreeLibrary(self.0);
                }
            }
        }
    }

    unsafe fn sym(lib: isize, name: &CStr) -> *const c_void {
        unsafe { GetProcAddress(lib, name.as_ptr().cast()) }
    }

    pub(super) fn probe_nvml() -> Option<GpuTelemetry> {
        let lib_handle = unsafe { LoadLibraryA(c"nvml.dll".as_ptr().cast()) };
        if lib_handle == 0 {
            return None;
        }
        let _lib = LibGuard(lib_handle);

        type InitFn = unsafe extern "C" fn() -> i32;
        type ShutdownFn = unsafe extern "C" fn() -> i32;
        type GetCountFn = unsafe extern "C" fn(*mut u32) -> i32;
        type GetByIdxFn = unsafe extern "C" fn(u32, *mut usize) -> i32;
        type GetNameFn = unsafe extern "C" fn(usize, *mut u8, u32) -> i32;
        type GetMemFn = unsafe extern "C" fn(usize, *mut NvmlMemory) -> i32;
        type GetUtilFn = unsafe extern "C" fn(usize, *mut NvmlUtilization) -> i32;

        let p_init = unsafe { sym(lib_handle, c"nvmlInit_v2") };
        let p_shut = unsafe { sym(lib_handle, c"nvmlShutdown") };
        let p_dev = unsafe { sym(lib_handle, c"nvmlDeviceGetHandleByIndex_v2") };
        let p_name = unsafe { sym(lib_handle, c"nvmlDeviceGetName") };
        let p_mem = unsafe { sym(lib_handle, c"nvmlDeviceGetMemoryInfo") };
        if p_init.is_null() || p_shut.is_null() || p_dev.is_null() || p_name.is_null() || p_mem.is_null() {
            return None;
        }

        let init: InitFn = unsafe { std::mem::transmute(p_init) };
        let shut: ShutdownFn = unsafe { std::mem::transmute(p_shut) };
        let get_dev: GetByIdxFn = unsafe { std::mem::transmute(p_dev) };
        let get_name: GetNameFn = unsafe { std::mem::transmute(p_name) };
        let get_mem: GetMemFn = unsafe { std::mem::transmute(p_mem) };

        let p_count = unsafe { sym(lib_handle, c"nvmlDeviceGetCount_v2") };
        let get_count: Option<GetCountFn> = (!p_count.is_null()).then(|| unsafe { std::mem::transmute(p_count) });

        let p_util = unsafe { sym(lib_handle, c"nvmlDeviceGetUtilizationRates") };
        let get_util: Option<GetUtilFn> = (!p_util.is_null()).then(|| unsafe { std::mem::transmute(p_util) });

        if unsafe { init() } != 0 {
            return None;
        }

        let mut count = 1u32;
        if let Some(f) = get_count {
            let mut n = 0u32;
            if unsafe { f(&mut n) } == 0 && n > 0 {
                count = n.min(MAX_ENUM_GPUS);
            }
        }

        let mut candidates = Vec::with_capacity(count as usize);
        for idx in 0..count {
            let mut dev: usize = 0;
            if unsafe { get_dev(idx, &mut dev) } != 0 {
                continue;
            }
            let mut buf = [0u8; 96];
            let name = if unsafe { get_name(dev, buf.as_mut_ptr(), buf.len() as u32) } == 0 {
                let len = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
                String::from_utf8_lossy(&buf[..len]).into_owned()
            } else {
                "NVIDIA GPU".into()
            };
            let mut mem = NvmlMemory { total: 0, free: 0, used: 0 };
            if unsafe { get_mem(dev, &mut mem) } != 0 || mem.total == 0 {
                continue;
            }
            let utilization_percent = get_util.and_then(|f| {
                let mut util = NvmlUtilization { gpu: 0, memory: 0 };
                (unsafe { f(dev, &mut util) } == 0).then_some(util.gpu)
            });
            candidates.push(GpuCandidate {
                name,
                vram_used_bytes: Some(mem.used),
                vram_total_bytes: mem.total,
                utilization_percent,
                source: "nvml",
                is_software: false,
            });
        }

        unsafe { shut() };
        select_primary_gpu(candidates)
    }

    struct ComPtr(*mut c_void);

    impl Drop for ComPtr {
        fn drop(&mut self) {
            if !self.0.is_null() {
                type ReleaseFn = unsafe extern "system" fn(*mut c_void) -> u32;
                let release: ReleaseFn = unsafe { std::mem::transmute(com_slot(self.0, 2)) };
                unsafe {
                    release(self.0);
                }
            }
        }
    }

    unsafe fn com_slot(obj: *mut c_void, index: usize) -> *const c_void {
        unsafe {
            let vtbl = *(obj as *const *const *const c_void);
            *vtbl.add(index)
        }
    }

    pub(super) fn probe_dxgi() -> Option<GpuTelemetry> {
        let lib_handle = unsafe { LoadLibraryA(c"dxgi.dll".as_ptr().cast()) };
        if lib_handle == 0 {
            return None;
        }
        let _lib = LibGuard(lib_handle);

        let p_create = unsafe { sym(lib_handle, c"CreateDXGIFactory1") };
        if p_create.is_null() {
            return None;
        }
        type CreateFactory1Fn = unsafe extern "system" fn(*const Guid, *mut *mut c_void) -> i32;
        let create_factory: CreateFactory1Fn = unsafe { std::mem::transmute(p_create) };

        let mut raw_factory: *mut c_void = std::ptr::null_mut();
        if unsafe { create_factory(&IID_IDXGI_FACTORY1, &mut raw_factory) } < 0 || raw_factory.is_null() {
            return None;
        }
        let factory = ComPtr(raw_factory);

        type EnumAdapters1Fn = unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> i32;
        type GetDesc1Fn = unsafe extern "system" fn(*mut c_void, *mut DxgiAdapterDesc1) -> i32;
        type QueryInterfaceFn = unsafe extern "system" fn(*mut c_void, *const Guid, *mut *mut c_void) -> i32;
        type QueryVideoMemoryInfoFn =
            unsafe extern "system" fn(*mut c_void, u32, u32, *mut DxgiQueryVideoMemoryInfo) -> i32;

        let enum_adapters1: EnumAdapters1Fn = unsafe { std::mem::transmute(com_slot(factory.0, 12)) };
        let mut candidates = Vec::new();

        for idx in 0..MAX_ENUM_GPUS {
            let mut raw_adapter: *mut c_void = std::ptr::null_mut();
            if unsafe { enum_adapters1(factory.0, idx, &mut raw_adapter) } < 0 || raw_adapter.is_null() {
                break;
            }
            let adapter = ComPtr(raw_adapter);

            let mut desc: DxgiAdapterDesc1 = unsafe { std::mem::zeroed() };
            let get_desc1: GetDesc1Fn = unsafe { std::mem::transmute(com_slot(adapter.0, 10)) };
            if unsafe { get_desc1(adapter.0, &mut desc) } < 0 {
                continue;
            }

            let name_len = desc
                .description
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(desc.description.len());
            let name = String::from_utf16_lossy(&desc.description[..name_len]);
            let is_software = (desc.flags & DXGI_ADAPTER_FLAG_SOFTWARE) != 0
                || (desc.vendor_id == 0x1414 && desc.device_id == 0x008c);

            // DXGI QueryVideoMemoryInfo returns only the current process's usage (not llama-server's),
            // so we read Budget as a fallback total for unified-memory iGPUs and leave used as None.
            let mut budget_bytes = 0u64;
            let mut raw_adapter3: *mut c_void = std::ptr::null_mut();
            let qi: QueryInterfaceFn = unsafe { std::mem::transmute(com_slot(adapter.0, 0)) };
            if unsafe { qi(adapter.0, &IID_IDXGI_ADAPTER3, &mut raw_adapter3) } >= 0 && !raw_adapter3.is_null() {
                let adapter3 = ComPtr(raw_adapter3);
                let query_mem: QueryVideoMemoryInfoFn =
                    unsafe { std::mem::transmute(com_slot(adapter3.0, 14)) };
                let mut mem_info: DxgiQueryVideoMemoryInfo = unsafe { std::mem::zeroed() };
                if unsafe { query_mem(adapter3.0, 0, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, &mut mem_info) } >= 0 {
                    budget_bytes = mem_info.budget;
                }
            }

            let vram_total_bytes = if desc.dedicated_video_memory > 0 {
                desc.dedicated_video_memory as u64
            } else if budget_bytes > 0 {
                budget_bytes
            } else {
                desc.shared_system_memory as u64
            };

            candidates.push(GpuCandidate {
                name,
                vram_used_bytes: None,
                vram_total_bytes,
                utilization_percent: None,
                source: "dxgi",
                is_software,
            });
        }

        select_primary_gpu(candidates)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formatting_and_percent_helpers_handle_normal_and_missing_values() {
        assert!((bytes_to_gb(12 * 1024 * 1024 * 1024) - 12.0).abs() < 1e-6);
        assert_eq!(vram_used_percent(None, 1000), None);
        assert_eq!(vram_used_percent(Some(500), 0), None);
        assert!((vram_used_percent(Some(6), 12).unwrap() - 50.0).abs() < 1e-6);
        assert!((vram_used_percent(Some(20), 10).unwrap() - 100.0).abs() < 1e-6);

        assert_eq!(
            format_vram_summary(Some(6_442_450_944), 12_884_901_888),
            "6.0 / 12.0 GB"
        );
        assert_eq!(
            format_vram_summary(None, 16 * 1024 * 1024 * 1024),
            "16.0 GB"
        );
    }

    #[test]
    fn selects_largest_hardware_gpu_and_ignores_software_adapters() {
        let picked = select_primary_gpu(vec![
            GpuCandidate {
                name: "Microsoft Basic Render Driver".into(),
                vram_used_bytes: None,
                vram_total_bytes: 32 * 1024 * 1024 * 1024,
                utilization_percent: None,
                source: "dxgi",
                is_software: true,
            },
            GpuCandidate {
                name: "Intel UHD Graphics".into(),
                vram_used_bytes: None,
                vram_total_bytes: 2 * 1024 * 1024 * 1024,
                utilization_percent: None,
                source: "dxgi",
                is_software: false,
            },
            GpuCandidate {
                name: "  AMD Radeon RX 7800 XT  ".into(),
                vram_used_bytes: Some(4 * 1024 * 1024 * 1024),
                vram_total_bytes: 16 * 1024 * 1024 * 1024,
                utilization_percent: Some(135),
                source: "nvml",
                is_software: false,
            },
        ])
        .unwrap();

        assert_eq!(picked.name, "AMD Radeon RX 7800 XT");
        assert_eq!(picked.vram_used_percent, Some(25.0));
        assert_eq!(picked.summary, "4.0 / 16.0 GB");
        assert_eq!(picked.utilization_percent, Some(100));
        assert_eq!(picked.source, "nvml");

        assert_eq!(
            select_primary_gpu(vec![GpuCandidate {
                name: "Empty".into(),
                vram_used_bytes: None,
                vram_total_bytes: 0,
                utilization_percent: None,
                source: "dxgi",
                is_software: false,
            }]),
            None
        );
    }

    #[test]
    fn probe_falls_back_to_dxgi_then_none() {
        let nv = GpuTelemetry {
            name: "NV".into(),
            vram_used_bytes: Some(100),
            vram_total_bytes: 1000,
            vram_used_percent: Some(10.0),
            utilization_percent: Some(10),
            summary: "0.0 / 0.0 GB".into(),
            source: "nvml".into(),
        };
        let dx = GpuTelemetry {
            name: "DX".into(),
            vram_used_bytes: None,
            vram_total_bytes: 2000,
            vram_used_percent: None,
            utilization_percent: None,
            summary: "0.0 GB".into(),
            source: "dxgi".into(),
        };

        assert_eq!(probe_gpu_with(|| Some(nv.clone()), || Some(dx.clone())), Some(nv));
        assert_eq!(probe_gpu_with(|| None, || Some(dx.clone())), Some(dx));
        assert_eq!(probe_gpu_with(|| None, || None), None);
    }

    #[test]
    fn live_probe_is_safe_and_never_panics() {
        if let Some(t) = probe_gpu() {
            assert!(!t.name.is_empty());
            assert!(t.vram_total_bytes > 0);
            if let Some(u) = t.utilization_percent {
                assert!(u <= 100);
            }
        }
        #[cfg(windows)]
        if let Some(dx) = win::probe_dxgi() {
            assert!(!dx.name.is_empty());
            assert!(dx.vram_total_bytes > 0);
            assert_eq!(dx.source, "dxgi");
        }
    }
}
