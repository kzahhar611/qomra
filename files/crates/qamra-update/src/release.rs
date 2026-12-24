//! Releases as GitHub's API lists them. Everything here comes from the network: it is checked before it is used, and shown as plain
//! text only.

use serde_json::Value;

use crate::version::Version;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    pub version: String,
    /// What is new, a line each.
    pub notes: Notes,
    /// The program and the file with its fingerprint. Both are on github.com under this repository's releases.
    pub name: String,
    pub url: String,
    pub sha_url: String,
    pub size: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Notes {
    pub ar: Vec<String>,
    pub en: Vec<String>,
}

impl Notes {
    pub fn in_language(&self, arabic: bool) -> &[String] {
        if arabic { &self.ar } else { &self.en }
    }
}

/// Larger than any setup program of ours; a release that says more is not downloaded.
pub const MAX_SIZE: u64 = 1 << 30;

/// The newest release a copy of version `current` can be offered: newer than it, not a draft, with a program and its fingerprint.
/// Trial releases are offered only to a copy that is one.
pub fn newest(answer: &Value, repo: &str, current: &str) -> Option<Release> {
    let current = Version::parse(current)?;
    answer
        .as_array()?
        .iter()
        .filter(|r| r["draft"].as_bool() != Some(true))
        .filter_map(|r| {
            let tag = r["tag_name"].as_str()?;
            let version = Version::parse(tag)?;
            let trial = version.is_trial() || r["prerelease"].as_bool() == Some(true);
            if version <= current || (trial && !current.is_trial()) {
                return None;
            }
            Some((version, read(r, tag, repo)?))
        })
        .max_by(|a, b| a.0.cmp(&b.0))
        .map(|(_, r)| r)
}

fn read(r: &Value, tag: &str, repo: &str) -> Option<Release> {
    let assets = r["assets"].as_array()?;
    let url_of = |a: &Value, name: &str| a["browser_download_url"].as_str().filter(|u| ours(u, repo, name)).map(str::to_string);
    assets.iter().find_map(|a| {
        let name = a["name"].as_str().filter(|n| plain_exe_name(n))?;
        let size = a["size"].as_u64().filter(|s| (1..=MAX_SIZE).contains(s))?;
        let sha_name = format!("{name}.sha256");
        let sha = assets.iter().find(|s| s["name"].as_str() == Some(&sha_name))?;
        Some(Release {
            version: tag.trim_start_matches(['v', 'V']).to_string(),
            notes: notes(r["body"].as_str().unwrap_or("")),
            name: name.to_string(),
            url: url_of(a, name)?,
            sha_url: url_of(sha, &sha_name)?,
            size,
        })
    })
}

/// The name becomes a file here, so nothing but letters, digits and a few signs, and `.exe` at the end.
fn plain_exe_name(n: &str) -> bool {
    n.len() <= 120 && n.to_ascii_lowercase().ends_with(".exe") && !n.starts_with('.') && n.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
}

/// `https://github.com/<repo>/releases/download/<tag>/<name>` and nothing else.
fn ours(url: &str, repo: &str, name: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://github.com/").and_then(|r| r.strip_prefix(repo)).and_then(|r| r.strip_prefix("/releases/download/")) else {
        return false;
    };
    let Some((tag, file)) = rest.split_once('/') else { return false };
    file == name && Version::parse(&tag.replace("%2B", "+")).is_some()
}

/// The signs of Markdown taken away; what is left is only ever shown as text.
fn words(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    // [text](address) is its text, a picture is nothing
    while let Some(at) = rest.find('[') {
        let picture = rest[..at].ends_with('!');
        out.push_str(rest[..at].strip_suffix('!').filter(|_| picture).unwrap_or(&rest[..at]));
        let link = rest[at..].split_once("](").and_then(|(t, r)| r.split_once(')').map(|(_, r)| (&t[1..], r)));
        match link {
            Some((text, after)) => {
                if !picture {
                    out.push_str(text);
                }
                rest = after;
            }
            None => {
                out.push('[');
                rest = &rest[at + 1..];
            }
        }
    }
    out.push_str(rest);
    let mut plain = String::new();
    let mut in_tag = false;
    for c in out.replace("**", "").replace("__", "").replace('`', "").chars() {
        match c {
            '<' => in_tag = true,
            '>' if in_tag => in_tag = false,
            // (marks that turn the direction of a line do not belong in it)
            '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' => {}
            c if !in_tag => plain.push(c),
            _ => {}
        }
    }
    plain.split_whitespace().collect::<Vec<_>>().join(" ")
}

const MOST_LINES: usize = 40;

/// The notes, split by the headings `## العربية` and `## English`. Notes without them are shown as they are in both languages.
pub fn notes(body: &str) -> Notes {
    let (mut out, mut shared, mut at, mut split, mut fence) = (Notes::default(), Vec::new(), None::<bool>, false, false);
    for raw in body.lines().take(2000) {
        let t = raw.trim();
        if t.starts_with("```") {
            fence = !fence;
            continue;
        }
        if fence || t.is_empty() || t.chars().all(|c| "-=*_|: ".contains(c)) {
            continue;
        }
        if t.starts_with('#') {
            match words(t.trim_start_matches('#')).to_lowercase().as_str() {
                "العربية" | "عربي" | "arabic" => (at, split) = (Some(true), true),
                "english" | "الإنجليزية" | "إنجليزي" => (at, split) = (Some(false), true),
                _ => {}
            }
            continue;
        }
        let item = t.strip_prefix(['-', '*', '+']).filter(|r| r.starts_with(' ')).unwrap_or(t);
        let line: String = words(item).chars().take(300).collect();
        let into = match at {
            Some(true) => &mut out.ar,
            Some(false) => &mut out.en,
            None => &mut shared,
        };
        if !line.is_empty() && into.len() < MOST_LINES {
            into.push(line);
        }
    }
    if !split {
        return Notes { ar: shared.clone(), en: shared };
    }
    if out.ar.is_empty() {
        out.ar = out.en.clone();
    } else if out.en.is_empty() {
        out.en = out.ar.clone();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const REPO: &str = "owner/qamra";

    fn release(tag: &str) -> Value {
        let at = |n: &str| format!("https://github.com/owner/qamra/releases/download/{tag}/{n}");
        json!({ "tag_name": tag, "draft": false, "prerelease": false, "body": "## العربية\n- جديد\n## English\n- New",
            "assets": [ { "name": "Qomra-Setup.exe", "size": 1000, "browser_download_url": at("Qomra-Setup.exe") },
                        { "name": "Qomra-Setup.exe.sha256", "size": 80, "browser_download_url": at("Qomra-Setup.exe.sha256") } ] })
    }

    #[test]
    fn the_newest_one_that_can_be_installed() {
        let mut half = release("v1.4.0");
        half["assets"].as_array_mut().unwrap().pop();
        let mut draft = release("v3.0");
        draft["draft"] = json!(true);
        let mut flagged = release("v1.9");
        flagged["prerelease"] = json!(true);
        let all = json!([release("v1.1"), release("v1.3.0"), release("v1.2.0"), half, draft, flagged, release("v2.0-beta.1"), { "tag_name": "nightly" }, 5]);
        let r = newest(&all, REPO, "1.1").unwrap();
        assert_eq!((r.version.as_str(), r.size), ("1.3.0", 1000));
        assert_eq!(r.notes.in_language(true), ["جديد"]);
        assert_eq!(newest(&all, REPO, "1.3.0"), None);
        assert_eq!(newest(&all, REPO, "1.3.0-beta.1").unwrap().version, "2.0-beta.1", "a trial copy is offered trials");
        assert_eq!(newest(&json!([]), REPO, "1.0"), None);
        assert_eq!(newest(&json!({ "message": "Not Found" }), REPO, "1.0"), None);
    }

    #[test]
    fn only_files_of_this_repository() {
        for url in [
            "http://github.com/owner/qamra/releases/download/v9.0/Qomra-Setup.exe",
            "https://github.com.evil.example/owner/qamra/releases/download/v9.0/Qomra-Setup.exe",
            "https://github.com/other/qamra/releases/download/v9.0/Qomra-Setup.exe",
            "https://github.com/owner/qamra-x/releases/download/v9.0/Qomra-Setup.exe",
            "https://github.com/owner/qamra/releases/download/v9.0/../../x/Qomra-Setup.exe",
            "https://github.com/owner/qamra/releases/download/v9.0/Other.exe",
            "https://github.com/owner/qamra/releases/download/v9.0/Qomra-Setup.exe?x=1",
        ] {
            let mut r = release("v9.0");
            r["assets"][0]["browser_download_url"] = json!(url);
            assert_eq!(newest(&json!([r]), REPO, "1.0"), None, "{url}");
        }
        for name in ["..\\Qomra.exe", "a b.exe", "Qomra.exe.txt", ".exe", "قمرة.exe"] {
            assert!(!plain_exe_name(name), "{name}");
        }
        let mut big = release("v9.0");
        big["assets"][0]["size"] = json!(MAX_SIZE + 1);
        assert_eq!(newest(&json!([big]), REPO, "1.0"), None);
    }

    #[test]
    fn notes_in_two_languages() {
        let n = notes("intro\n## العربية\n- **البحث** بيقرا [PDF](https://x.example) أسرع\n\n### إصلاح\n* تسمية الملفات\n---\n## English\n- Search reads `PDF` faster ![x](y)\n```\ncode\n```\n<!-- hidden -->\n");
        assert_eq!(n.ar, ["البحث بيقرا PDF أسرع", "تسمية الملفات"]);
        assert_eq!(n.en, ["Search reads PDF faster"]);
        let same = notes("- One\n- Two");
        assert_eq!(same.ar, same.en);
        assert_eq!(same.en, ["One", "Two"]);
        assert_eq!(notes("## English\nOnly").ar, ["Only"]);
        assert_eq!(notes("").en, Vec::<String>::new());
        assert_eq!(notes("- a [b\n- \u{202E}c").en, ["a [b", "c"]);
        assert!(notes(&"- x\n".repeat(500)).en.len() == MOST_LINES);
    }
}
