//! The PC check. Rules on numbers this PC measured; no AI, no network, nothing changed.
//!
//! Each finding says what was measured. Things that need an administrator to read (temperature, a drive's own health report) are not
//! read, and so not mentioned as fine either.

use crate::ops::{Busy, Disk, StartupItem};
use crate::{say, visible};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Processor,
    Memory,
    Startup,
    Space,
    Temporary,
}
impl Part {
    /// In the order they are read.
    pub const ALL: [Part; 5] = [Part::Processor, Part::Memory, Part::Startup, Part::Space, Part::Temporary];
    pub fn name(self) -> String {
        match self {
            Part::Processor => say("المعالج", "processor"),
            Part::Memory => say("الذاكرة", "memory"),
            Part::Startup => say("بدء التشغيل", "startup"),
            Part::Space => say("المساحة", "space"),
            Part::Temporary => say("الملفات المؤقتة", "temporary files"),
        }
    }
}

/// How much it matters, worst first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Weight {
    Slows,
    SlowsStartup,
    /// Frees room; does not make anything faster, and says so.
    SpaceOnly,
    Fine,
}
impl Weight {
    pub fn text(self) -> String {
        match self {
            Weight::Slows => say("بيبطّأ", "Slows your PC"),
            Weight::SlowsStartup => say("بيبطّأ الفتح", "Slows startup"),
            Weight::SpaceOnly => say("مساحة بس", "Space only"),
            Weight::Fine => say("سليم", "Healthy"),
        }
    }
}

/// What the button beside it leads to.
#[derive(Clone, Debug, PartialEq)]
pub enum Next {
    None,
    /// Qomra's task manager.
    Tasks,
    /// A plan to end nothing by itself: these startup entries, for the user to tick.
    Startup(Vec<String>),
    /// Old temporary files, as a plan.
    Temp,
    /// The disk usage page.
    Drive(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Finding {
    pub part: Part,
    pub weight: Weight,
    pub title: String,
    /// The numbers behind it.
    pub proof: String,
    pub next: Next,
}

fn size(b: u64) -> String {
    rf_core::format::size(b)
}

/// A single program that keeps half the processor busy for the whole measurement is what a slow PC is usually about.
const BUSY_PROGRAM: f32 = 50.;
const BUSY_ALL: f32 = 85.;
const FULL_MEMORY: f32 = 85.;
/// Windows needs room for updates and its page file.
const LOW_SPACE: f32 = 10.;
const MANY_STARTUP: usize = 4;
const BIG_TEMP: u64 = 1 << 30;

pub fn processor(b: &Busy) -> Finding {
    let top = b.programs.iter().max_by(|a, c| a.cpu_percent.total_cmp(&c.cpu_percent));
    let measured = say(format!("المعالج كله {:.0}% في {:.0} ثواني قياس.", b.cpu_percent, b.seconds), format!("The whole processor: {:.0}% over {:.0} seconds.", b.cpu_percent, b.seconds));
    let (weight, title) = match top {
        Some(t) if t.cpu_percent >= BUSY_PROGRAM => {
            let n = visible(&t.name);
            (Weight::Slows, say(format!("{n} بياخد {:.0}% من المعالج", t.cpu_percent), format!("{n} uses {:.0}% of the processor", t.cpu_percent)))
        }
        _ if b.cpu_percent >= BUSY_ALL => (Weight::Slows, say("المعالج مشغول، ومفيش برنامج واحد هو السبب", "The processor is busy, and no single program is the cause")),
        _ => (Weight::Fine, say("المعالج مرتاح", "The processor has room")),
    };
    Finding { part: Part::Processor, weight, title, proof: measured, next: if weight == Weight::Fine { Next::None } else { Next::Tasks } }
}

pub fn memory(b: &Busy) -> Option<Finding> {
    if b.memory_total == 0 {
        return None;
    }
    let used = b.memory_total.saturating_sub(b.memory_free);
    let percent = used as f32 * 100. / b.memory_total as f32;
    let full = percent >= FULL_MEMORY;
    let mut proof = say(format!("{} من {} مستخدمة.", size(used), size(b.memory_total)), format!("{} of {} in use.", size(used), size(b.memory_total)));
    if full && let Some(t) = b.programs.iter().max_by_key(|p| p.memory_bytes) {
        let n = visible(&t.name);
        proof.push(' ');
        proof.push_str(&say(format!("أكتر واحد: {n} ({}).", size(t.memory_bytes)), format!("Most: {n} ({}).", size(t.memory_bytes))));
    }
    Some(Finding {
        part: Part::Memory,
        weight: if full { Weight::Slows } else { Weight::Fine },
        title: if full { say(format!("الذاكرة مليانة {percent:.0}%"), format!("Memory is {percent:.0}% full")) } else { say("الذاكرة كافية", "There is enough memory") },
        proof,
        next: if full { Next::Tasks } else { Next::None },
    })
}

pub fn startup(items: &[StartupItem]) -> Finding {
    let on: Vec<&StartupItem> = items.iter().filter(|s| s.enabled).collect();
    let mine: Vec<String> = on.iter().filter(|s| !s.machine).map(|s| s.name.clone()).collect();
    let many = on.len() >= MANY_STARTUP;
    let names: Vec<String> = on.iter().take(4).map(|s| visible(&s.name)).collect();
    let more = on.len() - names.len();
    let mut proof = names.join(&say("، ", ", "));
    if more > 0 {
        proof.push_str(&say(format!(" و{more} غيرهم"), format!(" and {more} more")));
    }
    if on.is_empty() {
        proof = say("مفيش برنامج بيفتح مع ويندوز.", "No app opens with Windows.");
    }
    Finding {
        part: Part::Startup,
        weight: if many { Weight::SlowsStartup } else { Weight::Fine },
        title: if many { say(format!("{} برامج بتفتح مع ويندوز", on.len()), format!("{} apps open with Windows", on.len())) } else { say("بدء التشغيل خفيف", "Startup is light") },
        proof,
        next: if many && !mine.is_empty() { Next::Startup(mine) } else { Next::None },
    }
}

/// One for each drive that is short, or one that says all are fine.
pub fn space(disks: &[Disk]) -> Vec<Finding> {
    let mut out: Vec<Finding> = disks
        .iter()
        .filter(|d| d.total > 0 && d.free as f32 * 100. / d.total as f32 <= LOW_SPACE)
        .map(|d| Finding {
            part: Part::Space,
            // only the drive Windows runs from slows it
            weight: if d.system { Weight::Slows } else { Weight::SpaceOnly },
            title: say(format!("المساحة قليلة على {}", d.drive), format!("{} is low on space", d.drive)),
            proof: say(format!("فاضل {} من {}.", size(d.free), size(d.total)), format!("{} free of {}.", size(d.free), size(d.total))),
            next: Next::Drive(d.drive.clone()),
        })
        .collect();
    if out.is_empty() && !disks.is_empty() {
        let proof = disks.iter().map(|d| say(format!("{} فاضل {}", d.drive, size(d.free)), format!("{} {} free", d.drive, size(d.free)))).collect::<Vec<_>>().join(&say("، ", ", "));
        out.push(Finding { part: Part::Space, weight: Weight::Fine, title: say("المساحة كافية", "There is enough space"), proof, next: Next::None });
    }
    out
}

pub fn temporary(count: usize, bytes: u64) -> Finding {
    let big = bytes >= BIG_TEMP;
    Finding {
        part: Part::Temporary,
        weight: if big { Weight::SpaceOnly } else { Weight::Fine },
        title: if big { say(format!("{} ملفات مؤقتة قديمة", size(bytes)), format!("{} of old temporary files", size(bytes))) } else { say("الملفات المؤقتة قليلة", "Few temporary files") },
        proof: if big {
            say(format!("{count} ملف وفولدر محدش لمسهم من يوم. مسحهم بيفضي مساحة، مش بيسرّع الجهاز."), format!("{count} items untouched for a day. Clearing them frees space, it does not add speed."))
        } else {
            size(bytes)
        },
        next: if big { Next::Temp } else { Next::None },
    }
}

/// Worst first; equals stay in reading order.
pub fn sorted(mut f: Vec<Finding>) -> Vec<Finding> {
    f.sort_by_key(|f| f.weight);
    f
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ops::Load;

    fn busy(cpu: f32, top: f32, free: u64) -> Busy {
        Busy { seconds: 3., cpu_percent: cpu, memory_total: 100, memory_free: free, programs: vec![Load { name: "a.exe".into(), pid: 1, cpu_percent: top, memory_bytes: 40, can_end: true }] }
    }
    fn item(n: &str, enabled: bool, machine: bool) -> StartupItem {
        StartupItem { id: n.into(), name: n.into(), enabled, machine }
    }

    #[test]
    fn a_calm_pc_is_called_calm() {
        assert_eq!(processor(&busy(10., 5., 60)).weight, Weight::Fine);
        assert_eq!(memory(&busy(10., 5., 60)).unwrap().weight, Weight::Fine);
        assert_eq!(startup(&[item("a", true, false), item("b", false, false)]).weight, Weight::Fine);
        assert_eq!(temporary(3, 1000).weight, Weight::Fine);
        assert!(space(&[Disk { drive: "C:\\".into(), total: 100, free: 50, system: true }]).iter().all(|f| f.weight == Weight::Fine));
    }

    #[test]
    fn the_cause_is_named_with_its_number() {
        let f = processor(&busy(80., 72., 60));
        assert_eq!((f.weight, f.next), (Weight::Slows, Next::Tasks));
        assert!(f.title.contains("a.exe") && f.title.contains("72%"));
        assert_eq!(processor(&busy(90., 5., 60)).weight, Weight::Slows);
        assert!(memory(&busy(1., 1., 10)).unwrap().title.contains("90%"));
        assert_eq!(memory(&Busy::default()), None, "not measured is not fine");
    }

    #[test]
    fn startup_offers_only_what_can_be_switched_off() {
        let f = startup(&[item("a", true, false), item("b", true, false), item("c", true, true), item("d", true, false), item("e", false, false)]);
        assert_eq!(f.next, Next::Startup(vec!["a".into(), "b".into(), "d".into()]));
    }

    #[test]
    fn cleaning_is_never_called_speed() {
        assert_eq!(temporary(5, 3 << 30).weight, Weight::SpaceOnly);
        let f = space(&[Disk { drive: "C:\\".into(), total: 100, free: 5, system: true }, Disk { drive: "D:\\".into(), total: 100, free: 5, system: false }]);
        assert_eq!(f.iter().map(|f| f.weight).collect::<Vec<_>>(), [Weight::Slows, Weight::SpaceOnly]);
    }

    #[test]
    fn worst_first() {
        let s = sorted(vec![temporary(5, 3 << 30), processor(&busy(1., 1., 50)), memory(&busy(1., 1., 1)).unwrap()]);
        assert_eq!(s.iter().map(|f| f.weight).collect::<Vec<_>>(), [Weight::Slows, Weight::SpaceOnly, Weight::Fine]);
    }
}
