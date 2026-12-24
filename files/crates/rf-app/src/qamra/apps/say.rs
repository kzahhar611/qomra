//! What the apps page says: reasons, kinds and results in words.

use qamra_apps::guard::Protected;
use qamra_apps::model::{Item, Link, Sure, Why};
use qamra_apps::pc::{Refused, Signed};
use qamra_apps::proxy::{Bad, Failed};
use rf_core::qamra::tr;

pub fn protected(p: Protected) -> (&'static str, &'static str) {
    let never = tr("قمرة مش بتشيل ولا تعطّل مكونات Windows وبرامج الحماية.", "Qomra never removes or turns off Windows components and security apps.");
    match p {
        Protected::Windows => (tr("ده جزء من Windows", "This is part of Windows"), never),
        Protected::Security => (tr("ده جزء من حماية الجهاز", "This is part of your PC's protection"), never),
        Protected::Driver => (tr("ده تعريف لجهاز", "This is a device driver"), tr("من غيره ممكن جزء من الجهاز يقف، فقمرة مش بتلمسه.", "Part of your PC may stop without it, so Qomra does not touch it.")),
        Protected::SharedPart => (tr("ده جزء بتحتاجه برامج تانية", "Other apps need this part"), tr("لو اتشال، برامج تانية ممكن ما تفتحش.", "Without it other apps may not open.")),
        Protected::Qomra => (tr("ده قمرة نفسه", "This is Qomra itself"), tr("تقدر تشيله من إعدادات Windows.", "You can remove it from Windows' settings.")),
    }
}

pub fn protected_short(p: Protected) -> &'static str {
    match p {
        Protected::Windows => tr("جزء من Windows", "Part of Windows"),
        Protected::Security => tr("برنامج حماية", "Security app"),
        Protected::Driver => tr("تعريف جهاز", "Device driver"),
        Protected::SharedPart => tr("بتحتاجه برامج تانية", "Needed by other apps"),
        Protected::Qomra => tr("قمرة", "Qomra"),
    }
}

pub fn refused(r: Refused) -> String {
    match r {
        Refused::Protected(p) => format!("{}. {}", protected(p).0, protected(p).1),
        Refused::FolderNotCertain => tr("مش متأكدين إن الفولدر ده بتاع البرنامج لوحده، فممكن القيد يأثر على برنامج تاني.", "It is not certain that the folder belongs to this app alone, so a limit could hit another app.").into(),
        Refused::NoPrograms => tr("ما لقيناش برامج تشتغل في فولدره، أو عددها أكبر من اللي نقدر نغطيه.", "No programs were found in its folder, or there are more than can be covered.").into(),
        Refused::FirewallOff => tr("جدار حماية Windows مقفول أو بتتحكم فيه الشركة، فالقطع مش هيشتغل. شغّله وجرّب تاني.", "Windows Firewall is off or managed by your organization, so a block would not work. Turn it on and try again.").into(),
        Refused::StillOpen => tr("البرنامج لسه مفتوح. احفظ شغلك واقفله وجرّب تاني.", "The app is still open. Save your work, close it and try again.").into(),
        Refused::Declined => tr("ما وافقتش على سؤال Windows، فما كمّلناش.", "You said no to Windows' question, so we did not go on.").into(),
        Refused::Partly(1) => tr("خطوة واحدة ما اتعملتش. الباقي في «البرامج اللي عليها قيود».", "One step was not done. The rest is under \"Apps with limits\".").into(),
        Refused::Partly(n) => tr("{n} خطوات ما اتعملتش. الباقي في «البرامج اللي عليها قيود».", "{n} steps were not done. The rest is under \"Apps with limits\".").replace("{n}", &n.to_string()),
        Refused::NoBin => tr("السلة مقفولة على القرص ده أو الملفات أكبر منها، فكانت هتتمسح نهائي. ما شلناش حاجة.", "The trash is off on that drive or too small, so the files would be deleted for good. Nothing was removed.").into(),
        Refused::NoBackup => tr("ما قدرناش ناخد نسخة من الـ registry، فما شلناش حاجة.", "The registry could not be backed up, so nothing was removed.").into(),
        Refused::NoWayBack => tr("ما عطّلناهوش. قمرة بترجّع البرنامج لوحدها لو ما أكدتش إن كل حاجة شغالة، وهنا ما نقدرش نضمن ده بأمان: برامج تانية تقدر تغيّر فولدره، أو في اسمه رموز ما ينفعش تتكتب في مهمة Windows. تقدر تقطع عنه النت بدل كده.", "It was not turned off. Qomra turns an app back on by itself unless you confirm that everything works, and here that cannot be promised safely: other programs can change its folder, or its name has characters that a Windows task cannot hold. You can block its internet instead.").into(),
        Refused::Failed => tr("ما نفعش. جرّب تاني.", "That did not work. Try again.").into(),
        Refused::NotWindows => tr("ده بيشتغل على Windows بس.", "This works on Windows only.").into(),
    }
}

pub fn sure(s: Sure) -> &'static str {
    match s {
        Sure::Certain => tr("مؤكد", "Certain"),
        Sure::Possible => tr("محتمل", "Possible"),
        Sure::Shared => tr("مشترك", "Shared"),
    }
}

pub fn why(w: Why) -> &'static str {
    match w {
        Why::InstallRecord => tr("من سجل التثبيت", "From the install record"),
        Why::AddedByYou => tr("إنت اللي ضفته", "You added it"),
        Why::UninstallerPlace => tr("فيه الـ uninstaller بتاعه، واسمه نفس الاسم", "It holds the uninstaller and has the app's name"),
        Why::PackageRecord => tr("من سجل Store، وWindows هو اللي بيشيله", "From the Store record; Windows removes it"),
        Why::NameAndPublisher => tr("الاسم والناشر متطابقين", "The name and publisher match"),
        Why::NameOnly => tr("الاسم بس متطابق", "Only the name matches"),
        Why::RecordOnly => tr("سجل التثبيت بيقول كده، بس اسم الفولدر مختلف", "The install record names it, but the folder's name differs"),
        Why::PublisherFolder => tr("فولدر الشركة، وممكن يكون فيه برامج تانية", "The maker's folder; it may hold other apps"),
        Why::UsedByOthers => tr("برامج تانية بتستخدمه", "Other apps use it"),
        Why::YourFolders => tr("ممكن يكون شغلك إنت", "It may be your own work"),
        Why::RunsFromFolder => tr("بيشغّل ملف من فولدر البرنامج", "It runs a file from the app folder"),
        Why::PointsToFolder => tr("بيشاور على فولدر البرنامج", "It points to the app folder"),
        Why::UninstallEntry => tr("سطر البرنامج في قايمة Windows", "The app's line in Windows' list"),
    }
}

pub fn kind(l: &Link) -> &'static str {
    match &l.item {
        Item::Folder(_) => tr("فولدر", "Folder"),
        Item::Key(_) => "Registry",
        Item::Shortcut(_) => tr("اختصار", "Shortcut"),
        Item::Startup(_) => tr("بيفتح مع Windows", "Starts with Windows"),
        Item::Service(s) if s.driver => tr("تعريف", "Driver"),
        Item::Service(_) => tr("خدمة", "Service"),
        Item::Task(_) => tr("مهمة مجدولة", "Scheduled task"),
        Item::Rule(_) => tr("قاعدة جدار حماية", "Firewall rule"),
    }
}

pub fn signed(s: Option<Option<Signed>>) -> &'static str {
    match s {
        Some(Some(Signed::Valid)) => tr("موقّع", "signed"),
        Some(Some(Signed::Broken)) => tr("توقيعه مش سليم", "signature not valid"),
        Some(Some(Signed::No)) => tr("من غير توقيع", "not signed"),
        _ => "",
    }
}

pub fn proxy_bad(b: Bad) -> &'static str {
    match b {
        Bad::Host => tr("اكتب عنوان زي 127.0.0.1 أو proxy.example.com، من غير http://.", "Write an address such as 127.0.0.1 or proxy.example.com, without http://."),
        Bad::Port => tr("البورت رقم من 1 لـ 65535.", "The port is a number from 1 to 65535."),
    }
}

pub fn proxy_failed(f: Failed) -> &'static str {
    match f {
        Failed::Name => tr("مفيش عنوان بالاسم ده.", "There is no address by that name."),
        Failed::NoAnswer => tr("مفيش رد من العنوان والبورت دول.", "Nothing answers at that address and port."),
        Failed::OtherKind => tr("فيه رد، بس مش من النوع ده من البروكسي.", "Something answers, but not as this kind of proxy."),
        Failed::WantsPassword => tr("البروكسي بيطلب اسم مستخدم وكلمة سر، وده مش مدعوم هنا.", "The proxy asks for a user name and password, which is not supported here."),
    }
}
