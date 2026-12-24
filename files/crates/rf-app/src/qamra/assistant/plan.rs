//! The plan (SC-81) and the log (SC-83). What is drawn is what is approved: the click carries the very steps of the drawing.

use gpui_kit::assets::IconName as L;
use gpui_kit::component::Icon;
use qamra_assistant::exec;
use qamra_assistant::journal::Outcome;
use qamra_assistant::plan::{Action, Approval, Plan, State, Status, Wish, resolve};

use super::super::cleaning::parts::{badge, card, check, head, page, row, words};
use super::chat::middle;
use super::*;
use crate::theme;
use crate::qamra::text::{own, para};

fn steps(n: usize) -> String {
    match n {
        1 => tr("وافق على خطوة واحدة", "Approve 1 step").into(),
        2 => tr("وافق على خطوتين", "Approve 2 steps").into(),
        n => qamra_assistant::say(if n <= 10 { format!("وافق على {n} خطوات") } else { format!("وافق على {n} خطوة") }, format!("Approve {n} steps")),
    }
}

impl AssistantView {
    /// A plan of Qomra's own, from the PC check: same page, same rules, no assistant. The steps come unticked when Qomra cannot know
    /// which of them the user wants.
    pub(super) fn own_plan(&mut self, wishes: Vec<Wish>, ticked: bool, cx: &mut Context<Self>) {
        if self.running || self.busy() {
            self.note = Some(tr("استنى لحد ما اللي شغال يخلص.", "Wait until the running work is finished.").into());
            cx.notify();
            return;
        }
        let desk = self.desk.clone();
        cx.spawn(async move |this, cx| {
            let plan = cx
                .background_spawn(async move {
                    let rules = lock(&desk.rules).clone();
                    let mut plan = Plan::default();
                    for w in wishes {
                        match resolve(&w, &rules, desk.ops.as_ref()) {
                            Ok(a) => {
                                if let Ok(id) = plan.add(a, "") {
                                    plan.tick(id, ticked);
                                }
                            }
                            Err(why) => plan.refuse(&match w {
                                Wish::StartupOff { name } => name,
                                _ => tr("الملفات المؤقتة", "Temporary files").into(),
                            }, why),
                        }
                    }
                    plan
                })
                .await;
            let _ = this.update(cx, |v, cx| {
                *lock(&v.desk.plan) = plan;
                v.go(Over::Plan, cx);
            });
        })
        .detach();
    }

    fn carry_out(&mut self, yes: Approval, cx: &mut Context<Self>) {
        self.running = true;
        self.stop_steps = Arc::default();
        let (desk, journal, stop, tx) = (self.desk.clone(), self.journal.clone(), self.stop_steps.clone(), self.tx.clone());
        // a thread of its own: a long move must not hold the pool's workers
        std::thread::spawn(move || {
            let rules = lock(&desk.rules).clone();
            exec::run(&yes, &rules, desk.ops.as_ref(), &journal, &stop, &mut |id, s| {
                lock(&desk.plan).set(id, s);
                let _ = tx.unbounded_send(Msg::Step);
            });
            let _ = tx.unbounded_send(Msg::PlanOver);
        });
        cx.notify();
    }

    fn approve(&mut self, shown: &[(u32, Action)], cx: &mut Context<Self>) {
        if self.running {
            return;
        }
        let yes = lock(&self.desk.plan).approve(shown);
        if let Ok(yes) = yes {
            self.carry_out(yes, cx);
        }
        cx.notify();
    }

    pub(super) fn plan_page(&mut self, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let plan = {
            let mut plan = lock(&self.desk.plan);
            // from here on a step that comes is a change to something the user has seen
            plan.seen = true;
            plan.clone()
        };
        let back = h_flex()
            .id("as-pback")
            .gap_1()
            .items_center()
            .min_h(px(32.))
            .cursor_pointer()
            .tab_index(0)
            .text_sm()
            .text_color(p.accent)
            .child(Icon::new(if layout_rtl() { L::ChevronRight } else { L::ChevronLeft }).size(px(16.)))
            .child(para(match self.tab {
                Tab::Check => tr("ارجع للفحص", "Back to the check"),
                Tab::Log => tr("ارجع للسجل", "Back to the log"),
                Tab::Chat => tr("ارجع للمحادثة", "Back to chat"),
            }))
            .on_click(cx.listener(|v, _, _, cx| v.go(Over::Nothing, cx)));
        let open = matches!(plan.state, State::Waiting | State::Changed);
        let total = plan.steps.iter().filter(|s| s.ticked).count();
        let at = plan.steps.iter().filter(|s| s.ticked && !matches!(s.status, Status::Waiting)).count();
        let (a, b): (String, &'static str) = match plan.state {
            _ if self.running => (
                qamra_assistant::say(format!("بننفذ الخطة، خطوة {at} من {total}"), format!("Carrying out the plan, step {at} of {total}")),
                tr("تقدر توقف في أي لحظة. اللي خلص مش هيتراجع لوحده.", "You can stop at any time. Finished steps are not undone by themselves."),
            ),
            State::Changed => (
                tr("الخطة اتغيرت، فموافقتك القديمة اتلغت", "The plan changed, so your old approval was cancelled").into(),
                tr("راجع الجديد ووافق من جديد.", "Review what is new and approve again."),
            ),
            State::Waiting | State::Running if plan.steps.is_empty() => (
                tr("مفيش خطوات تتنفذ", "There are no steps to carry out").into(),
                tr("اللي اتطلب مش مسموح.", "What was asked for is not allowed."),
            ),
            State::Waiting | State::Running => (
                tr("راجع الخطة", "Review the plan").into(),
                tr("شيل العلامة عن أي خطوة مش عايزها. مفيش حاجة هتتنفذ قبل موافقتك.", "Clear the tick on any step you don't want. Nothing runs before you approve."),
            ),
            State::Finished => (tr("الخطة خلصت", "The plan is finished").into(), tr("كل خطوة متسجلة في السجل بنتيجتها.", "Every step is in the log with its result.")),
            State::Rejected => (tr("الخطة اترفضت", "The plan was rejected").into(), tr("مفيش حاجة اتنفذت منها بعد كده.", "Nothing more of it was carried out.")),
        };
        let mut col = v_flex().child(back).child(head(a, b, p));
        for (i, s) in plan.steps.iter().enumerate() {
            let waiting = open && !self.running && s.status == Status::Waiting;
            let id = s.id;
            let place = s.action.place();
            let state: AnyElement = match &s.status {
                Status::Waiting if s.action.can_undo() => badge(tr("بترجع", "Can be undone"), false, p).into_any_element(),
                Status::Waiting => badge(tr("نهائي", "Permanent"), true, p).into_any_element(),
                Status::Running => badge(tr("شغالة", "Running"), false, p).into_any_element(),
                Status::Done(n) => {
                    let n = *n;
                    h_flex()
                        .gap_2()
                        .items_center()
                        .child(badge(tr("خلصت", "Done"), false, p))
                        .when(s.action.can_undo() && !self.running, |d| {
                            d.child(button(("as-pundo", i), tr("تراجع", "Undo"), Look::Link, true, p).on_click(cx.listener(move |v, _, _, cx| v.undo(n, Some(id), cx))))
                        })
                        .into_any_element()
                }
                Status::Failed(..) => badge(tr("ما تمتش", "Not done"), true, p).into_any_element(),
                Status::Skipped => badge(tr("اتسابت", "Left out"), false, p).into_any_element(),
                Status::Undone => badge(tr("اترجع", "Undone"), false, p).into_any_element(),
            };
            let shown = s.action.clone();
            col = col.child(
                h_flex()
                    .id(("as-step", i))
                    .w_full()
                    .gap_3()
                    .px_4()
                    .py_3()
                    .items_start()
                    .rounded(theme::RADIUS_SM)
                    .border_1()
                    .border_color(if s.new { p.accent } else { p.border })
                    .bg(if waiting && s.ticked { p.selection } else { p.card_bg })
                    .when(waiting && !self.one_by_one, |d| {
                        d.cursor_pointer().tab_index(0).child(check(s.ticked, p)).on_click(cx.listener(move |v, _, _, cx| {
                            let mut plan = lock(&v.desk.plan);
                            let on = plan.steps.iter().find(|s| s.id == id).is_some_and(|s| s.ticked);
                            plan.tick(id, !on);
                            drop(plan);
                            cx.notify();
                        }))
                    })
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_1()
                            .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child(para(format!("{}{}. {}", if s.new { tr("جديدة: ", "New: ") } else { "" }, i + 1, s.action.title()))))
                            .when(!place.is_empty(), |d| d.children(place.lines().map(|l| div().text_xs().text_color(p.text_secondary).child(own(crate::rtl::display_text(l))))))
                            .child(div().text_xs().text_color(p.text_secondary).child(para(s.action.note())))
                            .when(!s.reason.is_empty(), |d| {
                                d.child(div().text_xs().text_color(p.text_secondary).child(para(qamra_assistant::say(format!("المساعد بيقول: {}", s.reason), format!("The assistant says: {}", s.reason)))))
                            })
                            .when_some(if let Status::Failed(_, why) = &s.status { Some(why.clone()) } else { None }, |d, why| d.child(div().text_xs().text_color(p.danger).child(para(why)))),
                    )
                    .child(state)
                    .when(waiting && self.one_by_one, |d| {
                        d.child(button(("as-one", i), tr("وافق", "Approve"), Look::Primary, true, p).on_click(cx.listener(move |v, _, _, cx| {
                            if v.running {
                                return;
                            }
                            let yes = lock(&v.desk.plan).approve_one(id, &shown);
                            if let Ok(yes) = yes {
                                v.carry_out(yes, cx);
                            }
                            cx.notify();
                        })))
                        .child(button(("as-skip", i), tr("سيبها", "Skip"), Look::Plain, true, p).on_click(cx.listener(move |v, _, _, cx| {
                            let mut plan = lock(&v.desk.plan);
                            plan.set(id, Status::Skipped);
                            plan.finish_if_done();
                            drop(plan);
                            cx.notify();
                        })))
                    }),
            );
        }
        for r in &plan.refused {
            col = col.child(
                card(p)
                    .child(Icon::new(L::ShieldAlert).size(px(20.)).text_color(p.danger))
                    .child(words(
                        qamra_assistant::say(format!("قمرة رفضت: {}", r.what), format!("Qomra refused: {}", r.what)),
                        qamra_assistant::say(format!("{} ده ممنوع حتى بموافقتك.", r.why), format!("{} That is blocked even with your approval.", r.why)),
                        p,
                    ))
                    .child(badge(tr("مرفوضة", "Refused"), true, p)),
            );
        }
        if self.running {
            col = col.child(row().child(button("as-halt", tr("وقّف كل حاجة", "Stop everything"), Look::Danger, true, p).on_click(cx.listener(|v, _, _, cx| {
                v.stop_steps.store(true, Ordering::Relaxed);
                v.note = Some(tr("هنوقف بعد الخطوة اللي في إيدنا.", "We stop after the step in hand.").into());
                cx.notify();
            }))));
        } else if open && !plan.steps.is_empty() {
            let shown = plan.shown();
            let n = shown.len();
            let label = if plan.state == State::Changed { tr("وافق على الخطة الجديدة", "Approve the new plan").to_string() } else { steps(n) };
            // steps still come while the assistant writes
            let ready = n > 0 && !self.busy();
            col = col.child(
                row()
                    .when(!self.one_by_one, |d| d.child(button("as-approve", label, Look::Primary, ready, p).when(ready, |d| d.on_click(cx.listener(move |v, _, _, cx| v.approve(&shown, cx))))))
                    .child(button("as-each", if self.one_by_one { tr("كلها مع بعض", "All together") } else { tr("خطوة خطوة", "One at a time") }, Look::Plain, !self.busy(), p).when(!self.busy(), |d| {
                        d.on_click(cx.listener(|v, _, _, cx| {
                            v.one_by_one ^= true;
                            cx.notify();
                        }))
                    }))
                    .child(button("as-reject", tr("ارفض", "Reject"), Look::Link, true, p).on_click(cx.listener(|v, _, _, cx| {
                        lock(&v.desk.plan).reject();
                        v.go(Over::Nothing, cx);
                    }))),
            );
        }
        page("as-plan", p, col).into_any_element()
    }

    /// Takes back one step of the log.
    fn undo(&mut self, entry: u64, step: Option<u32>, cx: &mut Context<Self>) {
        let (journal, desk) = (self.journal.clone(), self.desk.clone());
        cx.spawn(async move |this, cx| {
            let r = cx.background_spawn(async move { lock(&journal).undo(entry, desk.ops.as_ref()) }).await;
            let _ = this.update(cx, |v, cx| {
                v.note = Some(match r {
                    Ok(()) => {
                        if let Some(id) = step {
                            lock(&v.desk.plan).set(id, Status::Undone);
                        }
                        tr("رجّعناها زي ما كانت.", "It is back as it was.").into()
                    }
                    Err(why) => why,
                });
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn log_tab(&mut self, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        // never waited for: bringing a big folder back holds the log until it is done, and the page is drawn again then
        if let Ok(j) = self.journal.try_lock() {
            self.log = j.entries().take(200).cloned().collect();
        }
        let entries = self.log.clone();
        if entries.is_empty() {
            return page(
                "as-log-empty",
                p,
                v_flex().child(
                    middle(L::Clock, tr("لسه مفيش حاجة اتنفذت", "Nothing has been done yet"), tr("كل خطوة توافق عليها هتتسجل هنا بنتيجتها.", "Every step you approve is logged here with its result."), p).child(
                        button("as-ask", tr("اسأل المساعد", "Ask the assistant"), Look::Primary, true, p).on_click(cx.listener(|v, _, _, cx| {
                            v.tab = Tab::Chat;
                            cx.notify();
                        })),
                    ),
                ),
            )
            .into_any_element();
        }
        let mut col = v_flex().child(head(tr("كل اللي اتنفذ", "Everything that was done"), tr("الأحدث فوق.", "Newest first."), p));
        for (i, e) in entries.into_iter().enumerate() {
            let when = rf_core::format::datetime(e.at as i64);
            let (icon, ink, what) = match &e.outcome {
                Outcome::Done => (L::CircleCheck, p.accent, tr("تمت", "Done").to_string()),
                Outcome::Partly(n, left) => (L::CircleAlert, p.accent, qamra_assistant::say(format!("تم {n}، وفاضل {left}"), format!("{n} done, {left} left"))),
                Outcome::Failed(why) => (L::CircleX, p.danger, why.clone()),
                Outcome::Undone => (L::Undo2, p.text_secondary, tr("اترجعت", "Undone").into()),
                Outcome::Started => (L::CircleAlert, p.danger, tr("مش عارفين خلصت ولا لأ: قمرة قفلت وهي شغالة.", "We do not know if it finished: Qomra closed while it ran.").into()),
            };
            let (id, can) = (e.id, e.can_undo() && !self.running);
            col = col.child(
                card(p)
                    .child(Icon::new(icon).size(px(20.)).text_color(ink))
                    .child(words(e.action.title(), what, p))
                    .child(div().flex_shrink_0().text_xs().text_color(p.text_secondary).child(para(when)))
                    .when(can, |d| d.child(button(("as-undo", i), tr("تراجع", "Undo"), Look::Link, true, p).on_click(cx.listener(move |v, _, _, cx| v.undo(id, None, cx))))),
            );
        }
        page("as-log-page", p, col).into_any_element()
    }
}
