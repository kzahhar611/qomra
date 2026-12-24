//! Which single part of this PC would help most if it were a better one, or whether the cause is a program and no part at all.
//!
//! From readings of many hours ([`Sample`], one a minute while Qomra runs), kept on this PC only and for a week. Rules on numbers, no AI.
//! It never says how much faster anything will be: that cannot be known from here.

use std::collections::HashMap;
use std::io::{self, BufRead, Write};
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::{say, visible};

/// One minute of this PC, as averages over it. What could not be read is `None`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Sample {
    /// Minutes since 1970.
    #[serde(rename = "t")]
    pub minute: u32,
    #[serde(rename = "c")]
    pub cpu: u8,
    /// Used memory, and the promised memory (commit) against its limit, in percent.
    #[serde(rename = "m")]
    pub memory: u8,
    #[serde(rename = "k")]
    pub commit: u8,
    /// Pages a second that had to come back from the disk.
    #[serde(rename = "p", skip_serializing_if = "Option::is_none")]
    pub paged: Option<u32>,
    /// The Windows drive: how much of the time it was at work, how long one request took (in tenths of a millisecond), and how many waited
    /// (in tenths).
    #[serde(rename = "d", skip_serializing_if = "Option::is_none")]
    pub disk: Option<u8>,
    #[serde(rename = "l", skip_serializing_if = "Option::is_none")]
    pub latency: Option<u32>,
    #[serde(rename = "q", skip_serializing_if = "Option::is_none")]
    pub queue: Option<u32>,
    /// The processor's speed against its rated one, in percent: well under 100 while it is busy means that heat or power holds it back.
    #[serde(rename = "s", skip_serializing_if = "Option::is_none")]
    pub speed: Option<u16>,
    #[serde(rename = "g", skip_serializing_if = "Option::is_none")]
    pub graphics: Option<u8>,
    #[serde(rename = "v", skip_serializing_if = "Option::is_none")]
    pub graphics_memory: Option<u8>,
    /// The program with the most processor time (its name, its part of the whole processor), and the one with the most memory (of the
    /// whole memory). Only heavy ones.
    #[serde(rename = "a", skip_serializing_if = "Option::is_none")]
    pub busiest: Option<(String, u8)>,
    #[serde(rename = "b", skip_serializing_if = "Option::is_none")]
    pub biggest: Option<(String, u8)>,
}

// ------------------------------------------------------------------------------------------------ keeping them

/// A week of a PC that is never switched off.
pub const KEPT: usize = 7 * 24 * 60;

pub struct Samples {
    pub file: PathBuf,
}
impl Samples {
    pub fn read(&self) -> Vec<Sample> {
        let Ok(f) = std::fs::File::open(&self.file) else { return Vec::new() };
        // (a line that was cut off by a power failure is left out)
        io::BufReader::new(f).lines().map_while(Result::ok).filter_map(|l| serde_json::from_str(&l).ok()).collect()
    }
    /// Adds one; `count` is how many the file holds. Old ones are let go in batches, so that the file is not written anew each minute.
    pub fn add(&self, s: &Sample, count: &mut usize) -> io::Result<()> {
        if let Some(d) = self.file.parent() {
            std::fs::create_dir_all(d)?;
        }
        if *count >= KEPT + KEPT / 10 {
            let kept = recent(self.read(), s.minute);
            let new = self.file.with_extension("new");
            let mut out = io::BufWriter::new(std::fs::File::create(&new)?);
            for k in &kept {
                writeln!(out, "{}", serde_json::to_string(k)?)?;
            }
            out.into_inner().map_err(io::IntoInnerError::into_error)?.sync_all()?;
            std::fs::rename(&new, &self.file)?;
            *count = kept.len();
        }
        let mut f = std::fs::OpenOptions::new().create(true).append(true).open(&self.file)?;
        f.write_all(format!("{}\n", serde_json::to_string(s)?).as_bytes())?;
        *count += 1;
        Ok(())
    }
    pub fn delete(&self) -> io::Result<()> {
        match std::fs::remove_file(&self.file) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }
}

/// Those of the last week, in order. (A clock that was set back leaves samples from "later": they are let go.)
pub fn recent(mut all: Vec<Sample>, now: u32) -> Vec<Sample> {
    all.retain(|s| s.minute <= now && now - s.minute < KEPT as u32);
    all.sort_by_key(|s| s.minute);
    all.dedup_by_key(|s| s.minute);
    all
}

// ------------------------------------------------------------------------------------------------ what is in the PC

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Drive {
    /// Turning discs.
    Hard,
    Ssd,
    #[default]
    Unknown,
}

/// The memory places on the board, as the board tells them (SMBIOS). Often right, not always.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Slots {
    pub all: usize,
    pub free: usize,
    /// "DDR4".
    pub kind: Option<&'static str>,
    pub installed: u64,
    pub most: Option<u64>,
    /// Chips on the board itself: nothing to take out.
    pub fixed: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Parts {
    pub memory: u64,
    pub slots: Option<Slots>,
    pub laptop: Option<bool>,
    pub drive: Drive,
    pub drive_free: Option<u8>,
    /// The graphics card's own memory. Little or none: graphics that are part of the processor.
    pub graphics_memory: Option<u64>,
    /// Programs that start with Windows.
    pub startup: usize,
}

/// Reads the board's table (the `RSMB` one of `GetSystemFirmwareTable`): the memory places, and whether this is a laptop.
pub fn board(table: &[u8]) -> (Option<Slots>, Option<bool>) {
    let mut s = Slots::default();
    let mut laptop = None;
    let mut found = false;
    // (a header of eight bytes, then the structures: type, length, handle, fields, and texts that end with two zeros)
    let mut at = table.get(8..).unwrap_or_default();
    while at.len() >= 4 {
        let (kind, len) = (at[0], usize::from(at[1]));
        if len < 4 || len > at.len() || kind == 127 {
            break;
        }
        let f = &at[..len];
        let byte = |i: usize| f.get(i).copied();
        let word = |i: usize| f.get(i..i + 2).map(|b| u16::from_le_bytes([b[0], b[1]]));
        let long = |i: usize| f.get(i..i + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
        match kind {
            3 => {
                laptop = match byte(5).map(|b| b & 0x7f) {
                    Some(8..=10 | 14 | 30..=32) => Some(true),
                    Some(3..=7 | 13 | 15 | 16 | 35 | 36) => Some(false),
                    _ => laptop,
                }
            }
            // the system's memory, not a card's
            16 if byte(5) == Some(3) => {
                let most = match long(7) {
                    Some(0x8000_0000) => f.get(15..23).map(|b| u64::from_le_bytes(b.try_into().unwrap_or_default())),
                    Some(k) => Some(u64::from(k) << 10),
                    None => None,
                };
                s.most = Some(s.most.unwrap_or(0) + most.unwrap_or(0)).filter(|m| *m > 0);
            }
            17 => {
                let size = match word(12) {
                    None | Some(0) => 0,
                    Some(0x7fff) => u64::from(long(28).unwrap_or(0) & 0x7fff_ffff) << 20,
                    // (unknown: something is there)
                    Some(0xffff) => 1,
                    Some(k) if k & 0x8000 != 0 => u64::from(k & 0x7fff) << 10,
                    Some(m) => u64::from(m) << 20,
                };
                found = true;
                s.all += 1;
                if size == 0 {
                    s.free += 1;
                } else {
                    s.installed += size;
                    s.fixed |= byte(14) == Some(0x0b);
                    s.kind = match byte(18) {
                        Some(0x18) => Some("DDR3"),
                        Some(0x1a) => Some("DDR4"),
                        Some(0x22) => Some("DDR5"),
                        Some(0x1d) => Some("LPDDR3"),
                        Some(0x1e) => Some("LPDDR4"),
                        Some(0x23) => Some("LPDDR5"),
                        _ => s.kind,
                    };
                }
            }
            _ => {}
        }
        let rest = &at[len..];
        let Some(end) = rest.windows(2).position(|w| w == [0, 0]) else { break };
        at = &rest[end + 2..];
    }
    // the low-power kinds are always soldered
    s.fixed |= s.kind.is_some_and(|k| k.starts_with("LP"));
    (found.then_some(s), laptop)
}

// ------------------------------------------------------------------------------------------------ the advice

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Memory,
    Ssd,
    Graphics,
    Processor,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Cause {
    /// One program, by its name.
    Program(String),
    /// The Windows drive is nearly full.
    Space,
    /// Heat or the power plan holds the processor back.
    Held,
    /// An SSD that is slow all the same: its health, or something that writes all the time.
    DriveWork,
    Startup,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Answer {
    /// Minutes that are there, and minutes that are needed.
    NotYet { have: usize, need: usize },
    Part(Part),
    /// No part would help before this is looked at.
    Software(Cause),
    Nothing,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sure {
    Fairly,
    Very,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Advice {
    pub answer: Answer,
    pub sure: Sure,
    /// What was measured.
    pub reasons: Vec<String>,
    /// To look at before money is spent.
    pub check: Vec<String>,
}

/// Four hours of use, over most of a day: a quarter of an hour of copying files says nothing about a PC.
const NEEDED: usize = 240;
const NEEDED_SPAN: u32 = 20 * 60;
/// How much of the time a shortage must be there to count.
const OFTEN: f32 = 0.10;
const VERY_OFTEN: f32 = 0.25;

fn share(all: &[Sample], is: impl Fn(&Sample) -> bool) -> f32 {
    all.iter().filter(|s| is(s)).count() as f32 / all.len().max(1) as f32
}
/// Used up, and pages go back and forth to the disk: full memory alone is only good use of it.
fn memory_short(s: &Sample) -> bool {
    s.memory >= 85 && (s.paged.is_some_and(|p| p >= 100) || s.commit >= 90)
}
fn disk_short(s: &Sample) -> bool {
    s.disk.is_some_and(|d| d >= 80) && (s.latency.is_some_and(|l| l >= 200) || s.queue.is_some_and(|q| q >= 20))
}
fn cpu_short(s: &Sample) -> bool {
    s.cpu >= 85
}
fn graphics_short(s: &Sample) -> bool {
    s.graphics.is_some_and(|g| g >= 90) || (s.graphics_memory.is_some_and(|g| g >= 92) && s.graphics.is_some_and(|g| g >= 50))
}

/// The program that stands behind most of the samples picked by `is`, with at least `least` percent in them.
fn one_program(all: &[Sample], is: impl Fn(&Sample) -> bool, of: impl Fn(&Sample) -> Option<&(String, u8)>, least: u8) -> Option<String> {
    let picked: Vec<&Sample> = all.iter().filter(|s| is(s)).collect();
    let mut count: HashMap<&str, usize> = HashMap::new();
    for (name, much) in picked.iter().filter_map(|s| of(s)) {
        if *much >= least {
            *count.entry(name).or_default() += 1;
        }
    }
    let (name, n) = count.into_iter().max_by(|a, b| a.1.cmp(&b.1).then(b.0.cmp(a.0)))?;
    (n * 10 >= picked.len() * 6).then(|| name.to_string())
}

fn percent(x: f32) -> String {
    // (a share under one percent is not nothing)
    format!("{:.0}%", (x * 100.).max(1.))
}

pub fn advise(all: &[Sample], pc: &Parts) -> Advice {
    let span = match all {
        [a, .., b] => b.minute.saturating_sub(a.minute),
        _ => 0,
    };
    if all.len() < NEEDED || span < NEEDED_SPAN {
        return Advice { answer: Answer::NotYet { have: all.len(), need: NEEDED }, sure: Sure::Fairly, reasons: Vec::new(), check: Vec::new() };
    }
    let (memory, disk, cpu, graphics) = (share(all, memory_short), share(all, disk_short), share(all, cpu_short), share(all, graphics_short));
    // memory that is short keeps the disk busy too: then the disk is not the cause
    let disk_alone = share(all, |s| disk_short(s) && !memory_short(s));
    // a hard disk that is often at its end is the cause at a smaller share already
    let disk_counts = disk_alone >= if pc.drive == Drive::Hard { OFTEN / 2. } else { OFTEN };

    let mut worst: Vec<(Part, f32)> = Vec::new();
    if memory >= OFTEN {
        worst.push((Part::Memory, memory));
    }
    if disk_counts {
        worst.push((Part::Ssd, disk_alone));
    }
    if cpu >= OFTEN {
        worst.push((Part::Processor, cpu));
    }
    if graphics >= OFTEN {
        worst.push((Part::Graphics, graphics));
    }
    worst.sort_by(|a, b| b.1.total_cmp(&a.1));

    let mut reasons = Vec::new();
    let mut check = Vec::new();
    let Some((part, much)) = worst.first().copied() else {
        if let Some(free) = pc.drive_free.filter(|f| *f < 10) {
            reasons.push(say(format!("فاضل {free}% بس من هارد Windows."), format!("Only {free}% of the Windows drive is free.")));
            return Advice { answer: Answer::Software(Cause::Space), sure: Sure::Very, reasons, check };
        }
        reasons.push(say(
            format!("في {} قياس، المعالج والذاكرة والهارد ماوصلوش لآخرهم غير نادر.", all.len()),
            format!("In {} readings, the processor, memory and drive were rarely at their limit.", all.len()),
        ));
        if pc.startup >= 8 {
            reasons.push(say(format!("{} برنامج بيفتحوا مع Windows.", pc.startup), format!("{} programs start with Windows.", pc.startup)));
            return Advice { answer: Answer::Software(Cause::Startup), sure: Sure::Fairly, reasons, check };
        }
        return Advice { answer: Answer::Nothing, sure: if all.len() >= 2 * NEEDED { Sure::Very } else { Sure::Fairly }, reasons, check };
    };
    let mut sure = if much >= VERY_OFTEN && all.len() >= 2 * NEEDED { Sure::Very } else { Sure::Fairly };
    let time = percent(much);
    let answer = match part {
        Part::Memory => {
            reasons.push(say(
                format!("الذاكرة كانت على آخرها والجهاز بينقل منها للهارد في {time} من الوقت."),
                format!("Memory was full and Windows was moving it to the drive {time} of the time."),
            ));
            if let Some(p) = one_program(all, memory_short, |s| s.biggest.as_ref(), 40) {
                reasons.push(say(format!("«{}» لوحده واخد أكتر من 40% من الذاكرة ساعتها.", visible(&p)), format!("“{}” alone held over 40% of the memory at those times.", visible(&p))));
                Answer::Software(Cause::Program(p))
            } else {
                memory_checks(pc, &mut check);
                Answer::Part(Part::Memory)
            }
        }
        Part::Ssd => {
            reasons.push(say(format!("هارد Windows كان مشغول والطلبات بتستنى في {time} من الوقت."), format!("The Windows drive was busy with requests waiting {time} of the time.")));
            match pc.drive {
                Drive::Hard => {
                    reasons.push(say("الهارد من النوع القديم اللي بيلف (HDD).", "It is a spinning hard disk (HDD)."));
                    check.push(say("شوف جهازك بياخد SSD مقاس 2.5 بوصة ولا M.2.", "See whether your PC takes a 2.5-inch or an M.2 SSD."));
                    check.push(say("خد نسخة من ملفاتك قبل ما تنقل Windows.", "Back up your files before you move Windows."));
                    Answer::Part(Part::Ssd)
                }
                _ if pc.drive_free.is_some_and(|f| f < 10) => {
                    let f = pc.drive_free.unwrap_or(0);
                    reasons.push(say(format!("فاضل فيه {f}% بس، والمساحة القليلة بتبطّأه."), format!("Only {f}% of it is free, and little free space slows it down.")));
                    Answer::Software(Cause::Space)
                }
                // an SSD already, or not known: a new one is not what this says
                kind => {
                    if kind == Drive::Ssd {
                        reasons.push(say("وهو SSD بالفعل، فقطعة جديدة مش أول حل.", "It is an SSD already, so a new one is not the first thing to try."));
                    }
                    check.push(say("شوف في مدير المهام مين بيكتب على الهارد كتير.", "See in the task manager which program writes a lot."));
                    check.push(say("راجع صحة الهارد ببرنامج الشركة اللي عملته.", "Check the drive's health with its maker's own tool."));
                    sure = Sure::Fairly;
                    Answer::Software(Cause::DriveWork)
                }
            }
        }
        Part::Processor => {
            reasons.push(say(format!("المعالج كان فوق 85% في {time} من الوقت."), format!("The processor was above 85% {time} of the time.")));
            let busy: Vec<u16> = all.iter().filter(|s| s.cpu >= 60).filter_map(|s| s.speed).collect();
            let held = busy.iter().filter(|s| **s < 80).count();
            if busy.len() >= 10 && held * 2 >= busy.len() {
                reasons.push(say("وهو مشغول كان شغال بأقل من 80% من سرعته الأصلية: حرارة أو إعداد طاقة.", "While busy it ran below 80% of its rated speed: heat, or a power setting."));
                check.push(say("نضّف المروحة وفتحات الهوا، وشوف وضع الطاقة في Windows.", "Clean the fan and the air vents, and look at the Windows power mode."));
                Answer::Software(Cause::Held)
            } else if let Some(p) = one_program(all, cpu_short, |s| s.busiest.as_ref(), 50) {
                reasons.push(say(format!("«{}» لوحده واخد نص المعالج أو أكتر ساعتها.", visible(&p)), format!("“{}” alone used half of the processor or more at those times.", visible(&p))));
                Answer::Software(Cause::Program(p))
            } else {
                board_or_laptop(pc, &mut check);
                check.push(say("المعالج الجديد لازم يكون متوافق مع اللوحة الأم.", "A new processor must fit your motherboard."));
                Answer::Part(Part::Processor)
            }
        }
        Part::Graphics => {
            reasons.push(say(format!("كارت الشاشة كان على آخره في {time} من الوقت."), format!("The graphics were at their limit {time} of the time.")));
            if pc.graphics_memory.is_some_and(|m| m < 1 << 30) {
                reasons.push(say("والجهاز شغال بكارت الشاشة المدمج.", "The PC uses the graphics built into the processor."));
            }
            board_or_laptop(pc, &mut check);
            check.push(say("شوف قدرة الباور سبلاي والمساحة جوه الكيسة.", "Check the power supply and the room in the case."));
            Answer::Part(Part::Graphics)
        }
    };
    // the others that count too, so that one part is not taken for the whole story
    for (p, m) in worst.iter().skip(1) {
        let m = percent(*m);
        reasons.push(match p {
            Part::Memory => say(format!("والذاكرة كمان كانت على آخرها في {m} من الوقت."), format!("Memory was short too, {m} of the time.")),
            Part::Ssd => say(format!("والهارد كمان كان مشغول في {m} من الوقت."), format!("The drive was busy too, {m} of the time.")),
            Part::Processor => say(format!("والمعالج كمان كان فوق 85% في {m} من الوقت."), format!("The processor was above 85% too, {m} of the time.")),
            Part::Graphics => say(format!("وكارت الشاشة كمان كان على آخره في {m} من الوقت."), format!("The graphics were at their limit too, {m} of the time.")),
        });
    }
    if part == Part::Memory && disk > disk_alone && disk >= OFTEN {
        reasons.push(say("والهارد كان مشغول في نفس اللحظات بسبب نقص الذاكرة.", "The drive was busy at the same moments, because memory was short."));
    }
    // two that are as bad as each other
    if worst.get(1).is_some_and(|w| much - w.1 < 0.05) {
        sure = Sure::Fairly;
    }
    Advice { answer, sure, reasons, check }
}

fn memory_checks(pc: &Parts, check: &mut Vec<String>) {
    let gb = |b: u64| format!("{:.0} GB", b as f64 / f64::from(1 << 30));
    let Some(s) = &pc.slots else {
        check.push(say("الجهاز مش بيقول أماكن الذاكرة: شوف دليل الجهاز.", "This PC does not say which memory places it has: look in its manual."));
        return;
    };
    if s.most.is_some_and(|m| s.installed >= m) {
        check.push(say(
            format!("اللوحة بتقول إن أقصى ذاكرة {}، وهي اللي موجودة: غالبًا مش هتزيد.", gb(s.most.unwrap_or(0))),
            format!("The board says {} is the most it takes, and that is what is in it: it can probably not grow.", gb(s.most.unwrap_or(0))),
        ));
        return;
    }
    if s.fixed {
        check.push(say("الذاكرة ملحومة في اللوحة: اتأكد إن فيه مكان إضافي قبل ما تشتري.", "The memory is soldered to the board: make sure there is another place before you buy."));
    }
    if s.free > 0 {
        check.push(say(format!("فيه {} مكان فاضي من {}.", s.free, s.all), format!("{} of {} memory places are free.", s.free, s.all)));
    } else if !s.fixed {
        check.push(say(format!("كل الأماكن مليانة ({}): هتبدّل قطعة بقطعة أكبر.", s.all), format!("All {} places are in use: you would replace a module with a bigger one.", s.all)));
    }
    if let Some(k) = s.kind {
        check.push(say(format!("النوع المطلوب {k}."), format!("The kind you need is {k}.")));
    }
    if let Some(m) = s.most {
        check.push(say(format!("أقصى ذاكرة حسب اللوحة {}. اتأكد من دليل الجهاز.", gb(m)), format!("The most this board says it takes is {}. Confirm it in the manual.", gb(m))));
    }
}
fn board_or_laptop(pc: &Parts, check: &mut Vec<String>) {
    if pc.laptop == Some(true) {
        check.push(say("في اللابتوب القطعة دي غالبًا مش بتتغير.", "In a laptop this part usually cannot be replaced."));
    }
}

impl Part {
    pub fn name(self) -> String {
        match self {
            Part::Memory => say("الذاكرة (RAM)", "memory (RAM)"),
            Part::Ssd => say("هارد SSD", "an SSD"),
            Part::Graphics => say("كارت الشاشة", "the graphics card"),
            Part::Processor => say("المعالج", "the processor"),
        }
    }
}
impl Advice {
    pub fn title(&self) -> String {
        match &self.answer {
            Answer::NotYet { .. } => say("لسه محتاجين قياسات أكتر", "We need more readings"),
            Answer::Part(p) => say(format!("أكتر قطعة هتفرق: {}", p.name()), format!("The part that would help most: {}", p.name())),
            Answer::Software(Cause::Program(p)) => say(format!("السبب برنامج، مش قطعة: «{}»", visible(p)), format!("It is a program, not a part: “{}”", visible(p))),
            Answer::Software(Cause::Space) => say("فضّي مساحة الأول", "Free some space first"),
            Answer::Software(Cause::Held) => say("المعالج مش واخد راحته", "The processor is being held back"),
            Answer::Software(Cause::DriveWork) => say("الهارد عليه شغل كتير", "The drive has too much to do"),
            Answer::Software(Cause::Startup) => say("خفف برامج بدء التشغيل", "Fewer programs at startup"),
            Answer::Nothing => say("مش محتاج تغيّر أي قطعة", "No part needs replacing"),
        }
    }
    /// The line under the title.
    pub fn line(&self) -> String {
        match &self.answer {
            Answer::NotYet { have, need } => say(
                format!("سيب قمرة شغالة يوم وإنت بتستخدم الجهاز عادي. عندنا {} دقيقة من {need}.", have.min(need)),
                format!("Keep Qomra running for a day while you use the PC as usual. We have {} of {need} minutes.", have.min(need)),
            ),
            _ => match self.sure {
                Sure::Very => say("متأكدين كويس من القياسات.", "The readings are clear."),
                Sure::Fairly => say("ده الأرجح من القياسات، مش أكيد.", "This is likely from the readings, not certain."),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const EASY: Sample = Sample {
        minute: 0,
        cpu: 12,
        memory: 50,
        commit: 40,
        paged: Some(2),
        disk: Some(3),
        latency: Some(5),
        queue: Some(0),
        speed: Some(110),
        graphics: Some(4),
        graphics_memory: Some(20),
        busiest: None,
        biggest: None,
    };
    /// Two days of samples, one every four minutes; `n` of each hundred are changed.
    fn days(n: usize, change: impl Fn(&mut Sample)) -> Vec<Sample> {
        (0..700)
            .map(|i| {
                let mut s = Sample { minute: 1000 + i as u32 * 4, ..EASY };
                if i % 100 < n {
                    change(&mut s);
                }
                s
            })
            .collect()
    }
    fn pc() -> Parts {
        Parts { memory: 8 << 30, drive: Drive::Ssd, drive_free: Some(40), graphics_memory: Some(4 << 30), startup: 3, ..Parts::default() }
    }
    fn tight(s: &mut Sample) {
        (s.memory, s.commit, s.paged) = (95, 88, Some(900));
    }
    fn slow_disk(s: &mut Sample) {
        (s.disk, s.latency, s.queue) = (Some(97), Some(400), Some(35));
    }

    #[test]
    fn too_little_is_said() {
        let a = advise(&days(100, tight)[..100], &pc());
        assert_eq!(a.answer, Answer::NotYet { have: 100, need: 240 });
        assert!(a.reasons.is_empty());
        // many samples in one afternoon are not a day either
        let dense: Vec<Sample> = (0..300).map(|i| Sample { minute: i, ..EASY }).collect();
        assert!(matches!(advise(&dense, &pc()).answer, Answer::NotYet { .. }));
        assert!(matches!(advise(&[], &pc()).answer, Answer::NotYet { have: 0, .. }));
    }
    #[test]
    fn memory() {
        let a = advise(&days(40, tight), &Parts { slots: Some(Slots { all: 2, free: 1, kind: Some("DDR4"), installed: 8 << 30, most: Some(32 << 30), fixed: false }), ..pc() });
        assert_eq!((&a.answer, a.sure), (&Answer::Part(Part::Memory), Sure::Very));
        assert!(a.check.iter().any(|c| c.contains("DDR4")) && a.check.iter().any(|c| c.contains("32 GB")));
        assert!(a.reasons[0].contains("40%"), "{:?}", a.reasons);
        // now and then is less sure; hardly ever is nothing
        assert_eq!(advise(&days(15, tight), &pc()).sure, Sure::Fairly);
        assert_eq!(advise(&days(5, tight), &pc()).answer, Answer::Nothing);
    }
    #[test]
    fn full_memory_without_paging_is_no_shortage() {
        assert_eq!(advise(&days(90, |s| s.memory = 95), &pc()).answer, Answer::Nothing);
    }
    #[test]
    fn a_disk_that_pages_is_not_the_cause() {
        let both = |s: &mut Sample| {
            tight(s);
            slow_disk(s);
        };
        let a = advise(&days(30, both), &Parts { drive: Drive::Hard, ..pc() });
        assert_eq!(a.answer, Answer::Part(Part::Memory));
        assert_eq!(a.reasons.len(), 2);
    }
    #[test]
    fn a_hard_disk() {
        let a = advise(&days(30, slow_disk), &Parts { drive: Drive::Hard, ..pc() });
        assert_eq!((a.answer, a.sure), (Answer::Part(Part::Ssd), Sure::Very));
        assert_eq!(advise(&days(7, slow_disk), &Parts { drive: Drive::Hard, ..pc() }).answer, Answer::Part(Part::Ssd));
    }
    #[test]
    fn a_new_ssd_is_not_the_answer_for_an_ssd() {
        assert_eq!(advise(&days(30, slow_disk), &pc()).answer, Answer::Software(Cause::DriveWork));
        assert_eq!(advise(&days(30, slow_disk), &Parts { drive_free: Some(4), ..pc() }).answer, Answer::Software(Cause::Space));
        assert_eq!(advise(&days(30, slow_disk), &Parts { drive: Drive::Unknown, ..pc() }).sure, Sure::Fairly);
    }
    #[test]
    fn the_processor() {
        let a = advise(&days(30, |s| s.cpu = 97), &Parts { laptop: Some(true), ..pc() });
        assert_eq!(a.answer, Answer::Part(Part::Processor));
        assert_eq!(a.check.len(), 2);
    }
    #[test]
    fn a_processor_that_is_held_back() {
        let a = advise(&days(30, |s| (s.cpu, s.speed) = (97, Some(55))), &pc());
        assert_eq!(a.answer, Answer::Software(Cause::Held));
    }
    #[test]
    fn one_heavy_program_is_not_a_part() {
        let a = advise(&days(30, |s| (s.cpu, s.busiest) = (97, Some(("miner.exe".into(), 80)))), &pc());
        assert_eq!(a.answer, Answer::Software(Cause::Program("miner.exe".into())));
        let a = advise(
            &days(30, |s| {
                tight(s);
                s.biggest = Some(("leak.exe".into(), 60));
            }),
            &pc(),
        );
        assert_eq!(a.answer, Answer::Software(Cause::Program("leak.exe".into())));
        // many programs in turn are the PC's real work
        let mut turns = days(30, |s| s.cpu = 97);
        for (i, s) in turns.iter_mut().enumerate() {
            s.busiest = Some((format!("{}.exe", i % 5), 80));
        }
        assert_eq!(advise(&turns, &pc()).answer, Answer::Part(Part::Processor));
    }
    #[test]
    fn graphics() {
        let a = advise(&days(30, |s| s.graphics = Some(99)), &Parts { graphics_memory: Some(128 << 20), ..pc() });
        assert_eq!((a.answer, a.reasons.len()), (Answer::Part(Part::Graphics), 2));
        // a card whose memory is full while it does little: a program only keeps it
        assert_eq!(advise(&days(30, |s| s.graphics_memory = Some(99)), &pc()).answer, Answer::Nothing);
    }
    #[test]
    fn nothing_and_the_small_causes() {
        let a = advise(&days(0, |_| {}), &pc());
        assert_eq!((a.answer, a.sure), (Answer::Nothing, Sure::Very));
        assert_eq!(advise(&days(0, |_| {}), &Parts { drive_free: Some(3), ..pc() }).answer, Answer::Software(Cause::Space));
        assert_eq!(advise(&days(0, |_| {}), &Parts { startup: 12, ..pc() }).answer, Answer::Software(Cause::Startup));
    }
    #[test]
    fn two_as_bad_as_each_other_are_both_told() {
        let mut all = days(30, |s| s.cpu = 97);
        for s in all.iter_mut().skip(400).take(210) {
            tight(s);
        }
        let a = advise(&all, &pc());
        assert_eq!(a.sure, Sure::Fairly);
        assert_eq!(a.reasons.len(), 2);
    }
    #[test]
    fn no_text_promises_a_speed() {
        for a in [advise(&days(40, tight), &pc()), advise(&days(30, slow_disk), &Parts { drive: Drive::Hard, ..pc() })] {
            let all = format!("{} {} {:?} {:?}", a.title(), a.line(), a.reasons, a.check);
            assert!(!all.contains("faster") && !all.contains("أسرع"), "{all}");
        }
    }

    fn table(parts: &[&[u8]]) -> Vec<u8> {
        let mut t = vec![0; 8];
        for p in parts {
            t.extend(*p);
            t.extend([0, 0]);
        }
        t.extend([127, 4, 0, 0, 0, 0]);
        t
    }
    fn stick(mb: u16, form: u8, kind: u8) -> Vec<u8> {
        let mut f = vec![0u8; 34];
        (f[0], f[1], f[14], f[18]) = (17, 34, form, kind);
        f[12..14].copy_from_slice(&mb.to_le_bytes());
        f
    }
    #[test]
    fn the_board_tells_its_memory_places() {
        let mut array = vec![0u8; 23];
        (array[0], array[1], array[5]) = (16, 23, 3);
        array[7..11].copy_from_slice(&(32u32 << 20).to_le_bytes());
        let mut case = vec![0u8; 9];
        (case[0], case[1], case[5]) = (3, 9, 10);
        let (s, laptop) = board(&table(&[&case, &array, &stick(8192, 13, 0x1a), &stick(0, 13, 2)]));
        assert_eq!(s, Some(Slots { all: 2, free: 1, kind: Some("DDR4"), installed: 8 << 30, most: Some(32 << 30), fixed: false }));
        assert_eq!(laptop, Some(true));
        // a big module has its size in another place
        let mut big = stick(0x7fff, 9, 0x22);
        big[28..32].copy_from_slice(&(48u32 << 10).to_le_bytes());
        assert_eq!(board(&table(&[&big])).0.map(|s| (s.installed, s.kind)), Some((48 << 30, Some("DDR5"))));
        assert!(board(&table(&[&stick(8192, 0x0b, 0x23)])).0.unwrap().fixed);
    }
    #[test]
    fn a_broken_table_is_no_harm() {
        assert_eq!(board(&[]), (None, None));
        assert_eq!(board(&[0; 9]), (None, None));
        assert_eq!(board(&[0, 0, 0, 0, 0, 0, 0, 0, 17, 200, 0, 0, 1]), (None, None));
        let mut t = table(&[&stick(8192, 13, 0x1a)]);
        t.truncate(30);
        assert_eq!(board(&t).0, None);
    }

    #[test]
    fn samples_are_small_kept_a_week_and_deleted() {
        let dir = std::env::temp_dir().join(format!("qamra-samples-{}", std::process::id()));
        let s = Samples { file: dir.join("readings.jsonl") };
        let mut count = 0;
        let one = Sample { busiest: Some(("program.exe".into(), 60)), ..EASY };
        for i in 0..5 {
            s.add(&Sample { minute: i, ..one.clone() }, &mut count).unwrap();
        }
        assert_eq!((s.read().len(), count), (5, 5));
        assert_eq!(s.read()[3], Sample { minute: 3, ..one.clone() });
        assert!(std::fs::metadata(&s.file).unwrap().len() < 5 * 130);
        // a line that was cut off
        std::fs::OpenOptions::new().append(true).open(&s.file).unwrap().write_all(b"{\"t\":9").unwrap();
        assert_eq!(s.read().len(), 5);
        // when there are too many, the old ones go
        count = KEPT * 2;
        s.add(&Sample { minute: KEPT as u32 + 2, ..one }, &mut count).unwrap();
        assert_eq!(s.read().iter().map(|s| s.minute).collect::<Vec<_>>(), [3, 4, KEPT as u32 + 2]);
        s.delete().unwrap();
        s.delete().unwrap();
        assert!(s.read().is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }
}
