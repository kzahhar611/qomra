//! Icons and themes (SC-91), and a company's own theme from its logo, its colours or a document (SC-07). The original look is the
//! default: nothing changes until the user applies something, and one press brings the original back. The work is `qamra_look`.

mod files;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use gpui_kit::assets::IconName as L;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use qamra_look::choice::{Before, Choice};
use qamra_look::color::Rgb;
use qamra_look::describe;
use qamra_look::file::{Company, EXTENSION};
use qamra_look::pack::{self, Logo, Pack};
use qamra_look::theme::{self as brand, Brand, Candidate, Fix, Proposal, READY, Source, Tones};
use rf_core::qamra::tr;

use self::files::{Got, Picture, Progress, SHOWN};
use super::cleaning::parts::{Look, button, check, head, page, row, sub, title, words};
use crate::folder_view::FolderView;
use crate::settings::{self, IconThemePref, Settings};
use crate::theme::{self, Palette};
use crate::qamra::text::{own, para};

const TILE_PX: u32 = 96;

/// The pictures of a pack or a company theme before it is applied, and those in use now.
#[derive(Default)]
struct Shown {
    now: Vec<Option<Picture>>,
    after: Vec<Option<Picture>>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Part {
    Gallery,
    Preview(Pack),
    /// A theme file that is damaged.
    Damaged,
    // a company's theme
    Give,
    Reading,
    Found,
    NoColors,
    Unreadable,
    Palettes,
    Theme,
    Saved,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum InUse {
    Original,
    Pack(Pack),
    Company,
}

/// The company theme being made.
#[derive(Default)]
struct Draft {
    logo: Option<Logo>,
    sources: Option<[Source; 3]>,
    /// The user has said that the logo is theirs to use.
    rights: bool,
}

pub(super) struct LookView {
    /// Shown inside the setup: without what belongs to the page alone.
    bare: bool,
    part: Part,
    choice: Choice,
    draft: Draft,
    name: Entity<InputState>,
    typed: Entity<InputState>,
    /// Main, accent, background.
    codes: [Entity<InputState>; 3],
    shown: Shown,
    /// The icons of the theme's preview.
    icons: Vec<Option<Picture>>,
    logo_picture: Option<Picture>,
    small: HashMap<&'static str, Picture>,
    progress: Arc<Progress>,
    /// Counts what was asked for: an answer about an earlier file is dropped.
    turn: u64,
    busy: bool,
    note: Option<String>,
    /// What was applied last, with the way back beside it.
    applied: Option<String>,
    _inputs: Vec<Subscription>,
}

pub(super) fn view(_folder: WeakEntity<FolderView>, window: &mut Window, cx: &mut App) -> AnyView {
    made(false, window, cx).into()
}

/// The icons and the company theme, for the setup (SC-06, SC-07).
pub(super) fn setup_view(window: &mut Window, cx: &mut App) -> Entity<LookView> {
    made(true, window, cx)
}

fn made(bare: bool, window: &mut Window, cx: &mut App) -> Entity<LookView> {
    cx.new(|cx: &mut Context<LookView>| {
        let mut input = |hint: &'static str| cx.new(|cx| InputState::new(window, cx).placeholder(hint));
        let name = input(tr("اسم الشركة", "Company name"));
        let typed = input(tr("اكتب الأكواد هنا", "Type the codes here"));
        let codes = [input("#1F6B4A"), input("#E0B050"), input("#F4F1E6")];
        let subs = [&name, &typed].into_iter().chain(&codes).map(|i| {
            cx.subscribe_in(i, window, |_, _, ev: &InputEvent, _, cx| {
                if let InputEvent::Change = ev {
                    cx.notify();
                }
            })
        });
        let subs = subs.collect();
        let v = LookView {
            bare,
            part: Part::Gallery,
            choice: Choice::default(),
            draft: Draft::default(),
            name,
            typed,
            codes,
            shown: Shown::default(),
            icons: Vec::new(),
            logo_picture: None,
            small: HashMap::new(),
            progress: Arc::default(),
            turn: 0,
            busy: false,
            note: None,
            applied: None,
            _inputs: subs,
        };
        cx.spawn(async move |this, cx| {
            let (choice, small) = cx
                .background_executor()
                .spawn(async move {
                    let small = pack::ALL.iter().filter_map(|p| Some((p.folder(), files::drawn(p.picture("places/folder")?, 72)?))).collect();
                    (files::load_choice(), small)
                })
                .await;
            let _ = this.update(cx, |v: &mut LookView, cx| {
                (v.choice, v.small) = (choice, small);
                cx.notify();
            });
        })
        .detach();
        v
    })
}

/// Tells the task manager which colours are in use, now and whenever the theme changes, wherever it was changed.
pub(crate) fn init(cx: &mut App) {
    fn told(cx: &mut App) {
        let folder = cx.global::<Settings>().theme_folder.clone();
        if cx.try_global::<Told>().is_none_or(|t| t.0 != folder) {
            cx.set_global(Told(folder.clone()));
            share(folder);
        }
    }
    told(cx);
    cx.observe_global::<Settings>(told).detach();
}

/// The theme's folder the task manager was last told of.
struct Told(String);
impl Global for Told {}

/// Writes the colours of the theme in `folder` for the task manager, off the interface thread. Of several asked for at once the last
/// one stays.
fn share(folder: String) {
    static ASKED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    static WRITING: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let mine = ASKED.fetch_add(1, Ordering::SeqCst) + 1;
    std::thread::spawn(move || {
        let _one = WRITING.lock().unwrap_or_else(|e| e.into_inner());
        if ASKED.load(Ordering::SeqCst) != mine {
            return;
        }
        let Some(dir) = settings::app_dir() else { return };
        // (only a company theme made here: Qomra's own look is built into the task manager)
        let theme = files::load_company(&folder).map(|(c, _)| brand::build(c.brand));
        if let Err(e) = qamra_look::shared::put(&dir, theme.as_ref()) {
            log::warn!("look: the task manager was not told of the theme: {e}");
        }
    });
}

impl Drop for LookView {
    fn drop(&mut self) {
        self.progress.stop.store(true, Ordering::Relaxed);
    }
}

fn icons_name(i: IconThemePref) -> &'static str {
    match i {
        IconThemePref::Windows => "windows",
        IconThemePref::Freedesktop => "freedesktop",
        IconThemePref::Legacy => "legacy",
    }
}

fn before_of(s: &Settings) -> Before {
    Before { icons: icons_name(s.icon_theme).into(), icon_pack: s.icon_theme_pack.clone(), theme_folder: s.theme_folder.clone() }
}

/// Puts icons and colours in place. The colours are read anew also when the folder is the one in use (it may have been saved again).
fn put(icons: IconThemePref, pack: String, theme_folder: String, cx: &mut App) {
    if cx.global::<Settings>().theme_folder != theme_folder || !theme_folder.is_empty() {
        crate::themes::set("");
        crate::theme_bundle::select(theme_folder.clone(), cx);
    }
    // (also when the folder is the same: the theme in it may have been saved again)
    share(theme_folder);
    settings::update(cx, |s| {
        s.icon_theme = icons;
        s.icon_theme_pack = pack;
    });
    crate::icon_theme::refresh_packs();
    crate::icon_theme::clear_caches();
    crate::image_cache::clear_for_pack_change(cx);
    // (also when the pack's name is the same: it may have been saved again)
    crate::app_icon::refresh(cx.global::<Settings>());
    cx.refresh_windows();
}

fn pack_name(p: Pack) -> &'static str {
    match p {
        Pack::Pharaonic => tr("فرعونية", "Pharaonic"),
        Pack::Business => tr("أعمال", "Business"),
        Pack::Kids => tr("أطفال", "Kids"),
        Pack::Qomra => tr("قمرة", "Qomra"),
        Pack::Simple => tr("بسيطة", "Simple"),
        Pack::Solid => tr("ملونة 3D", "Colour 3D"),
    }
}

fn pack_about(p: Pack) -> &'static str {
    match p {
        Pack::Pharaonic => tr("لازورد ودهب", "Lapis and gold"),
        Pack::Business => tr("هادية ومنظمة", "Calm and tidy"),
        Pack::Kids => tr("كل ملف شخصية", "Every file is a character"),
        Pack::Qomra => tr("كهرماني وحبر", "Amber and ink"),
        Pack::Simple => tr("خطوط بلون واحد", "Lines in one colour"),
        Pack::Solid => tr("مجسمة وألوانها زاهية", "Solid shapes, bright colours"),
    }
}

fn pack_preview(p: Pack) -> &'static str {
    match p {
        Pack::Pharaonic => tr("معاينة الحزمة الفرعونية", "Pharaonic pack preview"),
        Pack::Business => tr("معاينة حزمة الأعمال", "Business pack preview"),
        Pack::Kids => tr("معاينة حزمة الأطفال", "Kids pack preview"),
        Pack::Qomra => tr("معاينة حزمة قمرة", "Qomra pack preview"),
        Pack::Simple => tr("معاينة الحزمة البسيطة", "Simple pack preview"),
        Pack::Solid => tr("معاينة الحزمة الملونة", "Colour 3D pack preview"),
    }
}

fn pack_applied(p: Pack) -> &'static str {
    match p {
        Pack::Pharaonic => tr("الحزمة الفرعونية اتطبقت", "Pharaonic pack applied"),
        Pack::Business => tr("حزمة الأعمال اتطبقت", "Business pack applied"),
        Pack::Kids => tr("حزمة الأطفال اتطبقت", "Kids pack applied"),
        Pack::Qomra => tr("حزمة قمرة اتطبقت", "Qomra pack applied"),
        Pack::Simple => tr("الحزمة البسيطة اتطبقت", "Simple pack applied"),
        Pack::Solid => tr("الحزمة الملونة اتطبقت", "Colour 3D pack applied"),
    }
}

fn shown_name(i: usize) -> &'static str {
    match i {
        0 => tr("فولدر", "Folder"),
        1 => tr("المستندات", "Documents"),
        2 => tr("الصور", "Pictures"),
        3 => tr("مستند", "Word"),
        4 => tr("جدول", "Excel"),
        _ => tr("ملف مضغوط", "ZIP"),
    }
}

fn source_text(s: Source) -> String {
    match s {
        Source::Logo => tr("من اللوجو", "From the logo").into(),
        Source::Document => tr("من المستند", "From the document").into(),
        Source::DocumentPage(n) => tr("من المستند، صفحة {n}", "From the document, page {n}").replace("{n}", &n.to_string()),
        Source::Typed => tr("إنت كتبته", "You typed it").into(),
        Source::Ready => tr("من لوحة جاهزة", "From a ready palette").into(),
        Source::Made => tr("طلّعناه من اللون الأساسي", "Made from the main colour").into(),
    }
}

fn hsla(c: Rgb) -> Hsla {
    rgb(u32::from(c.0) << 16 | u32::from(c.1) << 8 | u32::from(c.2)).into()
}

fn fix_text(f: &Fix) -> String {
    tr("ظبطنا اللون {role} في الوضع {mode} من {a} لـ {b} عشان يتقري.", "We adjusted the {role} colour in {mode} mode, from {a} to {b}, so it can be read.")
        .replace("{role}", files::role_name(f.role))
        .replace("{mode}", if f.dark_mode { tr("الغامق", "dark") } else { tr("الفاتح", "light") })
        .replace("{a}", &format!("\u{2066}{}\u{2069}", f.from))
        .replace("{b}", &format!("\u{2066}{}\u{2069}", f.to))
}

fn picture(img: Option<&Picture>, size: f32, p: &Palette) -> AnyElement {
    match img {
        Some(i) => img_of(i, size),
        // (still being drawn, or Windows gave none)
        None => div().size(px(size)).flex_shrink_0().rounded(theme::RADIUS_SM).bg(p.hover).into_any_element(),
    }
}

fn img_of(i: &Picture, size: f32) -> AnyElement {
    gpui_kit::img(ImageSource::Render(i.clone())).size(px(size)).object_fit(ObjectFit::Contain).flex_shrink_0().into_any_element()
}

impl LookView {
    fn go(&mut self, part: Part, cx: &mut Context<Self>) {
        self.part = part;
        self.note = None;
        cx.notify();
    }

    /// The first page, where a look is chosen.
    pub(super) fn at_gallery(&self) -> bool {
        self.part == Part::Gallery
    }

    /// A company theme was made and is in use.
    pub(super) fn at_saved(&self) -> bool {
        self.part == Part::Saved
    }

    fn in_use(&self, cx: &App) -> InUse {
        let s = cx.global::<Settings>();
        if self.choice.company.as_ref().is_some_and(|c| *c == s.theme_folder) {
            return InUse::Company;
        }
        if s.icon_theme == IconThemePref::Freedesktop
            && let Some(p) = Pack::by_folder(&s.icon_theme_pack)
        {
            return InUse::Pack(p);
        }
        InUse::Original
    }

    /// Runs `job` off the interface thread. The buttons rest meanwhile; an answer to something older is dropped.
    fn job<T: Send + 'static>(&mut self, job: impl FnOnce() -> T + Send + 'static, then: impl FnOnce(&mut Self, T, &mut Window, &mut Context<Self>) + 'static, window: &mut Window, cx: &mut Context<Self>) {
        self.turn += 1;
        self.busy = true;
        let turn = self.turn;
        cx.spawn_in(window, async move |this, cx| {
            let out = cx.background_executor().spawn(async move { job() }).await;
            let _ = this.update_in(cx, |v, window, cx| {
                if v.turn == turn {
                    v.busy = false;
                    then(v, out, window, cx);
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    // -------------------------------------------------------- packs

    fn preview(&mut self, which: Pack, window: &mut Window, cx: &mut Context<Self>) {
        self.shown = Shown::default();
        self.applied = None;
        self.go(Part::Preview(which), cx);
        let s = cx.global::<Settings>();
        let pack = (s.icon_theme == IconThemePref::Freedesktop && !s.icon_theme_pack.is_empty()).then(|| s.icon_theme_pack.clone());
        self.job(
            move || Shown { now: files::now(pack, TILE_PX), after: SHOWN.iter().map(|(place, _)| which.picture(place).and_then(|s| files::drawn(s, TILE_PX))).collect() },
            |v, got, _, _| v.shown = got,
            window,
            cx,
        );
    }

    fn apply_pack(&mut self, which: Pack, window: &mut Window, cx: &mut Context<Self>) {
        let mut choice = self.choice.clone();
        choice.remember(before_of(cx.global::<Settings>()));
        let theme_folder = choice.before.as_ref().map(|b| b.theme_folder.clone()).unwrap_or_default();
        self.job(
            move || {
                // (the way back first: nothing is changed that could not be taken back)
                let ok = files::save_choice(&choice) && files::write_pack(which.folder(), &which.files());
                (ok, choice)
            },
            move |v, (ok, choice), _, cx| {
                if !ok {
                    v.note = Some(tr("الحزمة ما اتكتبتش على القرص. مفيش حاجة اتغيرت.", "The pack could not be written to the disk. Nothing has changed.").into());
                    return;
                }
                v.choice = choice;
                put(IconThemePref::Freedesktop, which.folder().into(), theme_folder, cx);
                v.go(Part::Gallery, cx);
                v.applied = Some(pack_applied(which).into());
            },
            window,
            cx,
        );
    }

    fn restore(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut choice = self.choice.clone();
        let back = choice.take_back();
        self.applied = None;
        // (Qomra's icons chosen in Settings, without this page: Windows' own are the original)
        let b = back.unwrap_or_else(|| Before { icons: "windows".into(), icon_pack: String::new(), theme_folder: cx.global::<Settings>().theme_folder.clone() });
        let icons = match b.icons.as_str() {
            "freedesktop" => IconThemePref::Freedesktop,
            "legacy" => IconThemePref::Legacy,
            _ => IconThemePref::Windows,
        };
        put(icons, b.icon_pack, b.theme_folder, cx);
        self.choice = choice.clone();
        self.go(Part::Gallery, cx);
        self.job(move || files::save_choice(&choice), |_, _, _, _| {}, window, cx);
    }

    // -------------------------------------------------------- a company's theme

    fn fill(&mut self, p: &Proposal, window: &mut Window, cx: &mut Context<Self>) {
        for (i, c) in self.codes.iter().zip([p.brand.main, p.brand.accent, p.brand.background]) {
            i.update(cx, |i, cx| i.set_value(c.to_string().to_uppercase(), window, cx));
        }
        self.draft.sources = Some(p.sources);
    }

    fn open(&mut self, path: PathBuf, import: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.progress.stop.store(true, Ordering::Relaxed);
        self.progress = Arc::default();
        self.applied = None;
        self.go(Part::Reading, cx);
        let progress = self.progress.clone();
        self.watch(cx);
        self.job(
            move || {
                let got = files::read(&path, &progress);
                let picture = match &got {
                    Got::Colors(_, Some(l)) | Got::Theme(_, Some(l)) => picture_of(l),
                    _ => None,
                };
                (got, picture)
            },
            move |v, (got, picture), window, cx| match got {
                Got::Stopped => {}
                // (only a theme file was asked for)
                Got::Colors(..) if import => v.part = Part::Damaged,
                Got::Colors(found, logo) => {
                    if logo.is_some() {
                        (v.draft.logo, v.logo_picture) = (logo, picture);
                    }
                    v.take(&found, window, cx);
                }
                Got::Theme(c, logo) => {
                    v.name.update(cx, |i, cx| i.set_value(c.name.clone(), window, cx));
                    let from = if logo.is_some() { Source::Logo } else { Source::Document };
                    v.draft = Draft { logo, sources: None, rights: false };
                    v.logo_picture = picture;
                    v.fill(&Proposal { brand: c.brand, sources: [from; 3] }, window, cx);
                    v.draft.sources = None;
                    v.show_theme(window, cx);
                }
                Got::Damaged => v.part = Part::Damaged,
                Got::Unreadable => v.part = if import { Part::Damaged } else { Part::Unreadable },
            },
            window,
            cx,
        );
    }

    /// Draws the page count while a document is read.
    fn watch(&self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(120)).await;
                let more = this.update(cx, |v, cx| {
                    cx.notify();
                    v.part == Part::Reading
                });
                if !more.unwrap_or(false) {
                    return;
                }
            }
        })
        .detach();
    }

    fn take(&mut self, found: &[Candidate], window: &mut Window, cx: &mut Context<Self>) {
        match brand::propose(found) {
            Some(p) => {
                self.fill(&p, window, cx);
                self.go(Part::Found, cx);
            }
            None => self.go(Part::NoColors, cx),
        }
    }

    fn cancel_reading(&mut self, cx: &mut Context<Self>) {
        self.progress.stop.store(true, Ordering::Relaxed);
        self.turn += 1;
        self.busy = false;
        self.go(Part::Give, cx);
    }

    fn typed_colors(&self, cx: &App) -> Vec<Candidate> {
        describe::colors(self.typed.read(cx).value().as_ref(), 12).into_iter().map(|m| Candidate { color: m.color, source: Source::Typed, role: m.role }).collect()
    }

    fn use_typed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let found = self.typed_colors(cx);
        self.take(&found, window, cx);
    }

    fn brand(&self, cx: &App) -> Option<Brand> {
        let read = |i: &Entity<InputState>| {
            let v = i.read(cx).value();
            Rgb::parse(v.as_ref()).or_else(|| describe::colors(v.as_ref(), 1).first().map(|m| m.color))
        };
        Some(Brand { main: read(&self.codes[0])?, accent: read(&self.codes[1])?, background: read(&self.codes[2])? })
    }

    fn company(&self, cx: &App) -> Option<Company> {
        Some(Company { name: brand::clean_name(self.name.read(cx).value().as_ref())?, brand: self.brand(cx)?, logo_png: self.draft.logo.as_ref().map(|l| l.png.clone()) })
    }

    /// What still stands between the user and the preview.
    fn missing(&self, cx: &App) -> Option<&'static str> {
        if brand::clean_name(self.name.read(cx).value().as_ref()).is_none() {
            return Some(tr("اكتب اسم للثيم (لحد 60 حرف).", "Give the theme a name (up to 60 characters)."));
        }
        if self.brand(cx).is_none() {
            return Some(tr("فيه لون كوده مش مظبوط. اكتبه زي \u{2066}#1F6B4A\u{2069}.", "One of the colour codes is not right. Write it like #1F6B4A."));
        }
        (self.draft.logo.is_some() && !self.draft.rights).then(|| tr("أكّد إن اللوجو من حقك تستخدمه.", "Confirm that you may use the logo."))
    }

    fn show_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(b) = self.brand(cx) else { return };
        let logo = self.draft.logo.clone();
        self.icons = Vec::new();
        self.go(Part::Theme, cx);
        self.job(
            move || {
                ["places/folder", "places/folder-documents", "places/user-home", "mimetypes/x-office-document"]
                    .map(|n| pack::company_picture(n, b, logo.as_ref()).and_then(|s| files::drawn(&s, TILE_PX)))
                    .to_vec()
            },
            |v, got, _, _| v.icons = got,
            window,
            cx,
        );
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(c) = self.company(cx) else { return };
        let logo = self.draft.logo.clone();
        let mut choice = self.choice.clone();
        choice.remember(before_of(cx.global::<Settings>()));
        self.job(
            move || {
                let id = files::save_company(&c, logo.as_ref())?;
                choice.company = Some(id.clone());
                choice.company_name = Some(c.name.clone());
                files::save_choice(&choice).then_some((id, choice, c.name))
            },
            |v, got, _, cx| match got {
                Some((id, choice, name)) => {
                    v.choice = choice;
                    put(IconThemePref::Freedesktop, brand::pack_name(&name), id, cx);
                    v.go(Part::Saved, cx);
                }
                None => v.note = Some(tr("الثيم ما اتحفظش على القرص. شكلك الحالي زي ما هو.", "The theme could not be saved to the disk. Your current look is unchanged.").into()),
            },
            window,
            cx,
        );
    }

    /// Opens the saved company theme: to change it, or (`apply`) to use it again.
    fn reopen(&mut self, apply: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.choice.company.clone() else { return };
        self.job(
            move || {
                let got = files::load_company(&id);
                let picture = got.as_ref().and_then(|(_, l)| l.as_ref()).and_then(picture_of);
                (got, picture)
            },
            move |v, (got, picture), window, cx| {
                let Some((c, logo)) = got else {
                    v.part = Part::Damaged;
                    return;
                };
                v.name.update(cx, |i, cx| i.set_value(c.name.clone(), window, cx));
                // (they said so when they made it)
                v.draft = Draft { rights: logo.is_some(), logo, sources: None };
                v.logo_picture = picture;
                v.fill(&Proposal { brand: c.brand, sources: [Source::Typed; 3] }, window, cx);
                v.draft.sources = None;
                if apply {
                    v.save(window, cx);
                } else {
                    v.go(Part::Found, cx);
                }
            },
            window,
            cx,
        );
    }

    fn export(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.choice.company.clone() else { return };
        let default = format!("{}.{EXTENSION}", self.choice.company_name.as_deref().map(plain_file_name).unwrap_or_else(|| "company".into()));
        ask_save(default, window, cx, move |v, path, window, cx| {
            v.job(
                move || files::load_company(&id).is_some_and(|(c, _)| files::export(&c, &path)),
                |v, ok, _, _| {
                    v.note = Some(
                        if ok { tr("ملف الثيم اتصدّر.", "The theme file was exported.") } else { tr("الملف ما اتكتبش. جرّب مكان تاني.", "The file could not be written. Try another place.") }.into(),
                    )
                },
                window,
                cx,
            )
        });
    }

    fn give_again(&mut self, cx: &mut Context<Self>) {
        self.go(Part::Give, cx);
    }

    // -------------------------------------------------------- the gallery

    /// A card of the gallery.
    #[allow(clippy::too_many_arguments)]
    fn choice_card(&self, id: &'static str, name: &'static str, about: &'static str, art: Option<AnyElement>, on: bool, p: &Palette, cx: &mut Context<Self>, run: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static) -> AnyElement {
        let free = !self.busy;
        let radio = div()
            .size(px(18.))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .border_1()
            .border_color(if on { p.accent } else { p.text_tertiary })
            .when(on, |d| d.child(div().size(px(10.)).rounded_full().bg(p.accent)));
        h_flex()
            .id(id)
            .w(px(if self.bare { 304. } else { 258. }))
            .min_h(px(84.))
            .px_3()
            .py_3()
            .gap_3()
            .items_center()
            .rounded(theme::RADIUS_SM)
            .bg(if on { p.selection } else { p.card_bg })
            .border_1()
            .border_color(if on { p.accent } else { p.border })
            .when(free, |d| d.cursor_pointer().tab_index(0).hover(|s| s.border_color(p.accent)).on_click(cx.listener(move |v, _, w, cx| run(v, w, cx))))
            .children(art)
            .child(words(name, about, p))
            .child(radio)
            .into_any_element()
    }

    fn gallery(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let now = self.in_use(cx);
        let mut cards = h_flex().w_full().flex_wrap().gap_3();
        cards = cards.child(self.choice_card(
            "lk-original",
            tr("سيب كل حاجة زي ما هي", "Keep everything as it is"),
            if self.bare { tr("أيقونات Windows الأصلية", "Original Windows icons") } else { tr("أيقونات Windows وشكل قمرة العادي", "Windows icons and the normal look") },
            None,
            now == InUse::Original,
            p,
            cx,
            move |v, w, cx| {
                if v.in_use(cx) != InUse::Original {
                    v.restore(w, cx)
                }
            },
        ));
        for which in pack::ALL {
            let art = self.small.get(which.folder()).map(|i| img_of(i, 36.));
            let id = match which {
                Pack::Pharaonic => "lk-pharaonic",
                Pack::Business => "lk-business",
                Pack::Kids => "lk-kids",
                Pack::Qomra => "lk-qamra",
                Pack::Simple => "lk-simple",
                Pack::Solid => "lk-3d",
            };
            cards = cards.child(self.choice_card(id, pack_name(which), pack_about(which), art, now == InUse::Pack(which), p, cx, move |v, w, cx| v.preview(which, w, cx)));
        }
        let has = self.choice.company.is_some();
        cards = cards.child(self.choice_card(
            "lk-company",
            tr("ثيم شركتي", "My company theme"),
            tr("لوجو أو ألوان أو مستند", "Logo, colours or document"),
            Some(Icon::new(L::Building2).size(px(28.)).text_color(p.text_secondary).into_any_element()),
            now == InUse::Company,
            p,
            cx,
            move |v, _, cx| v.go(if has { Part::Saved } else { Part::Give }, cx),
        ));
        let link = button("lk-more", tr("اللغة والألوان والحركة", "Language, mode and motion"), Look::Link, true, p).on_click(|_, _, cx| {
            crate::settings_view::open_page(crate::settings_view::Page::Appearance, cx);
            crate::workspace::show_settings(cx);
        });
        v_flex()
            .gap_4()
            .child(h_flex().w_full().items_center().justify_between().gap_3().child(title(tr("الأيقونات", "Icons"), p)).when(!self.bare, |d| d.child(link)))
            .child(cards)
            .when(!self.bare, |d| {
                d.child(row().child(
                    button("lk-import", tr("استورد ثيم من ملف", "Import a theme file"), Look::Plain, !self.busy, p)
                        .when(!self.busy, |d| d.on_click(cx.listener(|_, _, w, cx| ask_open(true, w, cx)))),
                ))
            })
            .children(self.applied.clone().map(|text| {
                h_flex()
                    .w_full()
                    .gap_3()
                    .px_4()
                    .py_3()
                    .items_center()
                    .rounded(theme::RADIUS_SM)
                    .bg(p.card_bg)
                    .border_1()
                    .border_color(p.accent)
                    .child(Icon::new(L::Check).size(px(18.)).text_color(p.accent))
                    .child(div().flex_1().text_sm().child(para(text)))
                    .child(button("lk-undo", tr("ارجع للأصل", "Go back"), Look::Link, true, p).on_click(cx.listener(|v, _, w, cx| v.restore(w, cx))))
            }))
    }

    fn pack_page(&self, which: Pack, p: &Palette, cx: &mut Context<Self>) -> Div {
        let tiles = |label: &'static str, all: &[Option<Picture>]| {
            let mut out = h_flex().flex_wrap().gap_2();
            for i in 0..SHOWN.len() {
                out = out.child(
                    v_flex()
                        .w(px(104.))
                        .py_3()
                        .gap_2()
                        .items_center()
                        .rounded(theme::RADIUS_SM)
                        .bg(p.hover)
                        .child(picture(all.get(i).and_then(Option::as_ref), 48., p))
                        .child(div().text_xs().text_color(p.text_secondary).child(own(shown_name(i)))),
                );
            }
            v_flex()
                .flex_1()
                .min_w(px(340.))
                .gap_3()
                .p_4()
                .rounded(theme::RADIUS_SM)
                .bg(p.card_bg)
                .border_1()
                .border_color(p.border)
                .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child(para(label)))
                .child(out)
        };
        let free = !self.busy;
        v_flex()
            .gap_4()
            .child(head(pack_preview(which), tr("لسه ما اتطبقتش.", "Not applied yet."), p))
            .child(h_flex().w_full().flex_wrap().items_start().gap_3().child(tiles(tr("دلوقتي", "Now"), &self.shown.now)).child(tiles(tr("بعد التطبيق", "After applying"), &self.shown.after)))
            .child(sub(tr("الأنواع اللي مش في الحزمة بتفضل بأيقونات Windows.", "Kinds that are not in the pack keep their Windows icons."), p))
            .child(
                row()
                    .child(button("lk-apply", tr("طبّق الحزمة", "Apply pack"), Look::Primary, free, p).when(free, |d| d.on_click(cx.listener(move |v, _, w, cx| v.apply_pack(which, w, cx)))))
                    .child(button("lk-back", tr("رجوع", "Back"), Look::Plain, true, p).on_click(cx.listener(|v, _, _, cx| v.go(Part::Gallery, cx)))),
            )
    }

    fn damaged(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        v_flex()
            .gap_4()
            .child(head(tr("ملف الثيم تالف", "The theme file is damaged"), tr("شكلك الحالي زي ما هو، ومفيش حاجة اتغيرت.", "Your current look is unchanged."), p))
            .child(
                row()
                    .child(button("lk-other", tr("اختار ملف تاني", "Choose another file"), Look::Primary, true, p).on_click(cx.listener(|_, _, w, cx| ask_open(true, w, cx))))
                    .child(button("lk-back", tr("رجوع", "Back"), Look::Plain, true, p).on_click(cx.listener(|v, _, _, cx| v.go(Part::Gallery, cx)))),
            )
    }

    // -------------------------------------------------------- the company's pages

    fn rights(&self, p: &Palette, cx: &mut Context<Self>) -> Stateful<Div> {
        h_flex()
            .id("lk-rights")
            .gap_2()
            .items_center()
            .cursor_pointer()
            .tab_index(0)
            .child(check(self.draft.rights, p))
            .child(div().text_sm().child(para(tr("من حقي أستخدم اللوجو ده", "I have the right to use this logo"))))
            .on_click(cx.listener(|v, _, _, cx| {
                v.draft.rights = !v.draft.rights;
                cx.notify();
            }))
    }

    fn keep_original(&self, p: &Palette, cx: &mut Context<Self>) -> Stateful<Div> {
        button("lk-keep", tr("سيب الشكل زي ما هو", "Keep the original look"), Look::Link, true, p).on_click(cx.listener(|v, _, _, cx| {
            v.draft = Draft::default();
            v.logo_picture = None;
            v.go(Part::Gallery, cx);
        }))
    }

    fn give(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let some = !self.typed_colors(cx).is_empty();
        let empty = self.typed.read(cx).value().trim().is_empty();
        let drop_box = v_flex()
            .w_full()
            .py_6()
            .gap_2()
            .items_center()
            .rounded(theme::RADIUS_SM)
            .border_1()
            .border_dashed()
            .border_color(p.border)
            .bg(p.card_bg)
            .child(Icon::new(L::Upload).size(px(24.)).text_color(p.text_secondary))
            .child(div().text_sm().font_weight(FontWeight::MEDIUM).child(para(tr("اسحب ملف هنا", "Drop a file here"))))
            .child(div().text_xs().text_color(p.text_secondary).child(para(tr("لوجو SVG أو PNG، أو مستند PDF أو Word أو PowerPoint.", "SVG or PNG logo, or a PDF, Word or PowerPoint document."))))
            .child(button("lk-file", tr("اختار ملف", "Choose a file"), Look::Plain, true, p).on_click(cx.listener(|_, _, w, cx| ask_open(false, w, cx))));
        v_flex()
            .gap_4()
            .child(head(
                tr("هوية شركتك على قمرة", "Your brand on Qomra"),
                tr("لوجو أو ألوان أو مستند الهوية. واحد منهم كفاية، وكله بيفضل على جهازك.", "A logo, colours or a brand document. One is enough, and it all stays on your PC."),
                p,
            ))
            .child(drop_box)
            .child(
                v_flex()
                    .gap_2()
                    .child(div().text_sm().font_weight(FontWeight::MEDIUM).child(para(tr("أو اكتب ألوانك", "Or type your colours"))))
                    .child(crate::prompt::text_box(&self.typed, false, None, if !empty && !some { p.danger } else { p.border }, p))
                    .child(div().text_xs().text_color(p.text_secondary).child(para(if !empty && !some {
                        tr("ملقيناش لون في اللي كتبته.", "We found no colour in what you typed.")
                    } else {
                        tr("زي \u{2066}#1F6B4A\u{2069}، أو RGB أو CMYK، أو وصف زي: كحلي ودهبي", "For example #1F6B4A, or RGB or CMYK, or words like: navy and gold")
                    }))),
            )
            .child(row().child(button("lk-ready", tr("اختار من لوحات جاهزة", "Pick a ready palette"), Look::Link, true, p).on_click(cx.listener(|v, _, _, cx| v.go(Part::Palettes, cx)))))
            .child(self.rights(p, cx))
            .child(
                row()
                    .child(button("lk-next", tr("كمّل", "Continue"), Look::Primary, some, p).when(some, |d| d.on_click(cx.listener(|v, _, w, cx| v.use_typed(w, cx)))))
                    .child(button("lk-back", tr("رجوع", "Back"), Look::Plain, true, p).on_click(cx.listener(|v, _, _, cx| v.go(Part::Gallery, cx))))
                    .child(self.keep_original(p, cx)),
            )
    }

    fn reading(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let (at, of) = (self.progress.page.load(Ordering::Relaxed), self.progress.of.load(Ordering::Relaxed));
        let mut out = v_flex().gap_4().child(head(
            tr("بنقرا الملف", "Reading your file"),
            tr("بندوّر على الألوان واللوجو. الملف ما بيخرجش من جهازك.", "Looking for colours and a logo. The file never leaves your PC."),
            p,
        ));
        if of > 0 {
            out = out
                .child(div().w_full().h(px(6.)).rounded_full().bg(p.hover).child(div().h_full().rounded_full().bg(p.accent).w(relative(at as f32 / of as f32))))
                .child(sub(tr("صفحة {a} من {b}", "Page {a} of {b}").replace("{a}", &at.to_string()).replace("{b}", &of.to_string()), p));
        }
        out.child(row().child(button("lk-cancel", tr("إلغاء", "Cancel"), Look::Plain, true, p).on_click(cx.listener(|v, _, _, cx| v.cancel_reading(cx)))))
    }

    fn found(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let names = [tr("الأساسي", "Main"), tr("المميز", "Accent"), tr("الخلفية", "Background")];
        let mut colors = h_flex().w_full().flex_wrap().gap_3();
        for (i, name) in names.into_iter().enumerate() {
            let v = self.codes[i].read(cx).value();
            let c = Rgb::parse(v.as_ref()).or_else(|| describe::colors(v.as_ref(), 1).first().map(|m| m.color));
            colors = colors.child(
                v_flex()
                    .w(px(250.))
                    .gap_2()
                    .p_3()
                    .rounded(theme::RADIUS_SM)
                    .bg(p.card_bg)
                    .border_1()
                    .border_color(p.border)
                    .child(div().w_full().h(px(56.)).rounded(theme::RADIUS_SM).border_1().border_color(p.border).when_some(c, |d, c| d.bg(hsla(c))))
                    .child(div().text_sm().font_weight(FontWeight::MEDIUM).child(para(name)))
                    .child(crate::prompt::text_box(&self.codes[i], false, None, if c.is_none() { p.danger } else { p.border }, p))
                    .children(self.draft.sources.map(|s| div().text_xs().text_color(p.text_secondary).child(para(source_text(s[i]))))),
            );
        }
        let missing = self.missing(cx);
        let ok = missing.is_none() && !self.busy;
        let heading = if self.draft.sources.is_some() { tr("لقينا ألوانك", "We found your colours") } else { tr("ألوان شركتك", "Your company's colours") };
        v_flex()
            .gap_4()
            .child(head(heading, tr("راجعهم وعدّل اللي محتاج يتغير.", "Check them and change anything that looks off."), p))
            .child(
                v_flex()
                    .gap_2()
                    .child(div().text_sm().font_weight(FontWeight::MEDIUM).child(para(tr("اسم الثيم", "Theme name"))))
                    .child(crate::prompt::text_box(&self.name, false, None, p.border, p)),
            )
            .child(colors)
            .children(self.draft.logo.as_ref().map(|l| {
                let k = f32::min(120. / l.width.max(1) as f32, 48. / l.height.max(1) as f32);
                h_flex()
                    .gap_3()
                    .items_center()
                    .children(self.logo_picture.as_ref().map(|i| gpui_kit::img(ImageSource::Render(i.clone())).w(px(l.width as f32 * k)).h(px(l.height as f32 * k)).flex_shrink_0()))
                    .child(button("lk-nologo", tr("شيل اللوجو", "Remove the logo"), Look::Link, true, p).on_click(cx.listener(|v, _, _, cx| {
                        v.draft.logo = None;
                        v.logo_picture = None;
                        cx.notify();
                    })))
            }))
            .when(self.draft.logo.is_some(), |d| d.child(self.rights(p, cx)))
            .children(missing.map(|m| sub(m, p)))
            .child(
                row()
                    .child(button("lk-see", tr("شوف المعاينة", "See the preview"), Look::Primary, ok, p).when(ok, |d| d.on_click(cx.listener(|v, _, w, cx| v.show_theme(w, cx)))))
                    .child(button("lk-back", tr("رجوع", "Back"), Look::Plain, true, p).on_click(cx.listener(|v, _, _, cx| v.give_again(cx))))
                    .child(self.keep_original(p, cx)),
            )
    }

    fn failed(&self, heads: [&'static str; 2], what: [&'static str; 2], colors: bool, p: &Palette, cx: &mut Context<Self>) -> Div {
        let mut actions = row();
        if colors {
            actions = actions
                .child(button("lk-type", tr("اكتب الألوان", "Type the colours"), Look::Primary, true, p).on_click(cx.listener(|v, _, _, cx| v.give_again(cx))))
                .child(button("lk-ready", tr("اختار لوحة جاهزة", "Pick a ready palette"), Look::Plain, true, p).on_click(cx.listener(|v, _, _, cx| v.go(Part::Palettes, cx))));
        } else {
            actions = actions
                .child(button("lk-other", tr("اختار ملف تاني", "Choose another file"), Look::Primary, true, p).on_click(cx.listener(|_, _, w, cx| ask_open(false, w, cx))))
                .child(button("lk-back", tr("رجوع", "Back"), Look::Plain, true, p).on_click(cx.listener(|v, _, _, cx| v.give_again(cx))));
        }
        v_flex()
            .gap_4()
            .child(head(heads[0], heads[1], p))
            .child(
                h_flex()
                    .w_full()
                    .gap_3()
                    .p_4()
                    .items_center()
                    .rounded(theme::RADIUS_SM)
                    .bg(p.card_bg)
                    .border_1()
                    .border_color(p.border)
                    .child(Icon::new(L::Info).size(px(20.)).text_color(p.text_secondary))
                    .child(words(what[0], what[1], p)),
            )
            .child(actions.child(self.keep_original(p, cx)))
    }

    fn palettes(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let names = [
            (tr("أخضر ودهبي", "Green and gold"), tr("هادية وواثقة", "Calm and confident")),
            (tr("أزرق البحر", "Sea blue"), tr("منعشة وهادية", "Fresh and quiet")),
            (tr("عنابي ورملي", "Maroon and sand"), tr("دافية وراقية", "Warm and refined")),
        ];
        let mut cards = h_flex().w_full().flex_wrap().gap_3();
        for (i, (b, (name, about))) in READY.into_iter().zip(names).enumerate() {
            cards = cards.child(
                v_flex()
                    .id(("lk-pal", i))
                    .w(px(250.))
                    .gap_3()
                    .p_3()
                    .rounded(theme::RADIUS_SM)
                    .bg(p.card_bg)
                    .border_1()
                    .border_color(p.border)
                    .cursor_pointer()
                    .tab_index(0)
                    .hover(|s| s.border_color(p.accent))
                    .child(h_flex().w_full().h(px(56.)).rounded(theme::RADIUS_SM).overflow_hidden().border_1().border_color(p.border).children([b.main, b.accent, b.background].map(|c| div().flex_1().h_full().bg(hsla(c)))))
                    .child(words(name, about, p))
                    .on_click(cx.listener(move |v, _, w, cx| {
                        v.fill(&Proposal { brand: b, sources: [Source::Ready; 3] }, w, cx);
                        v.go(Part::Found, cx);
                    })),
            );
        }
        v_flex()
            .gap_4()
            .child(head(tr("اختار لوحة قريبة منك", "Pick a palette close to yours"), tr("تقدر تعدّل أي لون في الخطوة الجاية.", "You can change any colour in the next step."), p))
            .child(cards)
            .child(row().child(button("lk-back", tr("رجوع", "Back"), Look::Plain, true, p).on_click(cx.listener(|v, _, _, cx| v.give_again(cx)))))
    }

    fn mode(&self, t: &Tones, name: &'static str, p: &Palette) -> Div {
        v_flex()
            .flex_1()
            .min_w(px(340.))
            .gap_3()
            .p_4()
            .rounded(theme::RADIUS_SM)
            .bg(hsla(t.window))
            .border_1()
            .border_color(hsla(t.line))
            .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).text_color(hsla(t.text)).child(para(name)))
            .child(h_flex().w_full().gap_3().p_3().rounded(theme::RADIUS_SM).bg(hsla(t.surface)).children((0..4).map(|i| picture(self.icons.get(i).and_then(Option::as_ref), 48., p))))
            .child(div().text_sm().text_color(hsla(t.text2)).child(para(tr("كلام عادي على خلفية الثيم", "Normal text on the theme's background"))))
            .child(
                h_flex().child(
                    div()
                        .px_4()
                        .py_2()
                        .rounded(theme::RADIUS_SM)
                        .bg(hsla(t.accent))
                        .text_sm()
                        .text_color(hsla(t.on_accent))
                        .child(para(tr("زرار بلون الشركة", "Button in your colour"))),
                ),
            )
    }

    fn theme_page(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let Some(b) = self.brand(cx) else { return self.found(p, cx) };
        let t = brand::build(b);
        let good = brand::all_readable(&t);
        let missing = self.missing(cx);
        let ok = missing.is_none() && !self.busy;
        let fixes: Vec<Div> = t.fixes.iter().map(|f| div().text_xs().text_color(p.text_secondary).child(para(fix_text(f)))).collect();
        v_flex()
            .gap_4()
            .child(head(tr("كده هيبقى شكل قمرة", "This is how Qomra will look"), tr("مفيش حاجة اتحفظت لسه.", "Nothing is saved yet."), p))
            .child(h_flex().w_full().flex_wrap().items_start().gap_3().child(self.mode(&t.light, tr("فاتح", "Light"), p)).child(self.mode(&t.dark, tr("غامق", "Dark"), p)))
            .when(good, |d| {
                d.child(
                    h_flex()
                        .w_full()
                        .gap_3()
                        .px_4()
                        .py_3()
                        .items_center()
                        .rounded(theme::RADIUS_SM)
                        .bg(p.card_bg)
                        .border_1()
                        .border_color(p.border)
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .gap_1()
                                .child(div().text_sm().font_weight(FontWeight::MEDIUM).child(para(tr("الكلام مقروء على كل الألوان", "Text is readable on every colour"))))
                                .children(fixes),
                        )
                        .child(super::cleaning::parts::badge(tr("تمام", "Good"), false, p)),
                )
            })
            .when(self.draft.logo.is_some() && !self.draft.rights, |d| d.child(self.rights(p, cx)))
            .children(missing.map(|m| sub(m, p)))
            .child(
                row()
                    .child(button("lk-save", tr("احفظ الثيم", "Save the theme"), Look::Primary, ok, p).when(ok, |d| d.on_click(cx.listener(|v, _, w, cx| v.save(w, cx)))))
                    .child(button("lk-edit", tr("عدّل الألوان", "Edit colours"), Look::Plain, true, p).on_click(cx.listener(|v, _, _, cx| v.go(Part::Found, cx))))
                    .child(self.keep_original(p, cx)),
            )
    }

    fn saved(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let on = self.in_use(cx) == InUse::Company;
        let free = !self.busy;
        let name = self.choice.company_name.clone().unwrap_or_default();
        let mut actions = row();
        if !on {
            actions = actions.child(button("lk-use", tr("استخدمه", "Use it"), Look::Primary, free, p).when(free, |d| d.on_click(cx.listener(|v, _, w, cx| v.reopen(true, w, cx)))));
        }
        actions = actions
            .child(button("lk-export", tr("صدّر الثيم", "Export theme"), if on { Look::Primary } else { Look::Plain }, free, p).when(free, |d| d.on_click(cx.listener(|v, _, w, cx| v.export(w, cx)))))
            .child(button("lk-edit", tr("عدّل الثيم", "Edit the theme"), Look::Plain, free, p).when(free, |d| d.on_click(cx.listener(|v, _, w, cx| v.reopen(false, w, cx)))));
        if on {
            actions = actions.child(button("lk-restore", tr("رجّع الأصل", "Restore the original"), Look::Plain, free, p).when(free, |d| d.on_click(cx.listener(|v, _, w, cx| v.restore(w, cx)))));
        }
        actions = actions
            .child(button("lk-new", tr("اعمل ثيم جديد", "Make a new theme"), Look::Link, true, p).on_click(cx.listener(|v, _, _, cx| {
                v.draft = Draft::default();
                v.logo_picture = None;
                v.go(Part::Give, cx);
            })))
            .child(button("lk-back", tr("رجوع", "Back"), Look::Link, true, p).on_click(cx.listener(|v, _, _, cx| v.go(Part::Gallery, cx))));
        v_flex()
            .gap_4()
            .child(head(
                tr("ثيم شركتك جاهز", "Your company theme is ready"),
                tr("عندك أجهزة تانية؟ صدّر الثيم في ملف واحد وافتحه عليها.", "More PCs? Export the theme as one file and open it there."),
                p,
            ))
            .child(
                h_flex()
                    .w_full()
                    .gap_3()
                    .px_4()
                    .py_3()
                    .items_center()
                    .rounded(theme::RADIUS_SM)
                    .bg(p.card_bg)
                    .border_1()
                    .border_color(p.border)
                    .child(Icon::new(L::Check).size(px(18.)).text_color(p.accent))
                    .child(words(
                        if name.is_empty() { tr("الثيم اتحفظ", "Theme saved").to_string() } else { format!("{} · {name}", tr("الثيم اتحفظ", "Theme saved")) },
                        if on { tr("تقدر ترجع للأصل من هنا في أي وقت", "You can go back to the original from here any time") } else { tr("مش مستخدم دلوقتي", "Not in use now") },
                        p,
                    ))
                    .child(super::cleaning::parts::badge(tr("محفوظ", "Saved"), false, p)),
            )
            .child(actions)
    }
}

fn picture_of(l: &Logo) -> Option<Picture> {
    let mut img = image::load_from_memory_with_format(&l.png, image::ImageFormat::Png).ok()?.into_rgba8();
    crate::icon_theme::to_bgra(img.as_mut());
    Some(Arc::new(RenderImage::new(vec![image::Frame::new(img)])))
}

/// A name Windows takes for a file.
fn plain_file_name(name: &str) -> String {
    let n: String = name.chars().map(|c| if r#"<>:"/\|?*"#.contains(c) || c.is_control() { ' ' } else { c }).collect();
    let n = n.trim().trim_end_matches('.').trim();
    if n.is_empty() { "company".into() } else { n.to_string() }
}

fn ask_open(import: bool, window: &mut Window, cx: &mut Context<LookView>) {
    #[cfg(windows)]
    {
        let (tx, rx) = futures::channel::oneshot::channel();
        rf_win::sta::run(move |owner| {
            use rf_win::dialogs::{Pick, pick};
            let only = format!("*.{EXTENSION}");
            let any = format!("*.svg;*.png;*.pdf;*.docx;*.pptx;{only}");
            let theme = tr("ثيم قمرة", "Qomra theme");
            let brand = tr("لوجو أو مستند أو ثيم", "Logo, document or theme");
            let title = if import { tr("استورد ثيم من ملف", "Import a theme file") } else { tr("اختار ملف", "Choose a file") };
            let _ = tx.send(pick(owner, title, Pick::File { filters: &[if import { (theme, &*only) } else { (brand, &*any) }] }));
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Some(path)) = rx.await else { return };
            let _ = this.update_in(cx, |v, w, cx| v.open(path, import, w, cx));
        })
        .detach();
    }
    #[cfg(not(windows))]
    let _ = (import, window, cx);
}

fn ask_save(name: String, window: &mut Window, cx: &mut Context<LookView>, then: impl FnOnce(&mut LookView, PathBuf, &mut Window, &mut Context<LookView>) + 'static) {
    #[cfg(windows)]
    {
        let (tx, rx) = futures::channel::oneshot::channel();
        rf_win::sta::run(move |owner| {
            use rf_win::dialogs::{Pick, pick};
            let only = format!("*.{EXTENSION}");
            let _ = tx.send(pick(owner, tr("صدّر الثيم", "Export theme"), Pick::Save { filters: &[(tr("ثيم قمرة", "Qomra theme"), &only)], default_name: &name }));
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Some(path)) = rx.await else { return };
            let _ = this.update_in(cx, |v, w, cx| then(v, path, w, cx));
        })
        .detach();
    }
    #[cfg(not(windows))]
    let _ = (name, window, cx, then);
}

impl Render for LookView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::for_window(window);
        let inner = match self.part {
            Part::Gallery => self.gallery(&p, cx),
            Part::Preview(which) => self.pack_page(which, &p, cx),
            Part::Damaged => self.damaged(&p, cx),
            Part::Give => self.give(&p, cx),
            Part::Reading => self.reading(&p, cx),
            Part::Found => self.found(&p, cx),
            Part::NoColors => self.failed(
                [tr("الملف من غير ألوان واضحة", "No clear colours in this file"), tr("جرّب طريقة تانية. مفيش حاجة اتغيرت.", "Try another way. Nothing has changed.")],
                [tr("ملقيناش ألوان نقدر نستخدمها", "We found no colours to use"), tr("اكتب أكواد الألوان، أو ارفع اللوجو لوحده.", "Type the colour codes, or upload just the logo.")],
                true,
                &p,
                cx,
            ),
            Part::Unreadable => self.failed(
                [tr("الملف ده مش هينفع", "This file will not work"), tr("مفيش حاجة اتغيرت في جهازك.", "Nothing changed on your PC.")],
                [tr("مقدرناش نفتح الملف", "We could not open the file"), tr("ممكن يكون تالف أو حجمه كبير. جرّب نسخة تانية.", "It may be damaged or too large. Try another copy.")],
                false,
                &p,
                cx,
            ),
            Part::Palettes => self.palettes(&p, cx),
            Part::Theme => self.theme_page(&p, cx),
            Part::Saved => self.saved(&p, cx),
        };
        let note = self.note.clone().map(|n| div().text_sm().text_color(p.text).px_4().py_3().rounded(theme::RADIUS_SM).bg(p.card_bg).border_1().border_color(p.border).child(para(n)));
        let over = p.selection;
        let inner = v_flex().children(note).child(inner);
        // (the setup's own window scrolls)
        let whole = if self.bare { div().id("look-part").w_full().text_color(p.text).child(inner.w_full().gap_4()) } else { page("look-page", &p, inner) };
        whole
            .drag_over::<ExternalPaths>(move |s, _, _, _| s.bg(over))
            .on_drop(cx.listener(|v, paths: &ExternalPaths, window, cx| {
                if let Some(first) = paths.paths().first().cloned().filter(|_| !v.busy) {
                    // (on the gallery only a theme file means something; on the company's pages a logo or a document too)
                    let import = matches!(v.part, Part::Gallery | Part::Preview(_) | Part::Damaged);
                    v.open(first, import, window, cx);
                }
            }))
    }
}
