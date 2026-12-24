//! The one line about the PC: Qomra's version, Windows, how many cores and how much memory. No name, no path, nothing else.

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pc {
    pub qomra: String,
    /// 10 or 11.
    pub windows: u32,
    /// 0 when it could not be read: it is left out then.
    pub cores: u32,
    pub memory_gb: u32,
}

impl Pc {
    /// "Qomra 1.0.0 · Windows 11 · 8 cores · 16 GB of memory": shown and sent as it is.
    pub fn line(&self, arabic: bool) -> String {
        let mut parts = vec![format!("{} {}", if arabic { "قمرة" } else { "Qomra" }, self.qomra), format!("Windows {}", self.windows)];
        match (self.cores, arabic) {
            (0, _) => {}
            (1, true) => parts.push("معالج نواة واحدة".into()),
            (2, true) => parts.push("معالج نواتين".into()),
            (n @ 3..=10, true) => parts.push(format!("معالج {n} أنوية")),
            (n, true) => parts.push(format!("معالج {n} نواة")),
            (1, false) => parts.push("1 core".into()),
            (n, false) => parts.push(format!("{n} cores")),
        }
        if self.memory_gb > 0 {
            parts.push(if arabic { format!("{} جيجا رام", self.memory_gb) } else { format!("{} GB of memory", self.memory_gb) });
        }
        parts.join(" · ")
    }
}

/// The processor's cores (not its threads), or 0.
#[cfg(windows)]
pub fn cores() -> u32 {
    use windows::Win32::System::SystemInformation::{GetLogicalProcessorInformationEx, RelationProcessorCore, SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX};
    let mut len = 0u32;
    // SAFETY: with no buffer it only tells the size.
    let _ = unsafe { GetLogicalProcessorInformationEx(RelationProcessorCore, None, &mut len) };
    // (eight-byte pieces: the records hold pointers' worth of data and must be aligned)
    let mut buf = vec![0u64; (len as usize).div_ceil(8)];
    if buf.is_empty() {
        return 0;
    }
    // SAFETY: the buffer is at least `len` bytes long and aligned.
    if unsafe { GetLogicalProcessorInformationEx(RelationProcessorCore, Some(buf.as_mut_ptr().cast::<SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX>()), &mut len) }.is_err() {
        return 0;
    }
    // each record is `Relationship: u32, Size: u32, ...`, and one record is one core
    let bytes: Vec<u8> = buf.iter().flat_map(|w| w.to_ne_bytes()).take(len as usize).collect();
    let (mut at, mut n) = (0usize, 0u32);
    while let Some(size) = bytes.get(at + 4..at + 8).and_then(|b| b.try_into().ok()).map(u32::from_ne_bytes) {
        if size == 0 {
            break;
        }
        n += 1;
        at += size as usize;
    }
    n
}

/// The memory in whole gigabytes, as it is sold, or 0.
#[cfg(windows)]
pub fn memory_gb() -> u32 {
    use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    let mut m = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    // SAFETY: fills the structure, whose size it is told.
    if unsafe { GlobalMemoryStatusEx(&mut m) }.is_err() {
        return 0;
    }
    (m.ullTotalPhys as f64 / (1u64 << 30) as f64).round() as u32
}

#[cfg(not(windows))]
pub fn cores() -> u32 {
    0
}

#[cfg(not(windows))]
pub fn memory_gb() -> u32 {
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pc(cores: u32, memory_gb: u32) -> Pc {
        Pc { qomra: "1.0.0".into(), windows: 11, cores, memory_gb }
    }

    #[test]
    fn the_line_is_the_designs() {
        assert_eq!(pc(8, 16).line(false), "Qomra 1.0.0 · Windows 11 · 8 cores · 16 GB of memory");
        assert_eq!(pc(8, 16).line(true), "قمرة 1.0.0 · Windows 11 · معالج 8 أنوية · 16 جيجا رام");
        assert_eq!(pc(24, 64).line(true), "قمرة 1.0.0 · Windows 11 · معالج 24 نواة · 64 جيجا رام");
    }

    #[test]
    fn what_was_not_read_is_left_out() {
        assert_eq!(pc(0, 0).line(false), "Qomra 1.0.0 · Windows 11");
    }

    #[test]
    #[cfg(windows)]
    #[ignore = "reads this PC"]
    fn this_pc_has_cores_and_memory() {
        let threads = std::thread::available_parallelism().unwrap().get() as u32;
        let (c, m) = (cores(), memory_gb());
        assert!(c >= 1 && c <= threads.max(1) * 64, "{c} cores, {threads} threads");
        assert!((1..=4096).contains(&m), "{m} GB");
        assert!(Pc { qomra: "1.0.0".into(), windows: 11, cores: c, memory_gb: m }.line(true).chars().count() <= 300);
    }
}
