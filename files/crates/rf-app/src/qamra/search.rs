//! The bar of an open search (SC-20): by name or inside the files, exact letters, the filters, saved searches, and what could not be
//! read. The results below it stay the files window's own list (BRL-29).

pub(crate) mod inside;

use std::path::{Path, PathBuf};
use std::rc::Rc;

use gpui_kit::assets::IconName as L;
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use qamra_search::saved::{Saved, Searches};
use qamra_search::{Hit, Place, Unread};
use rf_core::qamra::{arabic, tr};
use rf_core::qamra_query::{Kind, Query, Size, When};

use super::cleaning::parts::{Look, button, check};
use super::cleaning::{fill, name_of, parent_of};
use super::text::{own, para};
use crate::fluent_menu::{Item, Menu, MenuIcon};
use crate::theme::{self, Palette};

/// What a click on the bar asks for.
pub enum Act {
    /// The same place with another question.
    Ask(Query),
    /// The same question in another place (empty: every drive).
    Place(PathBuf),
    /// The list of saved searches opens or closes.
    ShowSaved(bool),
    Save,
    Run(Saved),
    Forget(Saved),
    Stop,
    ShowUnread(bool),
    /// A file's folder, in a tab beside this one.
    OpenFolder(PathBuf),
}

pub type On = Rc<dyn Fn(Act, &mut Window, &mut App)>;

/// What the files window keeps for the bar.
#[derive(Default)]
pub struct Memory {
    /// Read from the disk the first time it is needed.
    saved: Option<Searches>,
    pub showing: bool,
    /// The folder searched last, offered again after "all drives".
    pub folder: Option<PathBuf>,
}

fn file() -> Option<PathBuf> {
    crate::settings::app_dir().map(|d| d.join("qamra-searches.json"))
}

impl Memory {
    pub fn saved(&mut self) -> &mut Searches {
        self.saved.get_or_insert_with(|| file().map(|f| Searches::load(&f)).unwrap_or_default())
    }

    /// Changes the list on the disk as it is now: another window may have saved one meanwhile.
    pub fn change(&mut self, f: impl FnOnce(&mut Searches)) {
        let Some(path) = file() else { return };
        let mut now = Searches::load(&path);
        f(&mut now);
        if let Err(e) = now.store(&path) {
            log::warn!("saved searches: could not be written: {e}");
        }
        self.saved = Some(now);
    }

    pub fn reread(&mut self) {
        self.saved = None;
        self.saved();
    }

    /// The newest saved searches, as last read.
    pub fn newest(&self) -> Vec<Saved> {
        self.saved.iter().flat_map(|s| s.list.iter().take(5).cloned()).collect()
    }
}

/// The open search, as the tab knows it.
pub struct Facts<'a> {
    pub root: PathBuf,
    pub query: Query,
    pub loading: bool,
    pub count: usize,
    pub inside: &'a inside::State,
}

fn kind_name(k: Kind) -> &'static str {
    match k {
        Kind::Documents => tr("مستندات", "Documents"),
        Kind::Pictures => tr("صور", "Pictures"),
        Kind::Videos => tr("فيديو", "Videos"),
        Kind::Audio => tr("صوتيات", "Audio"),
        Kind::Archives => tr("ملفات مضغوطة", "Archives"),
        Kind::Programs => tr("برامج", "Programs"),
    }
}

fn when_name(w: When) -> &'static str {
    match w {
        When::Today => tr("النهارده", "Today"),
        When::Week => tr("آخر أسبوع", "Last week"),
        When::Month => tr("آخر شهر", "Last month"),
        When::Year => tr("آخر سنة", "Last year"),
    }
}

fn size_name(s: Size) -> &'static str {
    match s {
        Size::Under1Mb => tr("أقل من 1 ميجا", "Under 1 MB"),
        Size::To100Mb => tr("من 1 لحد 100 ميجا", "1 to 100 MB"),
        Size::Over100Mb => tr("أكبر من 100 ميجا", "Over 100 MB"),
        Size::Over1Gb => tr("أكبر من 1 جيجا", "Over 1 GB"),
    }
}

/// 1840 as "1,840".
fn number(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// A count with its word: Arabic has one, two, a few and many.
fn counted(n: usize, one: &'static str, two: &'static str, few: &'static str, many: &'static str, en: (&'static str, &'static str)) -> String {
    if !arabic() {
        return if n == 1 { en.0.to_string() } else { format!("{} {}", number(n), en.1) };
    }
    match n {
        1 => one.to_string(),
        2 => two.to_string(),
        _ if (3..=10).contains(&(n % 100)) => format!("{} {few}", number(n)),
        _ => format!("{} {many}", number(n)),
    }
}

fn results(n: usize) -> String {
    counted(n, "نتيجة واحدة", "نتيجتين", "نتايج", "نتيجة", ("1 result", "results"))
}

/// "صفحة 2", "ورقة «ملخص»", "العرض.pptx، شريحة 6".
pub fn place(p: &Place) -> String {
    match p {
        Place::Line(n) => fill(tr("سطر {n}", "line {n}"), &[("{n}", &number(*n as usize))]),
        Place::Page(n) => fill(tr("صفحة {n}", "page {n}"), &[("{n}", &n.to_string())]),
        Place::Slide(n) => fill(tr("شريحة {n}", "slide {n}"), &[("{n}", &n.to_string())]),
        Place::Sheet(s) => fill(tr("ورقة «{s}»", "sheet \"{s}\""), &[("{s}", s)]),
        Place::Inside(name, None) => name.clone(),
        Place::Inside(name, Some(at)) => format!("{name}{} {}", tr("،", ","), place(at)),
    }
}

/// The Location cell of a result: its folder, and the place in the file.
pub fn location(folder: String, hit: Option<&Hit>) -> String {
    match hit.and_then(|h| h.place.as_ref()) {
        Some(at) => format!("{}{} {folder}", place(at), tr("،", ",")),
        None => folder,
    }
}

/// An empty list of results.
pub fn nothing(query: &str) -> (String, &'static str) {
    let q = Query::parse(query);
    let title = fill(tr("مفيش نتيجة لـ «{q}»", "No results for \"{q}\""), &[("{q}", &rf_core::qamra_query::shown(query))]);
    let what = if q.kind.is_some() {
        tr("راجع الإملاء، أو شيل فلتر النوع.", "Check the spelling, or remove the type filter.")
    } else if q.filtered() {
        tr("راجع الإملاء، أو امسح الفلاتر.", "Check the spelling, or clear the filters.")
    } else {
        tr("راجع الإملاء.", "Check the spelling.")
    };
    (title, what)
}

pub fn progress(s: &inside::State) -> String {
    match s.total {
        Some(all) => fill(tr("{a} من {b} ملف", "{a} of {b} files"), &[("{a}", &number(s.done)), ("{b}", &number(all))]),
        None => tr("بندوّر على الملفات", "Looking for files").to_string(),
    }
}

fn reason(u: Unread) -> &'static str {
    match u {
        Unread::Password => tr("محمي بكلمة سر", "Has a password"),
        Unread::InUse => tr("مفتوح في برنامج تاني", "Open in another app"),
        Unread::NoAccess => tr("مفيش صلاحية لقرايته", "No permission to read it"),
        Unread::Online => tr("على السحابة بس", "Online only"),
        Unread::TooBig => tr("أكبر من اللي بيتقري", "Too large to read"),
        Unread::Damaged => tr("تالف", "Damaged"),
        Unread::Format => tr("نوعه بيتقري من فهرس ويندوز بس", "Only Windows' index reads this type"),
    }
}

/// "3 محمية بكلمة سر، وواحد مفتوح في برنامج تاني": the reasons with their counts, the most common first.
fn reasons(s: &inside::State) -> String {
    let mut all: Vec<(Unread, usize)> = s.unread_count.iter().map(|(u, n)| (*u, *n)).collect();
    all.sort_by_key(|(u, n)| (std::cmp::Reverse(*n), *u));
    let parts: Vec<String> = all.iter().map(|(u, n)| format!("{} {}", number(*n), reason(*u).to_lowercase())).collect();
    parts.join(tr("، ", ", "))
}

fn tab(id: &'static str, text: &'static str, on: bool, p: &Palette, act: impl Fn(&mut Window, &mut App) + 'static) -> Stateful<Div> {
    div()
        .id(id)
        .h(px(30.))
        .px_3()
        .flex()
        .flex_shrink_0()
        .items_center()
        .rounded(theme::RADIUS_SM)
        .text_sm()
        .cursor_pointer()
        .tab_index(0)
        .when(on, |d| d.bg(p.selection).font_weight(FontWeight::SEMIBOLD).text_color(p.text))
        .when(!on, |d| d.text_color(p.text_secondary).hover(|s| s.bg(p.hover)))
        .child(para(text))
        .on_click(move |_, window, cx| act(window, cx))
}

/// A filter: its name, or what it is set to with a way to take it off. A click opens the choices.
fn filter(id: &'static str, name: String, set: bool, p: &Palette, items: impl Fn() -> Vec<Item> + 'static) -> Stateful<Div> {
    h_flex()
        .id(id)
        .h(px(28.))
        .px_2p5()
        .gap_1p5()
        .flex_shrink_0()
        .items_center()
        .rounded(theme::RADIUS_SM)
        .border_1()
        .border_color(if set { p.accent } else { p.border })
        .text_sm()
        .text_color(if set { p.accent } else { p.text })
        .cursor_pointer()
        .tab_index(0)
        .hover(|s| s.bg(p.hover))
        .child(para(name))
        .child(Icon::new(L::ChevronDown).size(px(12.)))
        .on_click(move |_, window, cx| {
            let at = window.mouse_position();
            crate::fluent_menu::show(Menu { quick: Vec::new(), items: items() }, at, window, cx);
        })
}

/// The choices of a filter, "any" first.
fn choices<T: Copy + PartialEq + 'static>(all: &[T], now: Option<T>, name: fn(T) -> &'static str, set: impl Fn(Option<T>) -> Query, on: &On) -> Vec<Item> {
    let pick = |label: &'static str, v: Option<T>| {
        let (on, q) = (on.clone(), set(v));
        Item::action(label, MenuIcon::None, move |window, cx| on(Act::Ask(q.clone()), window, cx)).checked(now == v)
    };
    let mut items = vec![pick(tr("الكل", "Any"), None), Item::Separator];
    items.extend(all.iter().map(|v| pick(name(*v), Some(*v))));
    items
}

fn where_name(root: &Path) -> String {
    if root.as_os_str().is_empty() { tr("كل الأقراص", "All drives").to_string() } else { name_of(root) }
}

/// The bar above the results.
pub fn bar(f: &Facts, memory: &mut Memory, p: &Palette, on: On) -> AnyElement {
    let q = &f.query;
    let is_saved = memory.saved().has(&Saved { root: f.root.clone(), query: q.text() });
    let showing = memory.showing;
    let act = |make: fn() -> Act| {
        let on = on.clone();
        move |_: &ClickEvent, window: &mut Window, cx: &mut App| on(make(), window, cx)
    };
    let ask = |q: Query| {
        let on = on.clone();
        move |window: &mut Window, cx: &mut App| {
            on(Act::ShowSaved(false), window, cx);
            on(Act::Ask(q.clone()), window, cx);
        }
    };
    let saved_tab = {
        let on = on.clone();
        tab("qs-saved", tr("المحفوظ", "Saved"), showing, p, move |window, cx| on(Act::ShowSaved(true), window, cx))
    };
    let exact = {
        let (on, next) = (on.clone(), Query { exact: !q.exact, ..q.clone() });
        h_flex()
            .id("qs-exact")
            .h(px(30.))
            .px_2()
            .gap_2()
            .flex_shrink_0()
            .items_center()
            .rounded(theme::RADIUS_SM)
            .text_sm()
            .cursor_pointer()
            .tab_index(0)
            .hover(|s| s.bg(p.hover))
            .child(check(q.exact, p))
            .child(para(tr("مطابقة حرفية", "Exact letters")))
            .on_click(move |_, window, cx| on(Act::Ask(next.clone()), window, cx))
    };
    let tabs = h_flex()
        .gap_1()
        .items_center()
        .flex_wrap()
        .child(tab("qs-name", tr("بالاسم", "By name"), !showing && !q.inside, p, ask(Query { inside: false, ..q.clone() })))
        // (a search with no words, only filters, has nothing to look for inside)
        .when(!q.words.is_empty(), |d| d.child(tab("qs-inside", tr("جوه الملفات", "Inside files"), !showing && q.inside, p, ask(Query { inside: true, ..q.clone() }))))
        .child(saved_tab)
        .child(div().flex_1())
        .when(!showing, |d| {
            d.child(exact).child(if is_saved {
                h_flex().px_2().gap_1p5().items_center().text_sm().text_color(p.text_secondary).child(Icon::new(L::Check).size(px(14.))).child(para(tr("محفوظ", "Saved"))).into_any_element()
            } else {
                button("qs-save", tr("احفظ البحث", "Save search"), Look::Plain, true, p).min_h(px(30.)).on_click(act(|| Act::Save)).into_any_element()
            })
        });

    let col = v_flex().w_full().flex_shrink_0().px_4().py_2().gap_2().border_b_1().border_color(p.divider).text_color(p.text).child(tabs);
    if showing {
        return col.child(saved_list(memory, p, &on)).into_any_element();
    }
    col.child(filters(f, memory, p, &on)).children(said(f, p, &on)).children(unread(f, p, &on)).into_any_element()
}

fn filters(f: &Facts, memory: &Memory, p: &Palette, on: &On) -> Div {
    let q = f.query.clone();
    let labelled = |name: &'static str, v: Option<&'static str>| v.map_or(name.to_string(), |v| format!("{name}: {v}"));
    let kind = {
        let (q, on) = (q.clone(), on.clone());
        filter("qs-kind", labelled(tr("النوع", "Type"), q.kind.map(kind_name)), q.kind.is_some(), p, move || {
            choices(&Kind::ALL, q.kind, kind_name, |kind| Query { kind, ..q.clone() }, &on)
        })
    };
    let when = {
        let (q, on) = (q.clone(), on.clone());
        filter("qs-when", labelled(tr("التاريخ", "Date"), q.when.map(when_name)), q.when.is_some(), p, move || {
            choices(&When::ALL, q.when, when_name, |when| Query { when, ..q.clone() }, &on)
        })
    };
    let size = {
        let (q, on) = (q.clone(), on.clone());
        filter("qs-size", labelled(tr("الحجم", "Size"), q.size.map(size_name)), q.size.is_some(), p, move || {
            choices(&Size::ALL, q.size, size_name, |size| Query { size, ..q.clone() }, &on)
        })
    };
    let place = {
        let (root, folder, on) = (f.root.clone(), memory.folder.clone(), on.clone());
        filter("qs-where", format!("{}: {}", tr("المكان", "Location"), where_name(&root)), false, p, move || {
            let mut places: Vec<PathBuf> = vec![PathBuf::new()];
            places.extend(folder.clone());
            if !places.contains(&root) {
                places.push(root.clone());
            }
            for d in rf_win::drives::list_drives() {
                if !d.no_media && !places.contains(&d.root) {
                    places.push(d.root);
                }
            }
            places
                .into_iter()
                .map(|to| {
                    let (on, checked) = (on.clone(), to == root);
                    let icon = if to.parent().is_some() { L::Folder } else { L::HardDrive };
                    Item::action(where_name(&to), MenuIcon::Lucide(icon), move |window, cx| on(Act::Place(to.clone()), window, cx)).checked(checked)
                })
                .collect()
        })
    };
    let clear = q.filtered().then(|| {
        let (on, q) = (on.clone(), q.without_filters());
        button("qs-clear", tr("امسح الفلاتر", "Clear filters"), Look::Link, true, p).min_h(px(28.)).px_2().on_click(move |_, window, cx| on(Act::Ask(q.clone()), window, cx))
    });
    // (with nothing but filters, clearing them would leave no search)
    h_flex().gap_2().items_center().flex_wrap().child(kind).child(when).child(size).child(place).children(clear.filter(|_| !f.query.words.is_empty()))
}

/// What the search is doing, or what it found.
fn said(f: &Facts, p: &Palette, on: &On) -> Option<Div> {
    let q = &f.query;
    let line = |a: String, b: &'static str| {
        h_flex()
            .gap_2()
            .items_center()
            .flex_wrap()
            .text_sm()
            .child(div().font_weight(FontWeight::MEDIUM).child(para(a)))
            .when(!b.is_empty(), |d| d.child(div().text_color(p.text_secondary).child(para(b))))
    };
    if f.loading {
        if !q.inside {
            return None;
        }
        let part = f.inside.total.filter(|n| *n > 0).map_or(0., |n| (f.inside.done as f32 / n as f32).clamp(0., 1.));
        let on = on.clone();
        return Some(
            v_flex()
                .gap_1p5()
                .child(
                    h_flex()
                        .gap_3()
                        .items_center()
                        .text_sm()
                        .child(div().font_weight(FontWeight::MEDIUM).child(para(tr("بنقرا جوه الملفات", "Reading inside files"))))
                        .child(div().text_color(p.text_secondary).child(para(progress(f.inside))))
                        .child(div().flex_1())
                        .child(button("qs-stop", tr("وقّف البحث", "Stop searching"), Look::Plain, true, p).min_h(px(28.)).on_click(move |_, window, cx| on(Act::Stop, window, cx))),
                )
                .child(div().w_full().h(px(3.)).rounded_full().bg(p.hover).child(div().h_full().rounded_full().bg(p.accent).w(relative(part)))),
        );
    }
    if f.count == 0 {
        return None;
    }
    let is_arabic = q.words.chars().any(|c| ('\u{0621}'..='\u{064A}').contains(&c));
    let mut out = if q.inside {
        let inside = counted(f.count, "نتيجة واحدة جوه الملفات", "نتيجتين جوه الملفات", "نتايج جوه الملفات", "نتيجة جوه الملفات", ("1 result inside files", "results inside files"));
        line(inside, tr("كل نتيجة معاها السطر ومكانه.", "Each result shows the line and where it is."))
    } else if f.root.as_os_str().is_empty() {
        line(results(f.count), tr("بحثنا بالاسم في كل الأقراص.", "Searched names on all drives."))
    } else {
        line(results(f.count), "")
    };
    if is_arabic && !q.exact {
        out = out.child(div().text_xs().text_color(p.text_secondary).child(para(tr(
            "الهمزات والتشكيل مش بيفرقوا. لو عايز نفس الحروف بالظبط، شغّل «مطابقة حرفية».",
            "In Arabic names, hamza and vowel marks don't matter. For exact letters, turn on \"Exact letters\".",
        ))));
    }
    Some(out)
}

fn unread(f: &Facts, p: &Palette, on: &On) -> Option<Div> {
    let s = f.inside;
    let n: usize = s.unread_count.values().sum();
    if n == 0 || !f.query.inside {
        return None;
    }
    let title = if arabic() {
        format!("{} ما قدرناش نقراها", counted(n, "ملف واحد", "ملفين", "ملفات", "ملف", ("", "")))
    } else {
        format!("We could not read {}", if n == 1 { "1 file".to_string() } else { format!("{} files", number(n)) })
    };
    let toggle = {
        let (on, open) = (on.clone(), s.show_unread);
        button("qs-unread", if open { tr("اقفلهم", "Hide them") } else { tr("شوفهم", "See them") }, Look::Link, true, p)
            .min_h(px(28.))
            .px_2()
            .on_click(move |_, window, cx| on(Act::ShowUnread(!open), window, cx))
    };
    let head = h_flex()
        .gap_2()
        .items_center()
        .text_sm()
        .child(Icon::new(L::TriangleAlert).size(px(15.)).flex_shrink_0().text_color(p.text_secondary))
        .child(div().flex_shrink_0().font_weight(FontWeight::MEDIUM).child(para(title)))
        .child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().text_color(p.text_secondary).child(para(reasons(s))))
        .child(toggle);
    let list = s.show_unread.then(|| {
        // (the rest is told by its count: a list of thousands helps nobody)
        const SHOWN: usize = 200;
        let more = n.saturating_sub(SHOWN.min(s.unread.len()));
        v_flex()
            .id("qs-unread-list")
            .max_h(px(220.))
            .overflow_y_scroll()
            .gap_1()
            .children(s.unread.iter().take(SHOWN).enumerate().map(|(i, (path, why))| {
                let (on, dir) = (on.clone(), path.clone());
                h_flex()
                    .gap_3()
                    .px_2()
                    .py_1()
                    .items_center()
                    .text_sm()
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(div().overflow_hidden().whitespace_nowrap().text_ellipsis().child(own(name_of(path))))
                            .child(div().text_xs().text_color(p.text_secondary).overflow_hidden().whitespace_nowrap().text_ellipsis().child(own(parent_of(path)))),
                    )
                    .child(div().flex_shrink_0().text_xs().text_color(p.text_secondary).child(para(reason(*why))))
                    .child(
                        button(("qs-unread-open", i), tr("افتح مكانه", "Open its folder"), Look::Link, true, p)
                            .min_h(px(28.))
                            .px_2()
                            .on_click(move |_, window, cx| on(Act::OpenFolder(dir.clone()), window, cx)),
                    )
            }))
            .when(more > 0, |d| d.child(div().px_2().text_xs().text_color(p.text_secondary).child(para(fill(tr("و{n} غيرهم", "and {n} more"), &[("{n}", &number(more))])))))
    });
    Some(v_flex().gap_1().child(head).children(list))
}

/// "مستندات · آخر شهر": a saved search's filters under its words.
fn summary(s: &Saved) -> String {
    let q = Query::parse(&s.query);
    let mut parts: Vec<String> = vec![if q.inside { tr("جوه الملفات", "Inside files") } else { tr("بالاسم", "By name") }.to_string()];
    parts.extend(q.kind.map(|k| kind_name(k).to_string()));
    parts.extend(q.when.map(|w| when_name(w).to_string()));
    parts.extend(q.size.map(|x| size_name(x).to_string()));
    parts.extend(q.exact.then(|| tr("مطابقة حرفية", "Exact letters").to_string()));
    parts.push(if s.root.as_os_str().is_empty() { where_name(&s.root) } else { s.root.display().to_string() });
    parts.join(" · ")
}

/// The name a saved search is shown by.
pub fn saved_name(s: &Saved) -> String {
    rf_core::qamra_query::shown(&s.query)
}

fn saved_list(memory: &mut Memory, p: &Palette, on: &On) -> Stateful<Div> {
    let list = memory.saved().list.clone();
    let empty = list.is_empty();
    v_flex()
        .id("qs-saved-list")
        .max_h(px(320.))
        .overflow_y_scroll()
        .gap_1()
        .children(list.into_iter().enumerate().map(|(i, s)| {
            let (run, forget) = (on.clone(), on.clone());
            let (s2, s3) = (s.clone(), s.clone());
            h_flex()
                .id(("qs-saved-row", i))
                .gap_3()
                .px_2()
                .py_1p5()
                .items_center()
                .rounded(theme::RADIUS_SM)
                .cursor_pointer()
                .tab_index(0)
                .hover(|d| d.bg(p.hover))
                .child(Icon::new(L::Search).size(px(15.)).flex_shrink_0().text_color(p.text_secondary))
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .child(div().text_sm().overflow_hidden().whitespace_nowrap().text_ellipsis().child(para(saved_name(&s))))
                        .child(div().text_xs().text_color(p.text_secondary).overflow_hidden().whitespace_nowrap().text_ellipsis().child(para(summary(&s)))),
                )
                .child(
                    button(("qs-saved-x", i), tr("امسحه", "Remove"), Look::Link, true, p).min_h(px(28.)).px_2().on_click(move |_, window, cx| {
                        cx.stop_propagation();
                        forget(Act::Forget(s3.clone()), window, cx);
                    }),
                )
                .on_click(move |_, window, cx| run(Act::Run(s2.clone()), window, cx))
        }))
        .when(empty, |d| {
            d.child(div().px_2().py_3().text_sm().text_color(p.text_secondary).child(para(tr(
                "مفيش بحث محفوظ. ابحث عن حاجة واضغط «احفظ البحث».",
                "No saved searches. Search for something and press \"Save search\".",
            ))))
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    // (the interface library has a `test` of its own, and `super::*` brings it in)
    use core::prelude::v1::test;

    #[test]
    fn numbers_in_threes() {
        assert_eq!([0, 12, 999, 1840, 5200, 1234567].map(number), ["0", "12", "999", "1,840", "5,200", "1,234,567"]);
    }

    #[test]
    fn the_place_stands_before_the_folder() {
        rf_core::qamra::set_arabic(false);
        let hit = |place| Hit { line: String::new(), place };
        assert_eq!(location("C:\\Work".into(), Some(&hit(Some(Place::Page(2))))), "page 2, C:\\Work");
        assert_eq!(location("C:\\Work".into(), Some(&hit(None))), "C:\\Work");
        assert_eq!(place(&Place::Inside("deck.pptx".into(), Some(Box::new(Place::Slide(6))))), "deck.pptx, slide 6");
    }
}
