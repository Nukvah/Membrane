//! How much memory this process uses, for the RAM log and later the statistics page.

/// Memory of the current process in bytes.
#[derive(Debug, Clone, Copy, Default)]
pub struct Memory {
    /// Pages in RAM, shared libraries included: RSS on Linux, Working Set on Windows.
    pub resident: u64,
    /// This process's own share: PSS on Linux, Private Bytes on Windows.
    pub private: u64,
}

/// None where the platform isn't supported or the numbers can't be read.
pub fn process_memory() -> Option<Memory> {
    imp::read()
}

/// Hands freed memory back to the system.
///
/// Every peer connection, even one that fails at once, makes and frees about 16 KB of
/// short-lived blocks. The allocator keeps the freed pages for reuse, and with peers coming
/// and going all day the gaps between blocks still in use add up: about 0.5 KB per new peer
/// that was never returned (`docs/ram/m7.md`). The engine calls this once a minute.
pub fn give_back_free_memory() {
    imp::give_back();
}

#[cfg(target_os = "linux")]
mod imp {
    use super::Memory;

    pub fn read() -> Option<Memory> {
        let text = std::fs::read_to_string("/proc/self/smaps_rollup").ok()?;
        let kib = |key: &str| -> Option<u64> {
            text.lines()
                .find(|l| l.starts_with(key))?
                .split_whitespace()
                .nth(1)?
                .parse()
                .ok()
        };
        Some(Memory {
            resident: kib("Rss:")? * 1024,
            private: kib("Pss:")? * 1024,
        })
    }

    pub fn give_back() {
        // SAFETY: plain call; glibc releases free pages from every arena (not only the
        // top of the heap) and keeps the blocks in use where they are.
        #[cfg(target_env = "gnu")]
        unsafe {
            libc::malloc_trim(0);
        }
    }
}

#[cfg(windows)]
mod imp {
    use super::Memory;
    use windows_sys::Win32::System::{
        ProcessStatus::{
            GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
        },
        Threading::GetCurrentProcess,
    };

    pub fn read() -> Option<Memory> {
        // SAFETY: the struct is plain data, zeroed is a valid value, and the size passed
        // matches it. GetCurrentProcess returns a pseudo handle that needs no closing.
        let mut c: PROCESS_MEMORY_COUNTERS_EX = unsafe { std::mem::zeroed() };
        c.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
        let ok = unsafe {
            GetProcessMemoryInfo(
                GetCurrentProcess(),
                (&raw mut c).cast::<PROCESS_MEMORY_COUNTERS>(),
                c.cb,
            )
        };
        (ok != 0).then(|| Memory {
            resident: c.WorkingSetSize as u64,
            private: c.PrivateUsage as u64,
        })
    }

    pub fn give_back() {
        use windows_sys::Win32::System::{
            Memory::{HeapOptimizeResources, HeapSetInformation},
            SystemServices::{
                HEAP_OPTIMIZE_RESOURCES_CURRENT_VERSION, HEAP_OPTIMIZE_RESOURCES_INFORMATION,
            },
        };
        let info = HEAP_OPTIMIZE_RESOURCES_INFORMATION {
            Version: HEAP_OPTIMIZE_RESOURCES_CURRENT_VERSION,
            Flags: 0,
        };
        // SAFETY: a null heap handle means every heap of the process; the struct is plain
        // data of the size passed. The heaps decommit the free memory they hold.
        unsafe {
            HeapSetInformation(
                std::ptr::null_mut(),
                HeapOptimizeResources,
                (&raw const info).cast(),
                std::mem::size_of::<HEAP_OPTIMIZE_RESOURCES_INFORMATION>(),
            );
        }
    }
}

#[cfg(not(any(target_os = "linux", windows)))]
mod imp {
    pub fn read() -> Option<super::Memory> {
        None
    }

    pub fn give_back() {}
}
