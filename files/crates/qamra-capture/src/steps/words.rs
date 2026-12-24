//! The words of a step, from what was clicked. They say what the user does ("Choose ... from the menu"), not what the program calls
//! the thing, and they never say what a box holds: UI Automation is asked for an element's name and kind only.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum MouseButton {
    #[default]
    Left,
    Right,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Role {
    Button,
    MenuItem,
    Tab,
    CheckBox,
    Radio,
    Item,
    Link,
    Box,
    Combo,
    Password,
    #[default]
    Other,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Click {
    pub button: MouseButton,
    pub double: bool,
    pub role: Role,
    /// The element's own name; empty when it has none.
    pub name: String,
    pub window: String,
    /// The program's file name.
    pub app: String,
    /// On the screen, in pixels.
    pub at: (i32, i32),
    /// Since the recording began.
    pub ms: u64,
}

/// Windows' own default, in milliseconds.
const DOUBLE_MS: u64 = 500;
const DOUBLE_PX: i32 = 6;

impl Click {
    /// Whether `next` is this click's second half.
    pub fn doubled_by(&self, next: &Click) -> bool {
        self.button == MouseButton::Left
            && next.button == MouseButton::Left
            && !self.double
            && next.ms.saturating_sub(self.ms) <= DOUBLE_MS
            && (next.at.0 - self.at.0).abs() <= DOUBLE_PX
            && (next.at.1 - self.at.1).abs() <= DOUBLE_PX
    }
}

/// A name in one line, without the mark of a shortcut's letter, cut at `max`.
pub fn tidy(name: &str, max: usize) -> String {
    let line: String = name.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or_default().split_whitespace().collect::<Vec<_>>().join(" ");
    let line: String = line.chars().filter(|c| !matches!(c, '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}') && !c.is_control()).collect();
    if line.chars().count() <= max { line } else { line.chars().take(max - 1).collect::<String>().trim_end().to_string() + "…" }
}

pub fn title_and_detail(c: &Click, arabic: bool) -> (String, String) {
    let name = tidy(&c.name, 60);
    let quoted = if arabic { format!("«{name}»") } else { format!("\"{name}\"") };
    let named = !name.is_empty();
    let say = |ar: String, en: String| if arabic { ar } else { en };
    let title = if c.role == Role::Password {
        // (never by its name: some programs put what is typed into it)
        say("اضغط في خانة الباسورد".into(), "Click in the password box".into())
    } else if c.button == MouseButton::Right {
        if named { say(format!("اضغط بالزرار اليمين على {quoted}"), format!("Right-click {quoted}")) } else { say("اضغط بالزرار اليمين في المكان المتعلّم".into(), "Right-click the marked place".into()) }
    } else if c.double {
        if named { say(format!("اضغط مرتين على {quoted}"), format!("Double-click {quoted}")) } else { say("اضغط مرتين في المكان المتعلّم".into(), "Double-click the marked place".into()) }
    } else if !named {
        say("اضغط في المكان المتعلّم".into(), "Click the marked place".into())
    } else {
        match c.role {
            Role::MenuItem => say(format!("اختار {quoted} من القايمة"), format!("Choose {quoted} from the menu")),
            Role::Tab => say(format!("افتح تبويب {quoted}"), format!("Open the {quoted} tab")),
            Role::CheckBox => say(format!("غيّر علامة {quoted}"), format!("Tick or clear {quoted}")),
            Role::Radio | Role::Item => say(format!("اختار {quoted}"), format!("Select {quoted}")),
            Role::Link => say(format!("افتح رابط {quoted}"), format!("Open the {quoted} link")),
            Role::Box => say(format!("اضغط في خانة {quoted}"), format!("Click in the {quoted} box")),
            Role::Combo => say(format!("افتح قايمة {quoted}"), format!("Open the {quoted} list")),
            Role::Button | Role::Other | Role::Password => say(format!("اضغط {quoted}"), format!("Click {quoted}")),
        }
    };
    let window = tidy(&c.window, 80);
    let detail = if window.is_empty() { String::new() } else if arabic { format!("في نافذة «{window}»") } else { format!("In the \"{window}\" window") };
    (title, detail)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn says(role: Role, name: &str, arabic: bool) -> String {
        title_and_detail(&Click { role, name: name.into(), ..Default::default() }, arabic).0
    }

    #[test]
    fn each_kind_of_element_has_its_own_words() {
        assert_eq!(says(Role::Button, "حفظ", true), "اضغط «حفظ»");
        assert_eq!(says(Role::Button, "Save", false), "Click \"Save\"");
        assert_eq!(says(Role::MenuItem, "Print", false), "Choose \"Print\" from the menu");
        assert_eq!(says(Role::Tab, "Layout", false), "Open the \"Layout\" tab");
        assert_eq!(says(Role::Combo, "المدينة", true), "افتح قايمة «المدينة»");
        assert_eq!(says(Role::Other, "", true), "اضغط في المكان المتعلّم");
    }

    #[test]
    fn a_password_box_is_never_named() {
        let t = says(Role::Password, "hunter2", false);
        assert_eq!(t, "Click in the password box");
        assert!(!says(Role::Password, "hunter2", true).contains("hunter2"));
        let right = Click { role: Role::Password, name: "hunter2".into(), button: MouseButton::Right, double: true, ..Default::default() };
        assert!(!title_and_detail(&right, false).0.contains("hunter2"));
    }

    #[test]
    fn the_window_is_said_and_an_unknown_one_is_not() {
        let c = Click { window: "طلب جديد".into(), ..Default::default() };
        assert_eq!(title_and_detail(&c, true).1, "في نافذة «طلب جديد»");
        assert_eq!(title_and_detail(&Click::default(), false).1, "");
    }

    #[test]
    fn a_long_or_broken_name_is_one_short_line() {
        assert_eq!(tidy("  \n Save\t as \n second", 60), "Save as");
        let long = tidy(&"كلمة ".repeat(50), 60);
        assert!(long.chars().count() <= 60 && long.ends_with('…'));
        assert_eq!(tidy("a\u{202E}b", 9), "ab");
    }

    #[test]
    fn right_and_double_clicks_say_so() {
        let c = |button, double| Click { button, double, name: "ملف".into(), ..Default::default() };
        assert_eq!(title_and_detail(&c(MouseButton::Right, false), true).0, "اضغط بالزرار اليمين على «ملف»");
        assert_eq!(title_and_detail(&c(MouseButton::Left, true), false).0, "Double-click \"ملف\"");
    }
}
