//! 进程资源采样：常驻内存 / CPU 时间 / 线程数。只读自身进程，零新依赖。
//!
//! batch7 RFC §D6-4（资源占用透明）的数据源：daemon 的 `/daemon/status`、serve
//! 的 `/api/admin/stats`，以及 Desktop 在本进程模式下看自己，都从这里取。
//! 只读自身进程——不枚举系统进程树、不需要提权，也不为此扩大系统调用面。
//!
//! 取不到的指标就是 `None`（面板显示为「—」），绝不用 0 冒充。

use serde::{Deserialize, Serialize};

/// 一次进程资源采样。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ProcessStats {
    /// 常驻内存（工作集 / RSS），字节。
    pub rss_bytes: Option<u64>,
    /// 常驻内存峰值，字节。
    pub peak_rss_bytes: Option<u64>,
    /// 累计 CPU 时间（用户态 + 内核态），秒。瞬时占用率由调用方对两次采样求差：
    /// `Δcpu / Δt / cpu_cores × 100%`。
    pub cpu_secs: Option<f64>,
    /// 线程数。
    pub threads: Option<u32>,
    /// 逻辑处理器数：把 CPU 时间差换算成「占全机算力的百分比」时用。
    pub cpu_cores: u32,
}

/// 平台层能读到的指标（`cpu_cores` 与平台无关，由 [`sample`] 补齐）。
struct PlatformSample {
    rss_bytes: Option<u64>,
    peak_rss_bytes: Option<u64>,
    cpu_secs: Option<f64>,
    threads: Option<u32>,
}

/// 采样当前进程。不会失败：读不到的指标为 `None`。
#[must_use]
pub fn sample() -> ProcessStats {
    let raw = platform::sample();
    ProcessStats {
        rss_bytes: raw.rss_bytes,
        peak_rss_bytes: raw.peak_rss_bytes,
        cpu_secs: raw.cpu_secs,
        threads: raw.threads,
        cpu_cores: std::thread::available_parallelism()
            .map(|n| n.get() as u32)
            .unwrap_or(1),
    }
}

// ── Windows：psapi + GetProcessTimes + Toolhelp ─────────────────

#[cfg(windows)]
mod platform {
    use super::PlatformSample;
    use std::mem::{size_of, zeroed};
    use windows_sys::Win32::Foundation::{CloseHandle, FILETIME, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Thread32First, Thread32Next, TH32CS_SNAPTHREAD, THREADENTRY32,
    };
    use windows_sys::Win32::System::ProcessStatus::{
        GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS,
    };
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};

    pub(super) fn sample() -> PlatformSample {
        // SAFETY: GetCurrentProcess 返回伪句柄（不需要关闭），对任意线程可调用。
        let process = unsafe { GetCurrentProcess() };

        let mut memory = PROCESS_MEMORY_COUNTERS {
            cb: size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
            PageFaultCount: 0,
            PeakWorkingSetSize: 0,
            WorkingSetSize: 0,
            QuotaPeakPagedPoolUsage: 0,
            QuotaPagedPoolUsage: 0,
            QuotaPeakNonPagedPoolUsage: 0,
            QuotaNonPagedPoolUsage: 0,
            PagefileUsage: 0,
            PeakPagefileUsage: 0,
        };
        // SAFETY: process 是有效句柄；memory 已按 cb 初始化，大小与 struct 一致。
        let memory_ok = unsafe { GetProcessMemoryInfo(process, &mut memory, memory.cb) } != 0;

        // SAFETY: 四个 FILETIME 都是零初始化的合法出参。
        let (mut creation, mut exit, mut kernel, mut user) = unsafe {
            (
                zeroed::<FILETIME>(),
                zeroed::<FILETIME>(),
                zeroed::<FILETIME>(),
                zeroed::<FILETIME>(),
            )
        };
        // SAFETY: process 是有效句柄；四个指针都指向有效的 FILETIME。
        let times_ok =
            unsafe { GetProcessTimes(process, &mut creation, &mut exit, &mut kernel, &mut user) }
                != 0;

        PlatformSample {
            rss_bytes: memory_ok.then_some(memory.WorkingSetSize as u64),
            peak_rss_bytes: memory_ok.then_some(memory.PeakWorkingSetSize as u64),
            // FILETIME 是自 1601 年起的 100ns 计数。
            cpu_secs: times_ok
                .then(|| (filetime_ticks(kernel) + filetime_ticks(user)) as f64 / 1e7),
            threads: count_threads(),
        }
    }

    fn filetime_ticks(value: FILETIME) -> u64 {
        (u64::from(value.dwHighDateTime) << 32) | u64::from(value.dwLowDateTime)
    }

    /// 本进程的线程数：Toolhelp 的线程快照里数 owner 是本进程的条目。
    fn count_threads() -> Option<u32> {
        // SAFETY: 失败返回 INVALID_HANDLE_VALUE；成功时由下面的 CloseHandle 释放。
        let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) };
        if snapshot == INVALID_HANDLE_VALUE {
            return None;
        }
        let pid = std::process::id();
        let mut entry = THREADENTRY32 {
            dwSize: size_of::<THREADENTRY32>() as u32,
            cntUsage: 0,
            th32ThreadID: 0,
            th32OwnerProcessID: 0,
            tpBasePri: 0,
            tpDeltaPri: 0,
            dwFlags: 0,
        };
        let mut count = 0u32;
        // SAFETY: entry 已按 dwSize 初始化；循环内只读系统回填的条目。
        let mut more = unsafe { Thread32First(snapshot, &mut entry) } != 0;
        while more {
            if entry.th32OwnerProcessID == pid {
                count += 1;
            }
            // SAFETY: 同上。
            more = unsafe { Thread32Next(snapshot, &mut entry) } != 0;
        }
        // SAFETY: snapshot 是 CreateToolhelp32Snapshot 返回的有效句柄，只关闭一次。
        unsafe { CloseHandle(snapshot) };
        Some(count)
    }
}

// ── Linux：/proc ────────────────────────────────────────────────

/// `/proc/self/stat` 的 comm 字段可能含空格与括号，所以从最后一个 `)` 之后
/// 开始按空白切分。跳过 state(3) 之后，第 11、12 个 token 依次是 utime(14)、
/// stime(15)，第 17 个是 num_threads(20)；返回 `(utime, stime, num_threads)`。
#[cfg(any(target_os = "linux", test))]
fn parse_proc_stat(text: &str) -> Option<(u64, u64, u32)> {
    let rest = text.rsplit_once(')')?.1;
    let mut fields = rest.split_whitespace().skip(1);
    let utime: u64 = fields.nth(10)?.parse().ok()?;
    let stime: u64 = fields.next()?.parse().ok()?;
    // 越过 cutime(16)、cstime(17)、priority(18)、nice(19)。
    let threads: u32 = fields.nth(4)?.parse().ok()?;
    Some((utime, stime, threads))
}

/// 从 `/proc/self/status` 里取 `VmRSS:` / `VmHWM:` 这类以 kB 计的一行，换算成字节。
#[cfg(any(target_os = "linux", test))]
fn parse_proc_status_kb(text: &str, key: &str) -> Option<u64> {
    let line = text.lines().find(|line| line.starts_with(key))?;
    let kb: u64 = line[key.len()..].split_whitespace().next()?.parse().ok()?;
    kb.checked_mul(1024)
}

#[cfg(target_os = "linux")]
mod platform {
    use super::{parse_proc_stat, parse_proc_status_kb, PlatformSample};

    pub(super) fn sample() -> PlatformSample {
        let stat = std::fs::read_to_string("/proc/self/stat").ok();
        let status = std::fs::read_to_string("/proc/self/status").ok();
        let ticks = stat.as_deref().and_then(parse_proc_stat);
        // SAFETY: sysconf(_SC_CLK_TCK) 只读系统配置。
        let clock_ticks = unsafe { libc::sysconf(libc::_SC_CLK_TCK) };
        PlatformSample {
            rss_bytes: status
                .as_deref()
                .and_then(|text| parse_proc_status_kb(text, "VmRSS:")),
            peak_rss_bytes: status
                .as_deref()
                .and_then(|text| parse_proc_status_kb(text, "VmHWM:")),
            cpu_secs: ticks
                .zip((clock_ticks > 0).then_some(clock_ticks as f64))
                .map(|((utime, stime, _), ticks_per_sec)| (utime + stime) as f64 / ticks_per_sec),
            threads: ticks.map(|(_, _, threads)| threads),
        }
    }
}

// ── macOS：getrusage + task_info ────────────────────────────────

#[cfg(target_os = "macos")]
mod platform {
    use super::PlatformSample;
    use std::mem;

    pub(super) fn sample() -> PlatformSample {
        // SAFETY: RUSAGE_SELF 只读本进程；usage 是零初始化的出参。
        let mut usage: libc::rusage = unsafe { mem::zeroed() };
        // SAFETY: 同上。
        let usage_ok = unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut usage) } == 0;
        PlatformSample {
            rss_bytes: resident_size(),
            // macOS 的 ru_maxrss 单位是字节（Linux 是 kB）。
            peak_rss_bytes: usage_ok.then_some(usage.ru_maxrss as u64),
            cpu_secs: usage_ok.then(|| {
                (usage.ru_utime.tv_sec as f64 + f64::from(usage.ru_utime.tv_usec) / 1e6)
                    + (usage.ru_stime.tv_sec as f64 + f64::from(usage.ru_stime.tv_usec) / 1e6)
            }),
            threads: None,
        }
    }

    /// 当前常驻内存：`task_info(MACH_TASK_BASIC_INFO)`。
    fn resident_size() -> Option<u64> {
        let mut info: libc::mach_task_basic_info = unsafe { mem::zeroed() };
        let mut count = libc::MACH_TASK_BASIC_INFO_COUNT;
        // libc 把 mach API 拆到了独立的 `mach2` crate，`mach_task_self` 在 libc 里
        // 标了 deprecated；为一个调用引新依赖不值，这里显式允许。
        #[allow(deprecated)]
        // SAFETY: mach_task_self() 返回本任务的端口；info 与 count 按 flavor 的
        // 约定初始化。
        let status = unsafe {
            libc::task_info(
                libc::mach_task_self(),
                libc::MACH_TASK_BASIC_INFO,
                &mut info as *mut _ as libc::task_info_t,
                &mut count,
            )
        };
        // mach_task_basic_info 是 packed(4) 结构体：只按值取字段，不取引用。
        (status == 0).then_some(info.resident_size)
    }
}

// ── 其它平台：全部取不到 ────────────────────────────────────────

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
mod platform {
    use super::PlatformSample;

    pub(super) fn sample() -> PlatformSample {
        PlatformSample {
            rss_bytes: None,
            peak_rss_bytes: None,
            cpu_secs: None,
            threads: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 本机采样：各平台都该拿到的指标必须拿得到，且数值合理。
    #[test]
    fn sample_reports_sane_values_for_this_process() {
        let stats = sample();
        assert!(stats.cpu_cores >= 1, "{stats:?}");
        if !cfg!(any(windows, target_os = "linux", target_os = "macos")) {
            assert_eq!(stats.rss_bytes, None);
            return;
        }
        assert!(stats.rss_bytes.is_some_and(|rss| rss > 0), "{stats:?}");
        assert!(
            stats.peak_rss_bytes.is_some_and(|peak| peak > 0),
            "{stats:?}"
        );
        assert!(stats.cpu_secs.is_some_and(|secs| secs >= 0.0), "{stats:?}");
        // macOS 没有取线程数；其余两个平台有。
        if !cfg!(target_os = "macos") {
            assert!(
                stats.threads.is_some_and(|threads| threads > 0),
                "{stats:?}"
            );
        }
    }

    #[test]
    fn proc_stat_parses_after_the_last_paren_and_maps_fields() {
        // 真实形态：comm (字段 2) 可以含空格与括号；之后依次是 state(3) …
        // utime(14)、stime(15) … num_threads(20) …
        let text = "4242 (code (agent) x) S 1 4242 4242 0 -1 4194304 100 0 0 0 1250 340 0 0 20 0 7 0 987654 1000";
        assert_eq!(parse_proc_stat(text), Some((1250, 340, 7)));
        assert_eq!(parse_proc_stat("no-parenthesis"), None);
        assert_eq!(parse_proc_stat("1 (x) S 1"), None, "字段不足");
    }

    #[test]
    fn proc_status_kb_line_is_converted_to_bytes() {
        let status =
            "Name:\tdtcode\nVmPeak:\t  2048000 kB\nVmHWM:\t   512 kB\nVmRSS:\t    300 kB\n";
        assert_eq!(parse_proc_status_kb(status, "VmRSS:"), Some(300 * 1024));
        assert_eq!(parse_proc_status_kb(status, "VmHWM:"), Some(512 * 1024));
        assert_eq!(parse_proc_status_kb(status, "VmSwap:"), None);
        assert_eq!(parse_proc_status_kb("VmRSS: garbage", "VmRSS:"), None);
    }
}
