//! The PC check (SC-82): five readings on this PC and what they mean. It needs no assistant and sends nothing.

use gpui_kit::assets::IconName as L;
use gpui_kit::component::Icon;
use qamra_assistant::health::{self, Next, Weight};
use qamra_assistant::plan::Wish;
use qamra_assistant::upgrade::{self, Answer};
use qamra_assistant::watch;

use super::super::cleaning::parts::{badge, card, head, page, row, words};
use super::chat::middle;
use super::*;
use crate::qamra::text::para;
use rf_core::history::Location;

fn icon_of(part: Part) -> L {
    match part {
        Part::Processor => L::Cpu,
        Part::Memory => L::MemoryStick,
        Part::Startup => L::Power,
        Part::Space => L::HardDrive,
        Part::Temporary => L::Eraser,
    }
}

impl AssistantView {
    pub(super) fn start_check(&mut self, cx: &mut Context<Self>) {
        self.go(Over::Nothing, cx);
        if self.checking.is_some() {
            return;
        }
        self.checking = Some(Part::Processor);
        self.found = None;
        self.stop_check = Arc::default();
        let (desk, stop, tx) = (self.desk.clone(), self.stop_check.clone(), self.tx.clone());
        std::thread::spawn(move || {
            let mut out = Vec::new();
            let step = |p: Part| {
                let _ = tx.unbounded_send(Msg::Checking(p));
                !stop.load(Ordering::Relaxed)
            };
            // what cannot be read is left out: it is not called fine
            if step(Part::Processor)
                && let Ok(busy) = desk.reader.busy(&stop)
            {
                out.push(health::processor(&busy));
                if step(Part::Memory) {
                    out.extend(health::memory(&busy));
                }
            }
            if step(Part::Startup) {
                out.push(health::startup(&desk.ops.startup()));
            }
            if step(Part::Space) {
                out.extend(health::space(&desk.reader.disks()));
            }
            if step(Part::Temporary) {
                let t = desk.ops.temp_items();
                out.push(health::temporary(t.len(), t.iter().map(|i| i.2).sum()));
            }
            if !stop.load(Ordering::Relaxed) {
                let _ = tx.unbounded_send(Msg::Checked(health::sorted(out)));
            }
        });
        cx.notify();
    }

    /// Reads the browsers now and every few seconds, for as long as the check is in front.
    pub(super) fn watch_browsers(&mut self, cx: &mut Context<Self>) {
        self._watch_browsers = Some(cx.spawn(async move |this, cx| {
            loop {
                let now = cx.background_spawn(async { win::browsers() }).await;
                let ok = this.update(cx, |v, cx| {
                    if v.browsers.as_ref() != Some(&now) {
                        v.browsers = Some(now);
                        cx.notify();
                    }
                });
                if ok.is_err() {
                    return;
                }
                cx.background_executor().timer(std::time::Duration::from_secs(4)).await;
            }
        }));
    }

    fn browsers_card(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let mut col = v_flex().w_full().gap_3().child(head(
            tr("المتصفح واخد قد إيه من الرام؟", "How much memory does your browser use?"),
            tr("القراءة بتتجدد لوحدها. قمرة بتشوف الذاكرة بس، ومش بتشوف التابات ولا المواقع.", "It updates by itself. Qomra sees the memory only, not your tabs or sites."),
            p,
        ));
        let Some(all) = &self.browsers else {
            return col.child(card(p).child(div().text_sm().text_color(p.text_secondary).child(para(tr("بنقرا الذاكرة…", "Reading the memory…")))));
        };
        if all.is_empty() {
            return col.child(card(p).child(Icon::new(L::Globe).size(px(20.)).text_color(p.text_secondary)).child(words(
                tr("مفيش متصفح مفتوح", "No browser is open"),
                tr("افتح المتصفح بتاعك وهيظهر هنا.", "Open your browser and it will show here."),
                p,
            )));
        }
        for b in all {
            let mut text = v_flex()
                .flex_1()
                .min_w_0()
                .gap_2()
                .child(h_flex().w_full().gap_3().items_center().child(words(b.title(), b.proof(), p)).child(div().flex_shrink_0().child(badge(
                    if b.large() { tr("استهلاك كبير", "High use") } else { tr("عادي", "Normal") },
                    b.large(),
                    p,
                ))))
                .child(div().w_full().h(px(6.)).rounded_full().bg(p.divider).child(div().h_full().rounded_full().bg(p.accent).w(relative(b.percent.max(1) as f32 / 100.))));
            if let Some(a) = b.advice() {
                text = text.child(div().w_full().text_sm().text_color(p.text_secondary).child(para(a)));
                if let Some(page) = b.page {
                    let done = self.copied == Some(page);
                    text = text.child(row().child(button(page, if done { tr("اتنسخ", "Copied") } else { tr("انسخ عنوان الإعداد", "Copy the setting's address") }, Look::Plain, true, p).on_click(cx.listener(
                        move |v, _, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(page.into()));
                            v.copied = Some(page);
                            cx.notify();
                        },
                    ))));
                }
            }
            col = col.child(card(p).items_start().child(Icon::new(L::Globe).size(px(20.)).text_color(p.text_secondary)).child(text));
        }
        col
    }

    /// The advice about the PC's parts, from what was measured so far.
    pub(super) fn read_advice(&mut self, cx: &mut Context<Self>) {
        if !self.set.watch {
            self.advice = None;
            return;
        }
        let (samples, desk) = (self.store.samples(), self.desk.clone());
        cx.spawn(async move |this, cx| {
            let a = cx.background_spawn(async move { watch::advice(&samples, desk.ops.startup().iter().filter(|s| s.enabled).count()) }).await;
            let _ = this.update(cx, |v, cx| {
                v.advice = Some(a).filter(|_| v.set.watch);
                cx.notify();
            });
        })
        .detach();
    }

    fn advice_card(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let me = cx.entity().downgrade();
        let on = self.set.watch;
        let list = |title: &'static str, lines: &[String]| {
            v_flex()
                .w_full()
                .gap_1()
                .child(div().text_sm().font_weight(FontWeight::MEDIUM).child(para(title)))
                .children(lines.iter().map(|l| h_flex().w_full().gap_2().items_start().text_sm().text_color(p.text_secondary).child("•").child(div().flex_1().min_w_0().child(para(l.clone())))))
        };
        let mut col = v_flex()
            .w_full()
            .gap_3()
            .child(head(
                tr("أنهي قطعة تفرق مع جهازك؟", "Which part would help your PC?"),
                tr("قمرة بتقيس الضغط على جهازك وإنت شغال، وتقولك لو تغيير قطعة هيفرق ولا السبب برنامج. كله على جهازك ومن غير مساعد.", "Qomra measures the load while you work, and says whether a new part would help or a program is the cause. All on your PC, without an assistant."),
                p,
            ));
        if let Some(a) = self.advice.as_ref().filter(|_| on) {
            col = col
                .child(card(p).child(Icon::new(match &a.answer {
                    Answer::NotYet { .. } => L::Clock,
                    Answer::Part(upgrade::Part::Memory) => L::MemoryStick,
                    Answer::Part(upgrade::Part::Ssd) => L::HardDrive,
                    Answer::Part(upgrade::Part::Graphics) => L::Monitor,
                    Answer::Part(upgrade::Part::Processor) => L::Cpu,
                    Answer::Software(_) => L::AppWindow,
                    Answer::Nothing => L::CircleCheck,
                }).size(px(20.)).text_color(p.accent)).child(words(a.title(), a.line(), p)))
                .when(!a.reasons.is_empty(), |d| d.child(list(tr("اللي اتقاس", "What was measured"), &a.reasons)))
                .when(!a.check.is_empty(), |d| d.child(list(tr("شوف الأول", "Check first"), &a.check)));
        }
        col.child(
            card(p)
                .child(words(
                    tr("قياس الجهاز وهو شغال", "Measure this PC while it runs"),
                    tr("قراءة كل دقيقة، بتتحفظ على جهازك أسبوع وبعدها بتتمسح. لو قفلتها بنمسح القياسات.", "One reading a minute, kept on your PC for a week. Turning it off deletes the readings."),
                    p,
                ))
                .child(crate::settings_view::switch("as-watch", p, on, move |_, cx| {
                    let _ = me.update(cx, |v, cx| {
                        v.set.watch ^= true;
                        v.save();
                        READINGS.store(v.set.watch, Ordering::Relaxed);
                        if !v.set.watch {
                            let samples = v.store.samples();
                            cx.background_spawn(async move {
                                if let Err(e) = samples.delete() {
                                    log::warn!("assistant: the readings were not deleted: {}", e.kind());
                                }
                            })
                            .detach();
                        }
                        v.read_advice(cx);
                        cx.notify();
                    });
                })),
        )
    }

    pub(super) fn check_tab(&self, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        if let Some(at) = self.checking {
            let n = Part::ALL.iter().position(|x| *x == at).unwrap_or(0) + 1;
            return page(
                "as-checking",
                p,
                v_flex()
                    .child(head(tr("بنفحص الجهاز", "Checking your PC"), qamra_assistant::say(format!("خطوة {n} من 5: {}", at.name()), format!("Step {n} of 5: {}", at.name())), p))
                    .child(div().w_full().h(px(6.)).rounded_full().bg(p.divider).child(div().h_full().rounded_full().bg(p.accent).w(relative(n as f32 / 5.))))
                    .child(div().text_sm().text_color(p.text_secondary).child(para(tr("بنقرا بس، ومش بنغيّر أي حاجة.", "We only read. We change nothing."))))
                    .child(row().child(button("as-cstop", tr("وقّف الفحص", "Stop checking"), Look::Plain, true, p).on_click(cx.listener(|v, _, _, cx| {
                        v.stop_check.store(true, Ordering::Relaxed);
                        v.checking = None;
                        cx.notify();
                    })))),
            )
            .into_any_element();
        }
        let Some(found) = &self.found else {
            return page(
                "as-check-new",
                p,
                v_flex().child(
                    middle(
                        L::Activity,
                        tr("افحص الجهاز", "Check my PC"),
                        tr("قمرة تقرا الأرقام وتوريك السبب، وكله على جهازك", "Qomra reads the numbers and shows the cause, all on your PC"),
                        p,
                    )
                    .child(button("as-cstart", tr("افحص الجهاز", "Check my PC"), Look::Primary, true, p).on_click(cx.listener(|v, _, _, cx| v.start_check(cx)))),
                )
                .child(self.browsers_card(p, cx))
                .child(self.advice_card(p, cx)),
            )
            .into_any_element();
        };
        let bad = found.iter().filter(|f| f.weight != Weight::Fine).count();
        let (a, b): (String, &'static str) = match bad {
            0 => (tr("جهازك كويس", "Your PC is fine").into(), tr("مفيش مشكلة واضحة في المعالج أو الذاكرة أو المساحة.", "No clear problem in the CPU, memory or space.")),
            n => (
                match n {
                    1 => tr("لقينا حاجة تستاهل", "One thing worth fixing").into(),
                    2 => tr("لقينا حاجتين يستاهلوا", "2 things worth fixing").into(),
                    n => qamra_assistant::say(format!("لقينا {n} حاجات تستاهل"), format!("{n} things worth fixing")),
                },
                tr("الأهم فوق، وكل نتيجة معاها الدليل بتاعها.", "The most important is first, and each comes with its evidence."),
            ),
        };
        let mut col = v_flex().child(head(a, b, p));
        for (i, f) in found.iter().enumerate() {
            let label = match &f.next {
                Next::None => None,
                Next::Tasks | Next::Drive(_) => Some(tr("شوفه", "See it")),
                Next::Startup(_) => Some(tr("راجعهم", "Review them")),
                Next::Temp => Some(tr("راجعها", "Review it")),
            };
            let next = f.next.clone();
            col = col.child(
                card(p)
                    .child(Icon::new(icon_of(f.part)).size(px(20.)).text_color(p.text_secondary))
                    .child(words(f.title.clone(), f.proof.clone(), p))
                    .child(
                        div()
                            .flex_shrink_0()
                            .child(badge(
                                match f.weight {
                                    Weight::Slows => tr("بيبطّأ", "Slows your PC"),
                                    Weight::SlowsStartup => tr("بيبطّأ الفتح", "Slows startup"),
                                    Weight::SpaceOnly => tr("مساحة بس", "Space only"),
                                    Weight::Fine => tr("سليم", "Healthy"),
                                },
                                f.weight == Weight::Slows,
                                p,
                            )),
                    )
                    .when_some(label, |d, l| {
                        d.child(button(("as-next", i), l, Look::Plain, true, p).on_click(cx.listener(move |v, _, _, cx| match &next {
                            Next::None => {}
                            Next::Tasks => crate::qamra_tasks::open(),
                            Next::Drive(d) => v.open_page(Location::DiskUsage(d.into()), cx),
                            Next::Startup(names) => v.own_plan(names.iter().map(|n| Wish::StartupOff { name: n.clone() }).collect(), false, cx),
                            Next::Temp => v.own_plan(vec![Wish::CleanTemp], true, cx),
                        })))
                    }),
            );
        }
        col = col.child(
            row()
                .child(button("as-cagain", tr("افحص تاني", "Check again"), Look::Primary, true, p).on_click(cx.listener(|v, _, _, cx| v.start_check(cx))))
                .when(bad == 0, |d| d.child(button("as-perf", tr("شوف الأداء", "See performance"), Look::Plain, true, p).on_click(|_, _, _| crate::qamra_tasks::open()))),
        );
        page("as-found", p, col.child(self.browsers_card(p, cx)).child(self.advice_card(p, cx))).into_any_element()
    }
}
