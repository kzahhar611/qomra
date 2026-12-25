<h1 align="center">قمرة · Qomra</h1>
<p align="center"><b>6 برامج لجهازك؟ واحد كفاية.</b><br>Six apps to run your PC? One is enough.</p>
<p align="center"><a href="https://qomraos.app">الموقع · Website</a> · <a href="https://github.com/kzahhar611/qomra/releases">التحميل · Download</a> · <a href="https://qomraos.app/guide">الدليل · Guide</a></p>

![قمرة · Qomra](docs/images/files.png)

<div dir="rtl">

قمرة برنامج واحد مجاني ومفتوح المصدر لـ Windows 10 و11 (64-bit)، بالعربي والإنجليزي.

- **الملفات:** تبويبات، بحث بالاسم والمحتوى، وإعادة تسمية جماعية.
- **مدير المهام:** العمليات والأداء والشبكة وبدء التشغيل.
- **الملف قيد الاستخدام:** اعرف مين ماسكه، وفكّه أو امسحه.
- **التنظيف:** مين واخد المساحة، والملفات المكررة والمؤقتة.
- **البرامج:** إزالة كاملة، ومنع التشغيل أو الإنترنت لبرنامج لوحده.
- **الصور والأدلة:** محرر لقطات، وتسجيل خطوات بيتحول لدليل.
- **تصحيح اللغة:** كتبت عربي والكيبورد إنجليزي؟ اختصار واحد بيصلّحها.
- **المساعد (اختياري):** بحسابك أو بمفتاح API، وما بيغيرش حاجة قبل موافقتك.
- **الشكل:** حزم أيقونات، وثيم بألوان شركتك، وDock.

> **دي نسخة تجريبية (Beta).** ممكن تلاقي فيها أخطاء. قمرة بتقولك لما ينزل تحديث، وإنت اللي بتختار تنزّله. لقيت مشكلة؟ [ابعتها هنا](https://qomraos.app/feedback).

### التثبيت
نزّل `Qomra-<version>-setup.exe` من صفحة الإصدارات، وقارن [بصمة SHA-256](https://qomraos.app/security). الملف لسه من غير توقيع رقمي، فـ Windows ممكن يعرض تحذير SmartScreen.

**التوقيع الرقمي:** قدّمنا على توقيع رقمي مجاني من [SignPath.io](https://signpath.io)، بشهادة من [SignPath Foundation](https://signpath.org). الإصدارات لسه من غير توقيع؛ قارن بصمة SHA-256 قبل ما تشغّل أي ملف. كل إصدار بيتبني بـ GitHub Actions من الكود المفتوح وبيتراجع يدويًا.

</div>

## In English
Qomra is one free and open source app for 64-bit Windows 10 and 11, in Arabic and English: a file manager with tabs, search and bulk rename; a task manager; a tool that shows what holds a file and frees it; disk clean-up with duplicates; full app removal and per-app limits; a screenshot editor and step recorder; keyboard layout correction; an optional assistant that changes nothing without your approval; icon packs, a company theme and a Dock.

> **This is a beta.** You may find errors in it. Qomra tells you when an update is out, and you choose whether to get it. Found a problem? [Send it here](https://qomraos.app/en/feedback).

Download `Qomra-<version>-setup.exe` from the releases page and compare its SHA-256 fingerprint. It is not code signed yet, so Windows SmartScreen may show a warning.

**Code signing policy.** We have applied for free code signing provided by [SignPath.io](https://signpath.io), certificate by [SignPath Foundation](https://signpath.org). Releases are not signed yet; compare the SHA-256 fingerprint before you run one. Every release is built by GitHub Actions from the public source and approved by hand.

| | |
|---|---|
| ![Task manager](docs/images/task-manager.png) | ![Dock](docs/images/dock.png) |

## Build
Windows, stable Rust, Node.js. The release is built by [`.github/workflows/release.yml`](.github/workflows/release.yml).

```
cd files && cargo build --release --locked -p rf-app -p rf-shellguard
cd task-manager && node scripts/build.mjs
```

## Built on
- [rustyfiles](https://github.com/gelenmedya/rustyfiles) (MIT), the base of `files/`, at `9c607393`.
- [Argus](https://github.com/Ray-lea/Argus) (AGPL-3.0-or-later), the base of `task-manager/`, at `ebb76e87`.

Both are changed here. Qomra is not affiliated with or endorsed by either project: please report problems with Qomra [here](https://github.com/kzahhar611/qomra/issues), not to them.

## Licence
Qomra is [AGPL-3.0-or-later](LICENSE). Files that come from rustyfiles keep their MIT licence, and the notices of every library are in [`licenses/`](licenses).

## Support
Qomra stays free. If you want to help with its costs: [qomraos.app/support](https://qomraos.app/support).
