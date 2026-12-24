//! The chat (SC-80): asking, the answer as it comes, stopping it, and what is shown before anything is sent.

use std::sync::atomic::Ordering;

use gpui_kit::assets::IconName as L;
use futures::channel::mpsc::UnboundedReceiver;
use gpui_kit::component::Icon;
use qamra_assistant::plan::{State, Status};
use qamra_assistant::pty::Pane;
use qamra_assistant::store::{Said, Who};
use rf_core::history::Location;
use rf_core::qamra::Page;

use super::super::cleaning::parts::{card, check, head, page, row, sub, title, words};
use super::*;
use crate::folder_view::FolderEvent;
use crate::theme;
use crate::qamra::text::{Para, para};

/// The last messages that are drawn. (All of them are kept.)
const DRAWN: usize = 80;

/// A page in the middle: a round picture, a title, a line and a button.
pub(super) fn middle(icon: L, a: impl Into<Para>, b: impl Into<Para>, p: &Palette) -> Div {
    v_flex()
        .w_full()
        .py_10()
        .gap_3()
        .items_center()
        .text_center()
        .child(div().size(px(72.)).rounded_full().flex().items_center().justify_center().bg(p.selection).child(Icon::new(icon).size(px(28.)).text_color(p.accent)))
        .child(title(a, p))
        .child(sub(b, p).max_w(px(560.)))
}

/// A row that leads somewhere: a picture, a name with a line, and a button.
pub(super) fn offer(id: &'static str, icon: L, name: impl Into<Para>, what: impl Into<Para>, go: &'static str, look: Look, p: &Palette, on: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Div {
    card(p).child(Icon::new(icon).size(px(20.)).text_color(p.text_secondary)).child(words(name, what, p)).child(button(id, go, look, true, p).on_click(on))
}

fn reading_name(tool: &str) -> &'static str {
    match tool {
        "running_programs" => tr("بيقيس المعالج والذاكرة", "Measuring the processor and memory"),
        "startup_programs" => tr("بيشوف برامج بدء التشغيل", "Looking at the startup apps"),
        "drives" => tr("بيشوف المساحة", "Looking at the space"),
        "duplicate_files" => tr("بيدور على الملفات المكررة", "Looking for duplicate files"),
        "largest_files" | "folder_usage" => tr("بيشوف إيه اللي واخد مساحة", "Looking at what takes the space"),
        "list_folder" | "picked_folders" => tr("بيقرا أسامي الملفات", "Reading file names"),
        _ => tr("بيراجع بيانات الجهاز", "Reading your PC details"),
    }
}

impl AssistantView {
    pub(super) fn send_typed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.input.read(cx).value().trim().to_string();
        if text.is_empty() || self.busy() {
            return;
        }
        self.input.update(cx, |i, cx| i.set_value("", window, cx));
        self.send(text, cx);
    }

    /// Shows what will be sent first, unless the user has seen it in this chat and turned that off.
    pub(super) fn send(&mut self, text: String, cx: &mut Context<Self>) {
        if self.busy() || self.set.linked.is_none() {
            return;
        }
        self.trouble = None;
        if self.set.always_preview || self.chat.said.is_empty() {
            self.go(Over::Preview(text), cx);
        } else {
            self.dispatch(text, cx);
        }
    }

    pub(super) fn dispatch(&mut self, text: String, cx: &mut Context<Self>) {
        let Some((provider, _)) = self.set.linked else { return };
        self.go(Over::Nothing, cx);
        self.tab = Tab::Chat;
        self.trouble = None;
        self.reading = None;
        self.answer = Some(String::new());
        self.kept = Some(text.clone());
        // (asked again after a failure: it stands there already)
        if self.chat.said.last().is_none_or(|s| s.who != Who::User || s.text != text) {
            self.chat.said.push(Said { who: Who::User, text: text.clone() });
        }
        self.chat.provider = Some(provider);
        self.keep_chat(cx);
        self.bottom.scroll_to_bottom();
        self.desk.stop.store(false, Ordering::Relaxed);
        let conversation = self.chat.conversation.clone();
        self.with_link(
            move |l| {
                l.ask(&text, conversation)?;
                Ok(())
            },
            |v, r, cx| {
                if let Err(t) = r {
                    v.failed(t, cx);
                }
            },
            cx,
        );
    }

    fn failed(&mut self, t: Trouble, cx: &mut Context<Self>) {
        self.finish_answer(cx);
        if matches!(t, Trouble::Forbidden(_)) {
            log::warn!("assistant: the client used a tool of its own and was ended");
        }
        self.trouble = Some(t);
    }

    fn finish_answer(&mut self, cx: &mut Context<Self>) {
        self.reading = None;
        if let Some(text) = self.answer.take().filter(|t| !t.trim().is_empty()) {
            self.chat.said.push(Said { who: Who::Assistant, text });
        }
        // the number to go on with
        let slot = self.link.clone();
        cx.spawn(async move |this, cx| {
            let id = cx.background_spawn(async move { lock(&slot).as_ref().and_then(Link::conversation) }).await;
            let _ = this.update(cx, |v, cx| {
                if id.is_some() {
                    v.chat.conversation = id;
                }
                v.keep_chat(cx);
            });
        })
        .detach();
    }

    fn keep_chat(&self, cx: &mut Context<Self>) {
        let (store, chat) = (self.store.clone(), self.chat.clone());
        cx.background_spawn(async move {
            if let Err(e) = store.save_chat(&chat) {
                log::warn!("assistant: the chat was not saved: {}", e.kind());
            }
        })
        .detach();
    }

    pub(super) fn hear_client(&mut self, e: Event, cx: &mut Context<Self>) {
        if self.connect_hears(&e, cx) {
            return;
        }
        match e {
            Event::Text(t) => {
                self.reading = None;
                if let Some(a) = &mut self.answer {
                    a.push_str(&t);
                    self.bottom.scroll_to_bottom();
                }
            }
            Event::Done => {
                self.kept = None;
                self.finish_answer(cx);
            }
            Event::Stopped => {
                self.kept = None;
                self.finish_answer(cx);
                self.note = Some(tr("وقفت. مفيش حاجة اتغيرت.", "Stopped. Nothing was changed.").into());
            }
            Event::Trouble(t) => self.failed(t, cx),
            Event::Account(false) if self.busy() => self.failed(Trouble::SignIn, cx),
            Event::Ready | Event::Retrying | Event::Account(_) | Event::SignInPage(_) | Event::SignedIn(_) => {}
        }
    }

    fn stop_answer(&mut self, cx: &mut Context<Self>) {
        // the reading stops at once; the client is asked to
        self.desk.stop.store(true, Ordering::Relaxed);
        let slot = self.link.clone();
        cx.background_spawn(async move {
            if let Some(l) = lock(&slot).as_ref() {
                l.stop();
            }
        })
        .detach();
    }

    pub(super) fn new_chat(&mut self, cx: &mut Context<Self>) {
        self.drop_link(cx);
        self.chat = Default::default();
        (self.answer, self.kept, self.trouble) = (None, None, None);
        self.keep_chat(cx);
        cx.notify();
    }

    pub(super) fn open_page(&self, l: Location, cx: &mut Context<Self>) {
        crate::qamra::window::go(&self.folder, FolderEvent::OpenInNewTab(l), cx);
    }

    // -------------------------------------------------------------------------------------------- drawing

    pub(super) fn chat_tab(&mut self, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let Some((provider, way)) = self.set.linked else { return self.not_linked(p, cx) };
        if !provider.chat_in_qamra(way) {
            return self.claude_screen(p, cx);
        }
        let mut list = v_flex().w_full().max_w(px(860.)).p_6().gap_4();
        if self.chat.said.is_empty() && !self.busy() {
            list = list
                .child(title(tr("تحب نبدأ بإيه؟", "Where should we start?"), p))
                .child(offer("as-slow", L::Gauge, tr("الجهاز بطيء", "My PC is slow"), tr("نشوف السبب بالأرقام", "See the cause in numbers"), tr("افحصه", "Check it"), Look::Plain, p, cx.listener(|v, _, _, cx| {
                    v.send(tr("الجهاز بقى بطيء. إيه السبب بالأرقام؟", "My PC is slow. What is the cause, in numbers?").into(), cx)
                })))
                .child(offer("as-space", L::HardDrive, tr("عايز مساحة", "I need space"), tr("نرتب اللي ممكن يتمسح", "Sort what can be deleted"), tr("ابدأ", "Start"), Look::Plain, p, cx.listener(|v, _, _, cx| {
                    v.send(tr("محتاج مساحة. إيه اللي ممكن يتنقل لسلة المهملات؟", "I need space. What could go to the Recycle Bin?").into(), cx)
                })))
                // (who holds a file is Qomra's own page: it needs no assistant)
                .child(offer("as-locked", L::LockOpen, tr("ملف مش بيتمسح", "A file won't delete"), tr("نعرف مين فاتحه", "Find what has it open"), tr("ابدأ", "Start"), Look::Plain, p, cx.listener(|v, _, _, cx| {
                    v.open_page(Location::Qomra(Page::Unlock), cx)
                })));
        }
        let skip = self.chat.said.len().saturating_sub(DRAWN);
        for s in self.chat.said.iter().skip(skip) {
            list = list.child(bubble(s.who, &s.text, p));
        }
        if let Some(a) = &self.answer {
            if !a.is_empty() {
                list = list.child(bubble(Who::Assistant, a, p));
            }
            list = list.child(
                card(p)
                    .child(Icon::new(L::Sparkles).size(px(20.)).text_color(p.accent))
                    .child(words(self.reading.map_or(tr("شغال", "Working"), reading_name), tr("بيقرا بس، ومش بيغيّر حاجة", "Reading only, changing nothing"), p))
                    .child(button("as-stop", tr("وقّف", "Stop"), Look::Plain, true, p).on_click(cx.listener(|v, _, _, cx| v.stop_answer(cx)))),
            );
        }
        if let Some(offer) = self.plan_offer(p, cx) {
            list = list.child(offer);
        }
        if let Some(t) = self.trouble.clone() {
            list = list.child(self.trouble_card(t, p, cx));
        }
        let can_send = !self.busy() && !self.input.read(cx).value().trim().is_empty();
        v_flex()
            .flex_1()
            .min_h_0()
            .w_full()
            .child(div().id("as-messages").flex_1().min_h_0().w_full().overflow_y_scroll().track_scroll(&self.bottom).child(list))
            .child(
                v_flex()
                    .w_full()
                    .max_w(px(860.))
                    .px_6()
                    .pb_4()
                    .gap_2()
                    .child(div().text_sm().font_weight(FontWeight::MEDIUM).child(para(tr("اطلب من المساعد", "Ask the assistant"))))
                    .child(
                        h_flex()
                            .w_full()
                            .gap_3()
                            .items_center()
                            .child(div().flex_1().min_w_0().child(crate::prompt::text_box(&self.input, false, None, p.border, p)))
                            .child(button("as-send", tr("ابعت", "Send"), Look::Primary, can_send, p).when(can_send, |d| d.on_click(cx.listener(|v, _, window, cx| v.send_typed(window, cx))))),
                    )
                    .child(
                        h_flex()
                            .w_full()
                            .items_center()
                            .justify_between()
                            .child(div().text_xs().text_color(p.text_secondary).child(para(tr("المساعد بيقترح، وإنت اللي بتوافق", "The assistant suggests, and you approve"))))
                            .when(!self.chat.said.is_empty() && !self.busy(), |d| {
                                d.child(button("as-new", tr("محادثة جديدة", "New chat"), Look::Link, true, p).on_click(cx.listener(|v, _, _, cx| v.new_chat(cx))))
                            }),
                    ),
            )
            .into_any_element()
    }

    /// "Review the plan", when there is one that waits.
    pub(super) fn plan_offer(&self, p: &Palette, cx: &mut Context<Self>) -> Option<Div> {
        let plan = lock(&self.desk.plan);
        let waits = matches!(plan.state, State::Waiting | State::Changed) && (plan.steps.iter().any(|s| s.status == Status::Waiting) || (plan.steps.is_empty() && !plan.refused.is_empty()));
        // while the answer still comes, steps still arrive
        if (!waits && !self.running) || self.busy() {
            return None;
        }
        Some(
            row()
                .child(button("as-review", tr("راجع الخطة", "Review the plan"), Look::Primary, true, p).on_click(cx.listener(|v, _, _, cx| v.go(Over::Plan, cx))))
                .when(!self.running, |d| {
                    d.child(button("as-later", tr("مش دلوقتي", "Not now"), Look::Plain, true, p).on_click(cx.listener(|v, _, _, cx| {
                        lock(&v.desk.plan).reject();
                        cx.notify();
                    })))
                }),
        )
    }

    fn trouble_card(&self, t: Trouble, p: &Palette, cx: &mut Context<Self>) -> Div {
        let (a, b) = t.text();
        let again = self.kept.is_some() && !matches!(t, Trouble::SignIn | Trouble::Key | Trouble::Limit | Trouble::OldClient);
        v_flex()
            .w_full()
            .gap_3()
            .child(card(p).child(Icon::new(L::CircleAlert).size(px(20.)).text_color(p.danger)).child(words(a, b, p)))
            .child(
                row()
                    .when(again, |d| {
                        d.child(button("as-again", tr("جرّب تاني", "Try again"), Look::Primary, true, p).on_click(cx.listener(|v, _, _, cx| {
                            if let Some(q) = v.kept.clone() {
                                v.drop_link(cx);
                                v.dispatch(q, cx);
                            }
                        })))
                    })
                    .when(matches!(t, Trouble::SignIn | Trouble::Key | Trouble::OldClient), |d| {
                        d.child(button("as-relink", tr("راجع الربط", "Review the link"), Look::Primary, true, p).on_click(cx.listener(|v, _, _, cx| {
                            if let Some((provider, way)) = v.set.linked {
                                v.start_connect(provider, way, cx);
                            }
                        })))
                    })
                    .child(button("as-nocheck", tr("افحص الجهاز من غير مساعد", "Check without the assistant"), Look::Plain, true, p).on_click(cx.listener(|v, _, _, cx| {
                        v.tab = Tab::Check;
                        v.start_check(cx);
                    }))),
            )
    }

    fn not_linked(&self, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        page(
            "as-unlinked",
            p,
            v_flex()
                .child(head(tr("المساعد اختياري", "The assistant is optional"), tr("كل أدوات قمرة شغالة من غيره. اختار اللي يناسبك.", "Every Qomra tool works without it. Choose what suits you."), p))
                .child(offer("as-own", L::Activity, tr("افحص الجهاز من غير مساعد", "Check my PC without it"), tr("قمرة تقرا الأرقام وتوريك السبب، وكله على جهازك", "Qomra reads the numbers and shows the cause, all on your PC"), tr("افحص الجهاز", "Check my PC"), Look::Primary, p, cx.listener(|v, _, _, cx| {
                    v.tab = Tab::Check;
                    v.start_check(cx);
                })))
                .child(offer("as-link", L::Sparkles, tr("اربط حسابك", "Link your account"), tr("‏ChatGPT أو Claude أو Gemini، بحسابك إنت", "ChatGPT, Claude or Gemini, with your own account"), tr("اربط حسابك", "Link your account"), Look::Plain, p, cx.listener(|v, _, _, cx| v.go(Over::Choose(None), cx)))),
        )
        .into_any_element()
    }

    /// Before Claude Code's own screen opens: what it may read, and the way in.
    fn claude_screen(&self, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let go = !self.opening;
        page(
            "as-claude",
            p,
            v_flex()
                .child(head("Claude", tr("بتشتغل بحسابك إنت، عن طريق Claude Code الرسمي.", "Runs with your own account, through the official Claude Code."), p))
                .child(
                    middle(
                        L::MessageCircle,
                        tr("شاشة Claude Code الأصلية بتفتح هنا جوه قمرة", "The original Claude Code screen opens right here in Qomra"),
                        tr("قمرة مش بتعدّلها ولا بتشوف بيانات دخولك. أي تغيير في الجهاز بيستنى موافقتك في قمرة.", "Qomra does not change it or see your sign-in. Any change to your PC waits for your approval in Qomra."),
                        p,
                    )
                    .child(
                        button("as-open", if go { tr("افتح Claude Code", "Open Claude Code") } else { tr("بيفتح", "Opening") }, Look::Primary, go, p)
                            .when(go, |d| d.on_click(cx.listener(|v, _, window, cx| v.open_screen(window, cx)))),
                    )
                    .children(self.plan_offer(p, cx)),
                )
                .children(self.trouble.clone().map(|t| self.trouble_card(t, p, cx)))
                .child(head(tr("اللي Claude يقدر يقراه من الجهاز", "What Claude may read on this PC"), tr("بيتبعت بس لو احتاجه عشان يرد عليك. محتوى ملفاتك مش بيتبعت.", "It is sent only when Claude needs it to answer. Never your files' content."), p))
                .child(self.allow_rows(p, cx)),
        )
        .into_any_element()
    }

    fn open_screen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let p = Palette::for_window(window);
        (self.trouble, self.opening) = (None, true);
        self.desk.stop.store(false, Ordering::Relaxed);
        let (ring, heard, rung) = terminal::bell();
        let (colours, dark) = (terminal::colours(&p), p.dark);
        self.with_link(
            move |l| l.screen(terminal::FIRST, colours, dark, ring).map_err(|e| Trouble::Other(e.to_string())),
            move |v, r, cx| {
                v.opening = false;
                match r {
                    Ok(pane) => v.show_screen(pane, heard, rung, cx),
                    Err(t) => v.trouble = Some(t),
                }
            },
            cx,
        );
        cx.notify();
    }

    pub(super) fn show_screen(&mut self, pane: Arc<Pane>, heard: UnboundedReceiver<()>, rung: Arc<AtomicBool>, cx: &mut Context<Self>) {
        let arabic = self.set.arabic_as_read;
        let t = cx.new(|cx| terminal::Terminal::new(pane, arabic, heard, rung, cx));
        self._screen = Some(cx.subscribe(&t, |v, _, _: &terminal::Said, cx| {
            if matches!(v.over, Over::Connect(_)) {
                v.close_screen();
                v.signed(cx);
            }
            cx.notify();
        }));
        self.terminal = Some(t);
        cx.notify();
    }

    pub(super) fn close_screen(&mut self) {
        (self.terminal, self._screen, self.opening) = (None, None, false);
    }

    /// The client's screen and Qomra's own column, side by side, or one above the other in a narrow window.
    pub(super) fn beside(&self, side: AnyElement, p: &Palette, window: &Window, _: &mut Context<Self>) -> AnyElement {
        // (the assistant's window opens 1040 wide: about 85 letters stay for the client's screen)
        let width = window.viewport_size().width;
        let wide = width >= px(920.);
        let own = |d: Div| d.child(div().size_full().children(self.terminal.clone()));
        let side = div().child(side);
        let line = div().flex_shrink_0().bg(p.divider);
        if wide {
            h_flex()
                .flex_1()
                .min_h_0()
                .w_full()
                .items_start()
                .child(own(div().flex_1().min_w_0().h_full().p_3()))
                .child(line.w(px(1.)).h_full())
                .child(side.flex_shrink_0().w(px(if width >= px(1240.) { 400. } else { 330. })).h_full())
                .into_any_element()
        } else {
            v_flex()
                .flex_1()
                .min_h_0()
                .w_full()
                .child(own(div().w_full().flex_1().min_h_0().p_3()))
                .child(line.h(px(1.)).w_full())
                .child(side.flex_shrink_0().w_full().h(relative(0.4)))
                .into_any_element()
        }
    }

    /// Qomra's own column beside Claude Code: whose screen it is, the plan, and what may be read.
    pub(super) fn screen_side(&self, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let ended = self.terminal.as_ref().is_some_and(|t| t.read(cx).pane.ended());
        let offer = self.plan_offer(p, cx);
        let me = cx.entity().downgrade();
        page(
            "as-side",
            p,
            v_flex()
                .child(head(
                    tr("شاشة Claude Code الأصلية", "The original Claude Code screen"),
                    tr("بتاعة Anthropic زي ما هي، وقمرة بتعرضها بس. مش بنقرا اللي مكتوب فيها ولا بيانات دخولك.", "Anthropic's own screen, unchanged. Qomra only shows it: we don't read what is on it, or your sign-in."),
                    p,
                ))
                .when(ended, |d| {
                    d.child(card(p).child(words(tr("Claude Code اتقفل", "Claude Code has closed"), tr("آخر كلامه لسه ظاهر.", "Its last words are still shown."), p))).child(
                        row()
                            .child(button("as-reopen", tr("افتحه تاني", "Open it again"), Look::Primary, true, p).on_click(cx.listener(|v, _, window, cx| {
                                v.close_screen();
                                v.open_screen(window, cx);
                            })))
                            .child(button("as-close", tr("اقفل الشاشة", "Close the screen"), Look::Plain, true, p).on_click(cx.listener(|v, _, _, cx| {
                                v.drop_link(cx);
                                cx.notify();
                            }))),
                    )
                })
                .when(offer.is_none() && !ended, |d| {
                    d.child(sub(tr("لما Claude يقترح تغيير، الخطة هتظهر هنا. مفيش حاجة بتتنفذ قبل موافقتك.", "When Claude suggests a change, the plan appears here. Nothing runs before you approve."), p))
                })
                .children(offer)
                .child(self.allow_rows(p, cx))
                .child(sub(
                    tr("السطر اللي تبدأه إنت بعلامة ! بيشتغل كأمر على جهازك على طول من غير خطة. ده من Claude Code نفسه.", "A line that you start with ! runs as a command on your PC at once, without a plan. That is Claude Code's own."),
                    p,
                ))
                .child(card(p).child(words(tr("العربي ظاهر معكوس؟", "Is Arabic shown reversed?"), tr("شغّلها لو الحروف مقلوبة", "Turn this on if the letters run backwards"), p)).child(crate::settings_view::switch(
                    "as-arabic",
                    p,
                    self.set.arabic_as_read,
                    move |_, cx| {
                        let _ = me.update(cx, |v, cx| {
                            v.set.arabic_as_read ^= true;
                            v.save();
                            if let Some(t) = &v.terminal {
                                let on = v.set.arabic_as_read;
                                t.update(cx, |t, cx| t.set_arabic(on, cx));
                            }
                            cx.notify();
                        });
                    },
                )))
                .child(sub(tr("‏F6 بيخرّج الكيبورد من الشاشة. ‏Shift مع الماوس بيحدد كلام للنسخ.", "F6 takes the keyboard out of the screen. Shift with the mouse selects text to copy."), p))
                .when(!ended, |d| {
                    d.child(row().child(button("as-end", tr("اقفل Claude Code", "Close Claude Code"), Look::Plain, true, p).on_click(cx.listener(|v, _, _, cx| {
                        v.drop_link(cx);
                        cx.notify();
                    }))))
                }),
        )
        .into_any_element()
    }

    /// What may leave this PC, before it does (US-131).
    pub(super) fn preview(&self, question: &str, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let name = self.set.linked.map_or("", |l| l.0.name());
        let q = question.to_string();
        page(
            "as-preview",
            p,
            v_flex()
                .child(head(
                    qamra_assistant::say(format!("ده اللي ممكن يتبعت لـ {name}"), format!("This is what {name} may receive")),
                    tr("سؤالك، والمتحدد هنا لو المساعد احتاجه. محتوى ملفاتك مش بيتبعت.", "Your question, and what is ticked here if the assistant needs it. Never your files' content."),
                    p,
                ))
                .child(bubble(Who::User, question, p))
                .child(self.allow_rows(p, cx))
                .child(
                    row()
                        .child(button("as-yes", tr("ابعت", "Send"), Look::Primary, true, p).on_click(cx.listener(move |v, _, _, cx| v.dispatch(q.clone(), cx))))
                        .child(button("as-back", tr("رجوع", "Back"), Look::Plain, true, p).on_click(cx.listener({
                            let q = question.to_string();
                            move |v, _, window, cx| {
                                // the words go back to where they were typed
                                v.input.update(cx, |i, cx| i.set_value(q.clone(), window, cx));
                                v.go(Over::Nothing, cx);
                            }
                        }))),
                ),
        )
        .into_any_element()
    }

    /// The four things the assistant may read, each with its tick, and the folders.
    pub(super) fn allow_rows(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let a = self.set.allow;
        let one = |id: &'static str, on: bool, name: &'static str, what: String, flip: fn(&mut Settings), cx: &mut Context<Self>| {
            card(p).id(id).cursor_pointer().tab_index(0).child(check(on, p)).child(words(name, what, p)).on_click(cx.listener(move |v, _, _, cx| {
                flip(&mut v.set);
                v.save();
                v.apply_rules(cx);
                cx.notify();
            }))
        };
        let numbers = || tr("أرقام بس", "Numbers only").to_string();
        let mut out = v_flex()
            .w_full()
            .gap_2()
            .child(one("as-a1", a.load, tr("المعالج والذاكرة", "CPU and memory"), numbers(), |s| s.allow.load ^= true, cx))
            .child(one("as-a2", a.space, tr("مساحة الهارد", "Drive space"), numbers(), |s| s.allow.space ^= true, cx))
            .child(one("as-a3", a.programs, tr("أسامي البرامج الشغالة وبرامج بدء التشغيل", "Names of running apps and startup apps"), tr("الأسامي بس", "Names only").into(), |s| s.allow.programs ^= true, cx))
            .child(one("as-a4", a.files, tr("أسامي الملفات وأحجامها", "File names and sizes"), tr("في الفولدرات اللي تختارها بس. من غيرها المساعد مش بيشوف ولا بينقل أي ملف.", "Only in the folders you pick. Without them the assistant sees and moves no file.").into(), |s| s.allow.files ^= true, cx));
        for (i, dir) in self.set.picked.iter().enumerate() {
            let gone = dir.clone();
            out = out.child(
                h_flex()
                    .w_full()
                    .pl_8()
                    .gap_2()
                    .items_center()
                    .child(Icon::new(L::Folder).size(px(16.)).text_color(p.text_secondary))
                    .child(div().flex_1().min_w_0().text_sm().text_ellipsis().overflow_hidden().whitespace_nowrap().child(crate::rtl::display_text(&dir.shown())))
                    .child(button(("as-unpick", i), tr("شيله", "Remove"), Look::Link, true, p).on_click(cx.listener(move |v, _, _, cx| {
                        v.set.picked.retain(|d| *d != gone);
                        v.save();
                        v.apply_rules(cx);
                        cx.notify();
                    }))),
            );
        }
        out.child(div().pl_8().child(button("as-pick", tr("اختار فولدر", "Pick a folder"), Look::Plain, true, p).on_click(cx.listener(|v, _, _, cx| v.pick_folder(cx)))))
    }

    fn pick_folder(&mut self, cx: &mut Context<Self>) {
        let (tx, rx) = futures::channel::oneshot::channel::<Option<PathBuf>>();
        rf_win::sta::run(move |owner| {
            let _ = tx.send(rf_win::dialogs::pick(owner, tr("اختار فولدر للمساعد", "Pick a folder for the assistant"), rf_win::dialogs::Pick::Folder));
        });
        let data = self.data();
        cx.spawn(async move |this, cx| {
            let Ok(Some(dir)) = rx.await else { return };
            let got = cx.background_spawn(async move { win::picked_folder(&dir, &data) }).await;
            let _ = this.update(cx, |v, cx| {
                match got {
                    Ok(d) => {
                        if !v.set.picked.contains(&d) {
                            v.set.picked.push(d);
                        }
                        v.set.allow.files = true;
                        v.note = None;
                        v.save();
                        v.apply_rules(cx);
                    }
                    Err(why) => v.note = Some(why),
                }
                cx.notify();
            });
        })
        .detach();
    }
}

fn bubble(who: Who, text: &str, p: &Palette) -> Div {
    let user = who == Who::User;
    h_flex()
        .w_full()
        .gap_3()
        .items_start()
        .child(div().pt_2().child(Icon::new(if user { L::User } else { L::Sparkles }).size(px(20.)).text_color(if user { p.text } else { p.accent })))
        .child(
            // a message is as many lines as it has: each is its own paragraph, so Arabic and English ones each take their side
            v_flex().max_w(px(720.)).min_w_0().px_4().py_3().gap_1().rounded(theme::RADIUS).bg(if user { p.selection } else { p.card_bg }).text_sm().children(text.lines().map(|l| {
                let l = qamra_assistant::visible(l);
                div().min_h(px(8.)).child(para(l))
            })),
        )
}
