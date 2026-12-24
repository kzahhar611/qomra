//! The readings behind [`crate::upgrade`]: one a minute, from Windows' own counters, written to a file on this PC. No administrator is
//! needed, nothing is sent, and what a program does is not looked at: only the name of one that takes a large part of the PC.

use std::collections::HashMap;
use std::io;
use std::os::windows::fs::OpenOptionsExt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use rf_win::drives::DiskKind;
use rf_win::wide::wide;
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE, IDXGIFactory1};
use windows::Win32::System::Performance::{
    PDH_FMT_COUNTERVALUE, PDH_FMT_COUNTERVALUE_ITEM_W, PDH_FMT_DOUBLE, PDH_HCOUNTER, PDH_HQUERY, PDH_MORE_DATA, PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData, PdhGetFormattedCounterArrayW,
    PdhGetFormattedCounterValue, PdhOpenQueryW,
};
use windows::Win32::System::ProcessStatus::{K32GetPerformanceInfo, PERFORMANCE_INFORMATION};
use windows::Win32::System::SystemInformation::{FIRMWARE_TABLE_PROVIDER, GetSystemFirmwareTable};
use windows::core::PCWSTR;

use crate::upgrade::{Drive, Parts, Sample, Samples, board, recent};
use crate::win::Heavy;

/// Windows' counters, asked by their English names (which work in every language).
struct Counters {
    query: PDH_HQUERY,
    paged: Option<PDH_HCOUNTER>,
    idle: Option<PDH_HCOUNTER>,
    latency: Option<PDH_HCOUNTER>,
    queue: Option<PDH_HCOUNTER>,
    cpu: Option<PDH_HCOUNTER>,
    speed: Option<PDH_HCOUNTER>,
    engines: Option<PDH_HCOUNTER>,
    card: Option<PDH_HCOUNTER>,
}
impl Drop for Counters {
    fn drop(&mut self) {
        // SAFETY: opened by us, closed once.
        unsafe { PdhCloseQuery(self.query) };
    }
}
impl Counters {
    fn open(drive: &str) -> Option<Counters> {
        let mut query = PDH_HQUERY(std::ptr::null_mut());
        // SAFETY: valid out-pointer; no data source means this PC as it is now.
        if unsafe { PdhOpenQueryW(PCWSTR::null(), 0, &mut query) } != 0 {
            return None;
        }
        // a counter that this PC does not have is left out
        let add = |path: String| {
            let path = wide(path);
            let mut c = PDH_HCOUNTER(std::ptr::null_mut());
            // SAFETY: an open query, a text with its zero, a valid out-pointer.
            (unsafe { PdhAddEnglishCounterW(query, PCWSTR(path.as_ptr()), 0, &mut c) } == 0).then_some(c)
        };
        let c = Counters {
            query,
            paged: add(r"\Memory\Pages Input/sec".into()),
            idle: add(format!(r"\LogicalDisk({drive})\% Idle Time")),
            latency: add(format!(r"\LogicalDisk({drive})\Avg. Disk sec/Transfer")),
            queue: add(format!(r"\LogicalDisk({drive})\Avg. Disk Queue Length")),
            cpu: add(r"\Processor(_Total)\% Processor Time".into()),
            speed: add(r"\Processor Information(_Total)\% Processor Performance".into()),
            engines: add(r"\GPU Engine(*)\Utilization Percentage".into()),
            card: add(r"\GPU Adapter Memory(*)\Dedicated Usage".into()),
        };
        c.collect();
        Some(c)
    }
    /// The next readings are the averages since the last call.
    fn collect(&self) {
        // SAFETY: an open query.
        unsafe { PdhCollectQueryData(self.query) };
    }
    fn one(c: Option<PDH_HCOUNTER>) -> Option<f64> {
        let mut v = PDH_FMT_COUNTERVALUE::default();
        // SAFETY: a counter of an open query, a valid out-pointer; the number is read as the kind that was asked for.
        unsafe { (PdhGetFormattedCounterValue(c?, PDH_FMT_DOUBLE, None, &mut v) == 0 && v.CStatus <= 1).then(|| v.Anonymous.doubleValue) }.filter(|v| v.is_finite() && *v >= 0.)
    }
    fn many(c: Option<PDH_HCOUNTER>) -> Vec<(String, f64)> {
        let Some(c) = c else { return Vec::new() };
        let (mut size, mut count) = (0, 0);
        // SAFETY: the first call tells the size in bytes; the buffer has at least that much room and is aligned for the items, whose
        // names lie in the same buffer and are copied while it lives.
        unsafe {
            if PdhGetFormattedCounterArrayW(c, PDH_FMT_DOUBLE, &mut size, &mut count, None) != PDH_MORE_DATA {
                return Vec::new();
            }
            let mut buf = vec![PDH_FMT_COUNTERVALUE_ITEM_W::default(); (size as usize).div_ceil(size_of::<PDH_FMT_COUNTERVALUE_ITEM_W>())];
            if PdhGetFormattedCounterArrayW(c, PDH_FMT_DOUBLE, &mut size, &mut count, Some(buf.as_mut_ptr())) != 0 {
                return Vec::new();
            }
            buf.iter()
                .take(count as usize)
                .filter(|i| i.FmtValue.CStatus <= 1 && i.FmtValue.Anonymous.doubleValue.is_finite())
                .filter_map(|i| Some((i.szName.to_string().ok()?, i.FmtValue.Anonymous.doubleValue)))
                .collect()
        }
    }
}

/// The part of the graphics card that is busiest: each part's name carries the program that uses it, and they are added up.
fn busiest_engine(all: Vec<(String, f64)>) -> Option<f64> {
    let mut each: HashMap<String, f64> = HashMap::new();
    for (name, v) in all {
        *each.entry(name.split_once("_luid_").map_or(name.clone(), |x| x.1.into())).or_default() += v;
    }
    each.into_values().max_by(f64::total_cmp)
}

fn percent(v: f64) -> u8 {
    v.clamp(0., 100.).round() as u8
}

fn windows_drive() -> String {
    std::env::var("SystemDrive").ok().filter(|d| d.len() == 2).unwrap_or_else(|| "C:".into())
}

/// The biggest memory of a graphics card, of the real ones.
fn graphics_memory() -> Option<u64> {
    // SAFETY: plain COM calls; every object is the guard's.
    unsafe {
        let f: IDXGIFactory1 = CreateDXGIFactory1().ok()?;
        (0..16).map_while(|i| f.EnumAdapters1(i).ok()).filter_map(|a| a.GetDesc1().ok()).filter(|d| d.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 == 0).map(|d| d.DedicatedVideoMemory as u64).max()
    }
}

/// Takes the readings; each [`Reader::take`] covers the time since the one before.
pub struct Reader {
    counters: Option<Counters>,
    heavy: Heavy,
    card: Option<u64>,
}
impl Default for Reader {
    fn default() -> Self {
        Reader { counters: Counters::open(&windows_drive()), heavy: Heavy::default(), card: graphics_memory() }
    }
}
impl Reader {
    pub fn take(&mut self) -> Option<Sample> {
        let mut m = PERFORMANCE_INFORMATION { cb: size_of::<PERFORMANCE_INFORMATION>() as u32, ..Default::default() };
        // SAFETY: the size given is the structure's.
        unsafe { K32GetPerformanceInfo(&mut m, m.cb) }.ok().ok()?;
        let c = self.counters.as_ref()?;
        c.collect();
        let part = |a: usize, all: usize| percent(a as f64 * 100. / all.max(1) as f64);
        let (busiest, biggest) = self.heavy.take(m.PhysicalTotal as u64 * m.PageSize as u64);
        Some(Sample {
            minute: (crate::now_ms() / 60_000) as u32,
            cpu: percent(Counters::one(c.cpu)?),
            memory: part(m.PhysicalTotal.saturating_sub(m.PhysicalAvailable), m.PhysicalTotal),
            commit: part(m.CommitTotal, m.CommitLimit),
            paged: Counters::one(c.paged).map(|v| v.round() as u32),
            disk: Counters::one(c.idle).map(|v| 100 - percent(v)),
            latency: Counters::one(c.latency).map(|v| (v * 10_000.).round() as u32),
            queue: Counters::one(c.queue).map(|v| (v * 10.).round() as u32),
            speed: Counters::one(c.speed).map(|v| v.round().min(1000.) as u16),
            graphics: busiest_engine(Counters::many(c.engines)).map(percent),
            // (a share of the processor's own memory says nothing about a card)
            graphics_memory: self.card.filter(|t| *t >= 1 << 30).and_then(|t| Some(percent(Counters::many(c.card).into_iter().map(|x| x.1).max_by(f64::total_cmp)? * 100. / t as f64))),
            busiest,
            biggest,
        })
    }
}

/// What this PC is made of, as far as it tells without an administrator.
pub fn parts(startup: usize) -> Parts {
    let drive = windows_drive();
    let root = std::path::PathBuf::from(format!("{drive}\\"));
    const RSMB: FIRMWARE_TABLE_PROVIDER = FIRMWARE_TABLE_PROVIDER(u32::from_be_bytes(*b"RSMB"));
    // SAFETY: the first call tells the size; the second gets that much room.
    let table = unsafe {
        let mut b = vec![0u8; GetSystemFirmwareTable(RSMB, 0, None) as usize];
        let n = if b.is_empty() { 0 } else { GetSystemFirmwareTable(RSMB, 0, Some(&mut b)) as usize };
        b.truncate(n);
        b
    };
    let (slots, laptop) = board(&table);
    let mut m = PERFORMANCE_INFORMATION { cb: size_of::<PERFORMANCE_INFORMATION>() as u32, ..Default::default() };
    // SAFETY: the size given is the structure's.
    let _ = unsafe { K32GetPerformanceInfo(&mut m, m.cb) };
    Parts {
        memory: m.PhysicalTotal as u64 * m.PageSize as u64,
        slots,
        laptop,
        drive: match rf_win::drives::disk_kind(&root) {
            DiskKind::Hdd => Drive::Hard,
            DiskKind::SataSsd | DiskKind::NvmeSsd | DiskKind::DramlessSsd => Drive::Ssd,
            _ => Drive::Unknown,
        },
        drive_free: rf_win::drives::space_of(&root).map(|(a, b)| percent(a.min(b) as f64 * 100. / a.max(b).max(1) as f64)),
        graphics_memory: graphics_memory(),
        startup,
    }
}

const EVERY: Duration = Duration::from_secs(60);

/// Takes a reading each minute while `on`, until the program ends. Only one Qomra does it at a time.
pub fn run(samples: Samples, on: &'static AtomicBool) {
    let body = move || {
        let lock = samples.file.with_extension("lock");
        let mut held = None;
        let mut reader: Option<Reader> = None;
        let mut count = samples.read().len();
        let mut last = Instant::now();
        loop {
            std::thread::sleep(Duration::from_secs(5));
            if !on.load(Ordering::Relaxed) {
                (held, reader) = (None, None);
                count = 0;
                continue;
            }
            if held.is_none() {
                let _ = lock.parent().map(std::fs::create_dir_all);
                // (no sharing: a second Qomra cannot open it, and Windows lets it go when this one ends)
                held = std::fs::OpenOptions::new().create(true).write(true).truncate(true).share_mode(0).open(&lock).ok();
                if held.is_none() {
                    std::thread::sleep(EVERY);
                    continue;
                }
                count = samples.read().len();
            }
            let r = match &mut reader {
                Some(r) if last.elapsed() >= EVERY => r,
                Some(_) => continue,
                None => {
                    // (the first one only sets the start)
                    let mut r = Reader::default();
                    let _ = r.take();
                    (reader, last) = (Some(r), Instant::now());
                    continue;
                }
            };
            let slept = last.elapsed() > EVERY * 2;
            last = Instant::now();
            // a PC that was asleep has no average for that time
            if let Some(s) = r.take().filter(|_| !slept)
                && on.load(Ordering::Relaxed)
                && let Err(e) = samples.add(&s, &mut count)
            {
                log::warn!("assistant: a reading was not kept: {}", e.kind());
            }
        }
    };
    let made: io::Result<_> = std::thread::Builder::new().name("qamra-readings".into()).spawn(body);
    if let Err(e) = made {
        log::warn!("assistant: no readings are taken: {e}");
    }
}

/// The advice from what was kept, now.
pub fn advice(samples: &Samples, startup: usize) -> crate::upgrade::Advice {
    crate::upgrade::advise(&recent(samples.read(), (crate::now_ms() / 60_000) as u32), &parts(startup))
}
