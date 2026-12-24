//! Choosing a provider, getting its official client ready, linking and unlinking (SC-03, SC-04, SC-92).
//!
//! Qomra installs a client only after a yes, with the provider's own installer in a window the user sees. Signing in happens in that
//! client or on the provider's own page.

use gpui_kit::assets::IconName as L;
use gpui_kit::component::Icon;
use qamra_assistant::{keys, link, provider};

use super::super::cleaning::parts::{badge, card, check, head, page, row, sub, words};
use super::*;
use crate::prompt::{self, Kind};
use crate::settings_view::switch;
use crate::theme;
use crate::qamra::text::para;

pub(super) struct Connect {
    pub provider: Provider,
    pub way: Way,
    step: Step,
}

enum Step {
    /// Looking at what is installed.
    Looking,
    Missing,
    NotTheirs(PathBuf),
    Old(String),
    /// Its installer runs in its own window.
    Installing,
    /// It ran and the client is still not there.
    InstallFailed,
    /// The client is there and wants its user.
    SignIn(PathBuf),
    /// Its sign-in is open, in its window or in the browser.
    Waiting,
    /// Only the key is missing.
    Key,
    Failed(String),
}

fn sign_in_label(p: Provider) -> &'static str {
    match p {
        Provider::ChatGpt => tr("ادخل بحساب ChatGPT", "Sign in with ChatGPT"),
        Provider::Claude => tr("ادخل بحساب Claude", "Sign in to Claude"),
        Provider::Gemini => tr("ادخل بحساب Google", "Sign in with Google"),
    }
}
fn never_sees(p: Provider) -> String {
    qamra_assistant::say(format!("هتسجل الدخول في صفحة {}، وقمرة مش بتشوف كلمة السر.", p.company()), format!("You sign in on {}'s page. Qomra never sees your password.", p.company()))
}
pub(super) fn open_url(url: String) {
    std::thread::spawn(move || {
        if let Err(e) = rf_win::shell::open(std::path::Path::new(&url)) {
            log::warn!("assistant: the browser did not open: {e}");
        }
    });
}

impl AssistantView {
    pub(super) fn start_connect(&mut self, provider: Provider, way: Way, cx: &mut Context<Self>) {
        self.drop_link(cx);
        self.go(Over::Connect(Connect { provider, way, step: Step::Looking }), cx);
        self.look(false, cx);
    }

    // -------------------------------------------------------------------------------------------- for the setup

    pub(in crate::qamra) fn linked_to(&self) -> Option<(Provider, Way)> {
        self.set.linked
    }

    pub(in crate::qamra) fn linking(&self) -> bool {
        matches!(self.over, Over::Connect(_))
    }

    /// The user has said that they are 18 or older.
    pub(in crate::qamra) fn adult(&self) -> bool {
        self.set.adult
    }

    pub(in crate::qamra) fn set_adult(&mut self, on: bool, cx: &mut Context<Self>) {
        self.set.adult = on;
        self.save();
        cx.notify();
    }

    /// Links from the setup, where the click was also the yes to getting the client that is missing.
    pub(in crate::qamra) fn link_from_setup(&mut self, provider: Provider, way: Way, cx: &mut Context<Self>) {
        self.install_at_once = true;
        self.start_connect(provider, way, cx);
    }

    /// Leaves a linking that is not finished.
    pub(in crate::qamra) fn give_up_linking(&mut self, cx: &mut Context<Self>) {
        if self.linking() {
            self.drop_link(cx);
            self.go(Over::Nothing, cx);
        }
    }

    fn step(&mut self, s: Step) {
        if let Over::Connect(c) = &mut self.over {
            c.step = s;
        }
    }

    /// Looks at the installed client and goes to what is missing. `installed`: an installer has just run.
    fn look(&mut self, installed: bool, cx: &mut Context<Self>) {
        let Over::Connect(c) = &self.over else { return };
        let (p, way, turn) = (c.provider, c.way, self.turn);
        self.step(Step::Looking);
        cx.spawn(async move |this, cx| {
            let s = cx.background_spawn(async move { win::standing(p) }).await;
            let _ = this.update(cx, |v, cx| {
                if v.turn != turn {
                    return;
                }
                match s {
                    Standing::Missing if installed => v.step(Step::InstallFailed),
                    Standing::Missing if std::mem::take(&mut v.install_at_once) => v.install(cx),
                    Standing::Missing => v.step(Step::Missing),
                    Standing::NotTheirs(f) => v.step(Step::NotTheirs(f)),
                    Standing::Old(_, version) => v.step(Step::Old(version)),
                    Standing::There { .. } if way == Way::Key => v.step(Step::Key),
                    Standing::There { exe, signed_in: Some(false), .. } => v.step(Step::SignIn(exe)),
                    // Codex says it itself, over its own protocol (`connect_hears`)
                    Standing::There { signed_in: None, .. } if p == Provider::ChatGpt => v.with_link(
                        |l| l.wake(),
                        |v, r, _| {
                            if let Err(t) = r {
                                v.step(Step::Failed(t.text().0));
                            }
                        },
                        cx,
                    ),
                    Standing::There { exe, signed_in: None, .. } => v.step(Step::SignIn(exe)),
                    Standing::There { .. } => v.linked(p, way, cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn linked(&mut self, p: Provider, way: Way, cx: &mut Context<Self>) {
        if self.chat.provider != Some(p) {
            // another provider does not get the old one's chat
            self.chat = Default::default();
        }
        self.set.linked = Some((p, way));
        self.trouble = None;
        self.save();
        self.tab = Tab::Chat;
        self.over = Over::Nothing;
        cx.emit(LinkSettled);
        cx.notify();
    }

    /// While linking, the client's words are about the account. True: it was for here.
    pub(super) fn connect_hears(&mut self, e: &Event, cx: &mut Context<Self>) -> bool {
        let Over::Connect(c) = &self.over else { return false };
        let (p, way) = (c.provider, c.way);
        match e {
            Event::Account(true) => self.linked(p, way, cx),
            Event::Account(false) => self.step(Step::SignIn(PathBuf::new())),
            Event::SignInPage(url) => {
                self.step(Step::Waiting);
                open_url(url.clone());
            }
            Event::SignedIn(Err(_)) => self.step(Step::Failed(tr("الدخول ما كملش. مفيش حاجة اتحفظت.", "The sign-in did not finish. Nothing was saved.").into())),
            Event::Trouble(t) => self.step(Step::Failed(t.text().0)),
            _ => {}
        }
        true
    }

    fn install(&mut self, cx: &mut Context<Self>) {
        let Over::Connect(c) = &self.over else { return };
        let p = c.provider;
        self.step(Step::Installing);
        self.outside(move || win::install(p), cx);
    }

    /// Runs the provider's installer in its own window, and looks again when it closes.
    fn outside(&mut self, start: impl FnOnce() -> std::io::Result<std::process::Child> + Send + 'static, cx: &mut Context<Self>) {
        let turn = self.turn;
        cx.spawn(async move |this, cx| {
            let (tx, rx) = futures::channel::oneshot::channel();
            std::thread::spawn(move || {
                let _ = tx.send(start().and_then(|mut c| c.wait()));
            });
            let r = rx.await;
            let _ = this.update(cx, |v, cx| {
                // (closed the page or chose another one meanwhile)
                if v.turn != turn || !matches!(&v.over, Over::Connect(c) if matches!(c.step, Step::Installing)) {
                    return;
                }
                match r {
                    Ok(Ok(_)) => v.look(true, cx),
                    _ => v.step(Step::Failed(tr("مقدرناش نفتحه.", "We could not open it.").into())),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The client's own sign-in, on its own screen in this page.
    fn sign_in_here(&mut self, who: Provider, exe: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let (homes, turn, colours) = (self.store.homes(), self.turn, terminal::colours(&Palette::for_window(window)));
        cx.spawn(async move |this, cx| {
            let (ring, heard, rung) = terminal::bell();
            let r = cx.background_spawn(async move { link::sign_in(who, &exe, &homes, terminal::FIRST, colours, ring) }).await;
            let _ = this.update(cx, |v, cx| {
                // (closed the page or chose another one meanwhile: what was started ends with the last use of it)
                if v.turn != turn || !matches!(&v.over, Over::Connect(c) if matches!(c.step, Step::Waiting)) {
                    return;
                }
                match r {
                    Ok(pane) => v.show_screen(pane, heard, rung, cx),
                    Err(_) => v.step(Step::Failed(tr("مقدرناش نفتحه.", "We could not open it.").into())),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The client's sign-in has closed.
    pub(super) fn signed(&mut self, cx: &mut Context<Self>) {
        self.look(false, cx);
    }

    fn ask_key(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Over::Connect(c) = &self.over else { return };
        let p = c.provider;
        let me = cx.entity().downgrade();
        prompt::show_secret(
            qamra_assistant::say(format!("اربط {} بـ API key", p.name()), format!("Connect {} with an API key", p.name())),
            Some(qamra_assistant::say(
                format!("بيتحفظ في Windows Credential Manager، والتكلفة على حسابك عند {}.", p.company()),
                format!("Saved in Windows Credential Manager. Usage is billed to your {} account.", p.company()),
            )),
            "API key".into(),
            vec![
                prompt::Button::new(tr("احفظ واربط", "Save and connect"), Kind::Primary, move |text, _, cx| {
                    let key = text.unwrap_or_default();
                    provider::key_shape(p, &key)?;
                    keys::save(p, key.trim())?;
                    let _ = me.update(cx, |v, cx| v.linked(p, Way::Key, cx));
                    Ok(())
                }),
                prompt::Button::cancel(),
            ],
            window,
            cx,
        );
    }

    // -------------------------------------------------------------------------------------------- drawing

    pub(super) fn choose(&self, at: Option<Provider>, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let one = |i: usize, who: Option<Provider>, name: &'static str, what: &'static str, cx: &mut Context<Self>| {
            let on = who.is_some() && who == at;
            h_flex()
                .id(("as-prov", i))
                .w(px(400.))
                .max_w_full()
                .gap_3()
                .px_4()
                .py_3()
                .items_center()
                .rounded(theme::RADIUS)
                .border_1()
                .border_color(if on { p.accent } else { p.border })
                .bg(if on { p.selection } else { p.card_bg })
                .cursor_pointer()
                .tab_index(0)
                .child(words(name, what, p))
                .child(check(on, p).rounded_full())
                .on_click(cx.listener(move |v, _, _, cx| {
                    let over = if who.is_some() { Over::Choose(who) } else { Over::Nothing };
                    v.go(over, cx);
                }))
        };
        let gemini_waits = at == Some(Provider::Gemini) && !self.set.adult;
        let mut col = v_flex().child(head(tr("اختار مساعدك", "Choose your assistant"), tr("اختياري، وتقدر تغيّره في أي وقت.", "Optional, and you can change it any time."), p)).child(
            h_flex()
                .w_full()
                .flex_wrap()
                .gap_3()
                .child(one(0, Some(Provider::ChatGpt), "ChatGPT", tr("بحسابك، والمحادثة جوه قمرة", "Your account, chat inside Qomra"), cx))
                .child(one(1, Some(Provider::Claude), "Claude", tr("محتاج باقة Pro أو أعلى", "Needs a Pro plan or higher"), cx))
                .child(one(2, Some(Provider::Gemini), "Gemini", tr("حساب Google، و18 سنة أو أكتر", "Google account, 18 or older"), cx))
                .child(one(3, None, tr("من غير مساعد", "No assistant"), tr("كل قمرة شغالة برضه", "All of Qomra still works"), cx)),
        );
        match at {
            None => col = col.child(sub(tr("اختار مزود عشان تربط حسابك.", "Choose a provider to link your account."), p)),
            Some(who) => {
                if who == Provider::Gemini {
                    let on = self.set.adult;
                    col = col.child(h_flex().id("as-adult").gap_2().items_center().min_h(px(32.)).cursor_pointer().tab_index(0).child(check(on, p)).child(div().text_sm().child(para(tr("عندي 18 سنة أو أكتر", "I am 18 or older")))).on_click(
                        cx.listener(|v, _, _, cx| {
                            v.set.adult ^= true;
                            v.save();
                            cx.notify();
                        }),
                    ));
                }
                let go = !gemini_waits;
                col = col
                    .child(
                        row()
                            .child(
                                button("as-account", qamra_assistant::say(format!("اربط حسابك في {}", who.name()), format!("Link your {} account", who.name())), Look::Primary, go, p)
                                    .when(go, |d| d.on_click(cx.listener(move |v, _, _, cx| v.start_connect(who, Way::Account, cx)))),
                            )
                            .child(
                                button("as-usekey", tr("استخدم API key بداله", "Use an API key instead"), Look::Plain, go, p)
                                    .when(go, |d| d.on_click(cx.listener(move |v, _, _, cx| v.start_connect(who, Way::Key, cx)))),
                            ),
                    )
                    .child(sub(never_sees(who), p));
            }
        }
        page("as-choose", p, col).into_any_element()
    }

    pub(super) fn connect_page(&self, c: &Connect, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let (who, client) = (c.provider, c.provider.client());
        let say = |ar: String, en: String| qamra_assistant::say(ar, en);
        let install = |id: &'static str, label: &'static str, cx: &mut Context<Self>| button(id, label, Look::Primary, true, p).on_click(cx.listener(|v, _, _, cx| v.install(cx)));
        let again = |cx: &mut Context<Self>| button("as-relook", tr("جرّب تاني", "Try again"), Look::Plain, true, p).on_click(cx.listener(|v, _, _, cx| v.look(false, cx)));
        let mut buttons = row();
        let (a, b) = match &c.step {
            Step::Looking => (say(format!("بندوّر على {client}"), format!("Looking for {client}")), tr("لحظة واحدة.", "One moment.").to_string()),
            Step::Missing => {
                buttons = buttons.child(install("as-inst", tr("نزّله وثبّته", "Download and install"), cx));
                (
                    say(format!("محتاجين {client}"), format!("{client} is needed")),
                    say(
                        format!("ده برنامج {} الرسمي. هنشغّل المثبّت بتاعهم في نافذة قدامك، والتحميل من عندهم. مفيش حاجة هتنزل قبل ما تدوس.", who.company()),
                        format!("It is {}'s official program. We run their own installer in a window you can see, and it downloads from them. Nothing is downloaded before you click.", who.company()),
                    ),
                )
            }
            Step::Old(v) => {
                buttons = buttons.child(install("as-upd", tr("حدّثه", "Update it"), cx));
                (say(format!("{client} محتاج تحديث"), format!("{client} needs an update")), say(format!("الموجود {v}، وده أقدم من اللي قمرة محتاجاه."), format!("You have {v}, which is older than Qomra needs.")))
            }
            Step::NotTheirs(f) => {
                buttons = buttons.child(again(cx));
                (
                    tr("وقفنا", "We stopped").into(),
                    say(
                        format!("Windows مأكدش إن الملف ده من {}، فمش هنشغّله: {}", who.company(), f.display()),
                        format!("Windows did not confirm that this file is from {}, so we do not run it: {}", who.company(), f.display()),
                    ),
                )
            }
            Step::Installing => (say(format!("مثبّت {client} شغال في نافذته"), format!("The {client} installer runs in its own window")), tr("هنكمل لوحدنا لما يخلص.", "We go on by ourselves when it is done.").into()),
            Step::InstallFailed => {
                buttons = buttons.child(install("as-inst2", tr("جرّب تاني", "Try again"), cx));
                (tr("التثبيت ما كملش", "The install did not finish").into(), tr("قمرة نفسها شغالة عادي.", "Qomra itself works normally.").into())
            }
            Step::SignIn(exe) => {
                let exe = exe.clone();
                buttons = buttons.child(button("as-signin", sign_in_label(who), Look::Primary, true, p).on_click(cx.listener(move |v, _, window, cx| {
                    v.step(Step::Waiting);
                    if who == Provider::ChatGpt {
                        v.with_link(
                            |l| l.sign_in(),
                            |v, r, _| {
                                if let Err(t) = r {
                                    v.step(Step::Failed(t.text().0));
                                }
                            },
                            cx,
                        );
                    } else {
                        v.sign_in_here(who, exe.clone(), window, cx);
                    }
                    cx.notify();
                })));
                (say(format!("{client} موجود عندك"), format!("You already have {client}")), never_sees(who))
            }
            Step::Waiting if who != Provider::ChatGpt => {
                (
                    say(format!("ادخل بحسابك في شاشة {client}"), format!("Sign in on {client}'s own screen")),
                    say(
                        format!("الشاشة دي بتاعة {} زي ما هي، وصفحة الدخول بتفتح في المتصفح. قمرة مش بتشوف كلمة السر، وهنكمل لوحدنا لما تخلص.", who.company()),
                        format!("This screen is {}'s own, and the sign-in page opens in your browser. Qomra never sees your password. We go on by ourselves when you are done.", who.company()),
                    ),
                )
            }
            Step::Waiting => {
                buttons = buttons.child(again(cx));
                (tr("كمّل في المتصفح", "Continue in your browser").into(), tr("هنكمل لوحدنا لما تخلص الدخول.", "We go on by ourselves when you have signed in.").into())
            }
            Step::Key => {
                let page = who.key_page();
                buttons = buttons
                    .child(button("as-key", tr("اكتب المفتاح", "Enter the key"), Look::Primary, true, p).on_click(cx.listener(|v, _, window, cx| v.ask_key(window, cx))))
                    .child(button("as-keypage", tr("افتح صفحة المفاتيح", "Open the keys page"), Look::Plain, true, p).on_click(move |_, _, _| open_url(page.into())));
                (
                    say(format!("اربط {} بـ API key", who.name()), format!("Connect {} with an API key", who.name())),
                    say(
                        format!("بيتحفظ في Windows Credential Manager، والتكلفة على حسابك عند {}. هنعرف إنه شغال مع أول سؤال.", who.company()),
                        format!("Saved in Windows Credential Manager. Usage is billed to your {} account. Your first question shows whether it works.", who.company()),
                    ),
                )
            }
            Step::Failed(why) => {
                buttons = buttons.child(again(cx));
                (tr("الربط ما كملش", "Linking did not finish").into(), why.clone())
            }
        };
        let help = who.help_page();
        page(
            "as-connect",
            p,
            v_flex().child(head(a, b, p)).children(self.terminal.clone().map(|t| div().w_full().h(px(420.)).child(t))).child(
                buttons
                    .child(button("as-help", say(format!("صفحة {}", who.company()), format!("{}'s page", who.company())), Look::Link, true, p).on_click(move |_, _, _| open_url(help.into())))
                    .child(button("as-ccancel", tr("إلغاء", "Cancel"), Look::Link, true, p).on_click(cx.listener(|v, _, _, cx| {
                        v.drop_link(cx);
                        v.go(Over::Nothing, cx);
                    }))),
            ),
        )
        .into_any_element()
    }

    pub(super) fn manage(&self, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let Some((who, way)) = self.set.linked else { return page("as-manage-none", p, v_flex()).into_any_element() };
        let me = cx.entity().downgrade();
        let name = who.name();
        page(
            "as-manage-page",
            p,
            v_flex()
                .child(
                    card(p)
                        .child(Icon::new(L::CircleCheck).size(px(20.)).text_color(p.accent))
                        .child(match way {
                            Way::Account => words(qamra_assistant::say(format!("‏{name} مربوط بحسابك"), format!("{name} is linked to your account")), tr("بيستخدم باقتك إنت", "It uses your own plan"), p),
                            Way::Key => words(
                                qamra_assistant::say(format!("‏{name} مربوط بـ API key"), format!("{name} is linked with an API key")),
                                qamra_assistant::say(format!("التكلفة على حسابك عند {}", who.company()), format!("Usage is billed to your {} account", who.company())),
                                p,
                            ),
                        })
                        .child(badge(tr("مربوط", "Linked"), false, p)),
                )
                .when(who.chat_in_qamra(way), |d| {
                    d.child(card(p).child(words(tr("اعرض اللي هيتبعت كل مرة", "Show what is sent every time"), tr("قبل أي إرسال جديد", "Before anything new is sent"), p)).child(switch("as-always", p, self.set.always_preview, move |_, cx| {
                        let _ = me.update(cx, |v, cx| {
                            v.set.always_preview ^= true;
                            v.save();
                            cx.notify();
                        });
                    })))
                })
                .child(head(tr("اللي المساعد يقدر يقراه", "What the assistant may read"), tr("محتوى الملفات مقفول: مفيش أداة بتقراه.", "File contents are closed: no tool reads them."), p))
                .child(self.allow_rows(p, cx))
                .child(
                    row()
                        .child(button("as-unlink", tr("افصل وامسح المحادثات", "Unlink and delete chats"), Look::Plain, true, p).on_click(cx.listener(|v, _, window, cx| v.ask_unlink(true, window, cx))))
                        .child(button("as-delchats", tr("امسح المحادثات بس", "Delete chats only"), Look::Plain, true, p).on_click(cx.listener(|v, _, window, cx| v.ask_unlink(false, window, cx)))),
                )
                .child(sub(
                    qamra_assistant::say(
                        format!("اللي محفوظ عند {} نفسها بتتحكم فيه من حسابك هناك.{}", who.company(), if who == Provider::ChatGpt { "" } else { " وتسجيل الخروج من برنامجهم بيتم فيه." }),
                        format!("What {} itself keeps is managed in your account there.{}", who.company(), if who == Provider::ChatGpt { "" } else { " You sign out of their program in that program." }),
                    ),
                    p,
                )),
        )
        .into_any_element()
    }

    pub(in crate::qamra) fn ask_unlink(&mut self, unlink: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some((who, way)) = self.set.linked else { return };
        let me = cx.entity().downgrade();
        let (a, b, yes) = if unlink {
            (
                qamra_assistant::say(format!("تفصل {}؟", who.name()), format!("Unlink {}?", who.name())),
                tr("هنمسح المحادثات والمفتاح من الجهاز ده. سجل اللي اتنفذ بيفضل.", "We delete the chats and the key from this PC. The log of what was done stays."),
                tr("افصل وامسح", "Unlink and delete"),
            )
        } else {
            (tr("تمسح المحادثات؟", "Delete the chats?").into(), tr("هتتمسح من الجهاز ده ومش هترجع. الربط بيفضل.", "They are deleted from this PC for good. The link stays."), tr("امسح", "Delete"))
        };
        prompt::show(
            a,
            Some(b.into()),
            None,
            vec![
                prompt::Button::new(yes, Kind::Danger, move |_, _, cx| {
                    let _ = me.update(cx, |v, cx| v.unlink(unlink.then_some((who, way)), cx));
                    Ok(())
                }),
                prompt::Button::cancel(),
            ],
            window,
            cx,
        );
    }

    fn unlink(&mut self, who: Option<(Provider, Way)>, cx: &mut Context<Self>) {
        self.turn += 1;
        self.close_screen();
        self.chat = Default::default();
        (self.answer, self.kept, self.trouble) = (None, None, None);
        if who.is_some() {
            self.set.linked = None;
            self.save();
            self.go(Over::Nothing, cx);
        }
        let (slot, store, desk, homes, turn) = (std::mem::take(&mut self.link), self.store.clone(), self.desk.clone(), self.store.homes(), self.turn);
        cx.spawn(async move |this, cx| {
            let r = cx
                .background_spawn(async move {
                    let mut l = lock(&slot).take();
                    if let Some((p, way)) = who {
                        // Codex forgets the account it got here, also when it does not run right now
                        if l.is_none()
                            && p == Provider::ChatGpt
                            && way == Way::Account
                            && let Standing::There { exe, .. } = win::standing(p)
                        {
                            l = Link::new(p, way, &exe, homes, desk, |_| {}).ok();
                        }
                        if let Some(l) = &mut l {
                            l.sign_out();
                        }
                        keys::forget(p)?;
                    }
                    drop(l);
                    // (its files are free a moment after it ends)
                    std::thread::sleep(std::time::Duration::from_millis(500));
                    store.delete_chats().map_err(|e| e.to_string())
                })
                .await;
            let _ = this.update(cx, |v, cx| {
                if v.turn == turn {
                    v.note = Some(match r {
                        Ok(()) => tr("اتمسحت من الجهاز ده.", "Deleted from this PC.").into(),
                        Err(e) => qamra_assistant::say(format!("مقدرناش نمسح كل حاجة: {e}"), format!("We could not delete everything: {e}")),
                    });
                    cx.notify();
                }
            });
        })
        .detach();
    }
}
