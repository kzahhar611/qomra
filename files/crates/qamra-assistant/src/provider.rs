//! The three providers: where their official client is, whether it is ready, and the exact command line it is started with.
//!
//! The rules behind every line here:
//! * The client is the provider's own program, unmodified, and the user signs in to it himself. Qomra does not look for, read or copy a
//!   token or a credential file, and has no sign-in page of its own for any of them.
//! * Claude with an account: Claude Code's own screen is opened, and Qomra is only the tools it can call. Qomra's chat page drives Claude
//!   only with an API key, because Anthropic asks products to use keys.
//! * Every built-in tool that can touch the PC or the web is switched off. What a command line cannot switch off, [`crate::talk`] ends.
//! * No command line holds a key: keys go in the environment of that one process, or over its stdin.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::gate::{KEY_ENV, PIPE_ENV};
use crate::say;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Provider {
    ChatGpt,
    Claude,
    Gemini,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Way {
    /// The user's own account, signed in inside the provider's client.
    Account,
    /// An API key of the user, kept in Windows Credential Manager.
    Key,
}

impl Provider {
    pub const ALL: [Provider; 3] = [Provider::ChatGpt, Provider::Claude, Provider::Gemini];

    pub fn id(self) -> &'static str {
        match self {
            Provider::ChatGpt => "chatgpt",
            Provider::Claude => "claude",
            Provider::Gemini => "gemini",
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Provider::ChatGpt => "ChatGPT",
            Provider::Claude => "Claude",
            Provider::Gemini => "Gemini",
        }
    }
    pub fn company(self) -> &'static str {
        match self {
            Provider::ChatGpt => "OpenAI",
            Provider::Claude => "Anthropic",
            Provider::Gemini => "Google",
        }
    }
    /// The program that has to be on the PC.
    pub fn client(self) -> &'static str {
        match self {
            Provider::ChatGpt => "Codex",
            Provider::Claude => "Claude Code",
            Provider::Gemini => "Antigravity CLI",
        }
    }
    fn exe(self) -> &'static str {
        match self {
            Provider::ChatGpt => "codex.exe",
            Provider::Claude => "claude.exe",
            Provider::Gemini => "agy.exe",
        }
    }
    /// Where the provider's own page about its client and its keys is.
    pub fn key_page(self) -> &'static str {
        match self {
            Provider::ChatGpt => "https://platform.openai.com/api-keys",
            Provider::Claude => "https://platform.claude.com/settings/keys",
            Provider::Gemini => "https://aistudio.google.com/apikey",
        }
    }
    pub fn help_page(self) -> &'static str {
        match self {
            Provider::ChatGpt => "https://developers.openai.com/codex/cli",
            Provider::Claude => "https://code.claude.com/docs/en/setup",
            Provider::Gemini => "https://antigravity.google/docs/cli/install",
        }
    }
    /// Does the conversation happen in Qomra's page, or on the client's own screen?
    pub fn chat_in_qamra(self, way: Way) -> bool {
        !(self == Provider::Claude && way == Way::Account)
    }

    /// The provider's own documented install command for Windows PowerShell, word for word. A constant: nothing is ever added to it.
    /// (Anthropic, OpenAI and Google each publish it on the page of [`Provider::help_page`].)
    pub fn install_command(self) -> &'static str {
        match self {
            Provider::ChatGpt => "irm https://chatgpt.com/codex/install.ps1 | iex",
            Provider::Claude => "irm https://claude.ai/install.ps1 | iex",
            Provider::Gemini => "irm https://antigravity.google/cli/install.ps1 | iex",
        }
    }
    /// Who must have signed the program, as Windows names the signer.
    pub fn signer_ok(self, signer: &str) -> bool {
        let s = signer.to_lowercase();
        match self {
            Provider::ChatGpt => s.starts_with("openai"),
            Provider::Claude => s.starts_with("anthropic"),
            Provider::Gemini => s.starts_with("google"),
        }
    }
}

/// Places the official installers put the client, before the ones in `PATH`.
fn usual_places(p: Provider, home: &Path, local: &Path) -> Vec<PathBuf> {
    let links = local.join("Microsoft").join("WinGet").join("Links");
    match p {
        Provider::Claude => vec![home.join(".local").join("bin"), links],
        Provider::Gemini => vec![local.join("agy").join("bin"), links],
        Provider::ChatGpt => vec![local.join("Programs").join("OpenAI").join("Codex").join("bin"), links],
    }
}

/// Finds the client. Only a real program: a `.cmd` of npm would go through a command shell, which reads its arguments as commands.
/// Only full paths, so that a program lying in the current folder is never taken for it.
pub fn find(p: Provider, home: &Path, local: &Path, path_var: &str, is_file: &dyn Fn(&Path) -> bool) -> Option<PathBuf> {
    let in_path = path_var.split(';').map(|d| d.trim().trim_matches('"')).filter(|d| d.len() > 2 && (d.as_bytes()[1] == b':' || d.starts_with('/'))).map(PathBuf::from);
    usual_places(p, home, local).into_iter().chain(in_path).map(|d| d.join(p.exe())).find(|f| is_file(f))
}

/// `2.1.89` out of `2.1.89 (Claude Code)`, `codex-cli 0.98.0`, `agy version 1.6.1`.
pub fn version_of(text: &str) -> Option<(u32, u32, u32)> {
    text.split(|c: char| c.is_whitespace() || c == '(' || c == 'v').find_map(|w| {
        let mut n = w.split('.').map(|p| p.split(|c: char| !c.is_ascii_digit()).next().unwrap_or("").parse::<u32>());
        match (n.next(), n.next(), n.next()) {
            (Some(Ok(a)), Some(Ok(b)), c) => Some((a, b, c.and_then(Result::ok).unwrap_or(0))),
            _ => None,
        }
    })
}

/// The first version with every option we start it with. (Codex says it itself: an older one answers with an error, shown as "needs an
/// update".)
pub fn new_enough(p: Provider, v: (u32, u32, u32)) -> bool {
    match p {
        Provider::Claude => v >= (2, 1, 0),
        Provider::Gemini => v >= (1, 6, 0),
        Provider::ChatGpt => true,
    }
}

/// One start of a client. No `Debug`: the environment may hold a key.
pub struct Launch {
    pub exe: PathBuf,
    pub args: Vec<OsString>,
    pub env: Vec<(String, OsString)>,
    /// Names taken out of what it inherits.
    pub without: Vec<&'static str>,
    pub dir: PathBuf,
}

/// How the client reaches our tools.
#[derive(Clone)]
pub struct Bridge {
    /// This program.
    pub exe: PathBuf,
    pub pipe: String,
    pub key: String,
}

/// Keys and switches of the user's own setup that would change whose account pays or where requests go. They are his for his own use of
/// the client, not for this one.
const STRAY: [&str; 12] = [
    "ANTHROPIC_API_KEY", "ANTHROPIC_AUTH_TOKEN", "ANTHROPIC_BASE_URL", "CLAUDE_CODE_USE_BEDROCK", "CLAUDE_CODE_USE_VERTEX", "CLAUDE_CODE_USE_FOUNDRY", "OPENAI_API_KEY", "OPENAI_BASE_URL",
    "CODEX_API_KEY", "GEMINI_API_KEY", "GOOGLE_API_KEY", "CLAUDE_CONFIG_DIR",
];

/// A TOML string for Codex's `-c name=value`.
fn toml(s: &str) -> String {
    let mut o = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            c if c.is_control() => o.push_str(&format!("\\u{:04X}", c as u32)),
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

fn base(exe: &Path, dir: &Path) -> Launch {
    Launch { exe: exe.to_path_buf(), args: Vec::new(), env: Vec::new(), without: STRAY.to_vec(), dir: dir.to_path_buf() }
}

/// Qomra's own folders for the clients, all under its data folder.
pub struct Homes {
    /// An empty folder the client works in.
    pub work: PathBuf,
    /// Codex's settings and sessions for Qomra, apart from the user's own.
    pub codex: PathBuf,
    /// Claude Code's, when it runs with a key.
    pub claude: PathBuf,
}
impl Homes {
    pub fn under(data: &Path) -> Homes {
        Homes { work: data.join("work"), codex: data.join("codex"), claude: data.join("claude") }
    }
}

fn claude_mcp(b: &Bridge) -> String {
    // (Claude Code fills in ${...} from its own environment, so the secret is not on the command line, which other programs can read)
    json!({"mcpServers": {"qamra": {
        "type": "stdio",
        "command": b.exe.to_string_lossy(),
        "args": [crate::bridge::ARG],
        "env": {PIPE_ENV: format!("${{{PIPE_ENV}}}"), KEY_ENV: format!("${{{KEY_ENV}}}")},
    }}})
    .to_string()
}

fn claude_common(l: &mut Launch, b: &Bridge) {
    l.args.extend(
        ["--tools", "", "--strict-mcp-config", "--mcp-config", &claude_mcp(b), "--allowedTools", "mcp__qamra", "--disable-slash-commands", "--no-chrome"].map(OsString::from),
    );
    l.env.extend([
        (PIPE_ENV.to_string(), OsString::from(&b.pipe)),
        (KEY_ENV.to_string(), OsString::from(&b.key)),
        ("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC".into(), "1".into()),
        ("ENABLE_CLAUDEAI_MCP_SERVERS".into(), "false".into()),
    ]);
}

/// What Claude Code's own settings turn off for this start only (`--settings`; his files are not changed). The built-in tools are off by
/// `--tools ""` already: these are the other ways in which something could act, or read a file, without Qomra's plan.
fn claude_settings(dark: bool) -> String {
    json!({
        "disableAllHooks": true,
        "disableAutoMode": "disable",
        "disableAgentView": true,
        "disableWorkflows": true,
        "disableBundledSkills": true,
        "disableClaudeAiConnectors": true,
        "disableRemoteControl": true,
        "enableArtifact": false,
        "permissions": {
            "disableBypassPermissionsMode": "disable",
            "deny": ["Bash", "PowerShell", "Read", "Edit", "Write", "NotebookEdit", "WebFetch", "WebSearch"],
        },
        "theme": if dark { "dark" } else { "light" },
    })
    .to_string()
}

/// Claude Code's own screen, unchanged, with the user's own sign-in.
pub fn claude_screen(exe: &Path, homes: &Homes, b: &Bridge, instructions: &str, dark: bool) -> Launch {
    let mut l = base(exe, &homes.work);
    claude_common(&mut l, b);
    // his user settings (hooks, other servers) stay out: they could act without the plan. So do the answers "don't ask again" that a
    // folder keeps (`local`)
    l.args.extend(
        ["--permission-mode", "default", "--setting-sources", "project", "--settings", &claude_settings(dark), "--append-system-prompt", instructions].map(OsString::from),
    );
    l.env.extend(
        [
            // "@file" stays the words he typed: Qomra says that no file's content is sent
            ("CLAUDE_CODE_DISABLE_ATTACHMENTS", "1"),
            // his notes for other projects are not for here
            ("CLAUDE_CODE_DISABLE_CLAUDE_MDS", "1"),
            ("CLAUDE_CODE_DISABLE_AUTO_MEMORY", "1"),
            ("CLAUDE_CODE_AUTO_CONNECT_IDE", "false"),
            // Windows' pseudoconsole leaves scraps of old text otherwise (Claude Code's own advice for it)
            ("CLAUDE_CODE_ALT_SCREEN_FULL_REPAINT", "1"),
            ("FORCE_HYPERLINK", "1"),
        ]
        .map(|(k, v)| (k.to_string(), OsString::from(v))),
    );
    l
}

/// The client's own sign-in, on its own screen and the provider's own page. Qomra sees nothing of it.
pub fn sign_in(p: Provider, exe: &Path, homes: &Homes) -> Option<Launch> {
    let mut l = base(exe, &homes.work);
    l.args.extend(sign_in_args(p)?.iter().map(OsString::from));
    l.env.push(("FORCE_HYPERLINK".into(), "1".into()));
    Some(l)
}

/// One question to Claude with an API key. The question itself goes in on stdin.
pub fn claude_key(exe: &Path, homes: &Homes, b: &Bridge, instructions: &str, key: &str, resume: Option<&str>) -> Launch {
    let mut l = base(exe, &homes.work);
    l.args.extend(["--bare", "-p", "--output-format", "stream-json", "--verbose", "--include-partial-messages", "--max-turns", "25"].map(OsString::from));
    claude_common(&mut l, b);
    l.args.extend(["--permission-mode", "dontAsk", "--system-prompt", instructions].map(OsString::from));
    if let Some(id) = resume {
        l.args.extend(["--resume", id].map(OsString::from));
    }
    l.env.push(("CLAUDE_CONFIG_DIR".into(), homes.claude.clone().into()));
    l.env.push(("ANTHROPIC_API_KEY".into(), key.into()));
    l
}

/// Codex's app server. With an account Codex keeps its own sign-in in Windows' credential store; a key is given to it over stdin for this
/// run only and is not stored by it.
pub fn codex(exe: &Path, homes: &Homes, b: Option<&Bridge>, instructions: &str, way: Way) -> Launch {
    let mut l = base(exe, &homes.work);
    let mut set = |k: &str, v: String| l.args.extend([OsString::from("-c"), OsString::from(format!("{k}={v}"))]);
    for f in ["shell_tool", "unified_exec", "view_image", "multi_agent", "goals", "apps", "hooks", "memories", "plugins", "remote_plugin", "skill_mcp_dependency_install"] {
        set(&format!("features.{f}"), "false".into());
    }
    set("web_search", toml("disabled"));
    set("project_doc_max_bytes", "0".into());
    set("skills.bundled.enabled", "false".into());
    set("skills.include_instructions", "false".into());
    set("history.persistence", toml("none"));
    set("analytics.enabled", "false".into());
    set("check_for_update_on_startup", "false".into());
    set("cli_auth_credentials_store", toml(if way == Way::Account { "keyring" } else { "ephemeral" }));
    set("developer_instructions", toml(instructions));
    if let Some(b) = b {
        set("mcp_servers.qamra.command", toml(&b.exe.to_string_lossy()));
        set("mcp_servers.qamra.args", format!("[{}]", toml(crate::bridge::ARG)));
        // (names only: the values are in the environment)
        set("mcp_servers.qamra.env_vars", format!("[{}, {}]", toml(PIPE_ENV), toml(KEY_ENV)));
        set("mcp_servers.qamra.required", "true".into());
        // (none of our tools changes the PC, so none needs Codex's own question: the plan is where the user decides)
        set("mcp_servers.qamra.default_tools_approval_mode", toml("approve"));
        set("mcp_servers.qamra.tool_timeout_sec", "600".into());
    }
    l.args.push("app-server".into());
    l.env.push(("CODEX_HOME".into(), homes.codex.clone().into()));
    if let Some(b) = b {
        l.env.push((PIPE_ENV.into(), OsString::from(&b.pipe)));
        l.env.push((KEY_ENV.into(), OsString::from(&b.key)));
    }
    l
}

/// The file in the work folder that tells Antigravity CLI about our tools. It has no option for it, so the one-time secret of this start
/// stands in the file; [`Homes::work`] is the user's own folder and the file is removed when the client ends.
pub fn agy_mcp_file(homes: &Homes) -> PathBuf {
    homes.work.join(".agents").join("mcp_config.json")
}
pub fn agy_mcp(b: &Bridge) -> String {
    json!({"mcpServers": {"qamra": {"command": b.exe.to_string_lossy(), "args": [crate::bridge::ARG], "env": {PIPE_ENV: b.pipe, KEY_ENV: b.key}}}}).to_string()
}

pub fn agy(exe: &Path, homes: &Homes, key: Option<&str>, resume: Option<&str>) -> Launch {
    let mut l = base(exe, &homes.work);
    let mut settings = json!({
        "toolPermission": "request-review",
        "permissions": {
            "allow": ["mcp(qamra/*)"],
            "deny": ["command(*)", "unsandboxed(*)", "write_file(*)", "read_file(*)", "read_url(*)", "execute_url(*)", "download_url(*)"],
        },
    });
    if key.is_some() {
        settings["modelProvider"] = json!("gemini");
    }
    l.args.extend(
        ["--input-format", "stream-json", "--output-format", "stream-json", "--no-server", "--disable-slash-commands", "--settings", &settings.to_string()].map(OsString::from),
    );
    if let Some(id) = resume {
        l.args.extend(["--conversation", id].map(OsString::from));
    }
    if let Some(k) = key {
        l.env.push(("GEMINI_API_KEY".into(), k.into()));
    }
    l
}

/// The arguments that ask a client for its version, and whether its user is signed in (exit code 0). Codex tells it over its protocol.
pub fn signed_in_args(p: Provider) -> Option<&'static [&'static str]> {
    match p {
        Provider::Claude => Some(&["auth", "status"]),
        Provider::Gemini => Some(&["login", "--status"]),
        Provider::ChatGpt => None,
    }
}
fn sign_in_args(p: Provider) -> Option<&'static [&'static str]> {
    match p {
        Provider::Claude => Some(&["auth", "login"]),
        Provider::Gemini => Some(&["login"]),
        Provider::ChatGpt => None,
    }
}

/// Could this be a key at all? Only its shape: whether it works, only the provider knows.
pub fn key_shape(p: Provider, key: &str) -> Result<(), String> {
    let k = key.trim();
    let start = match p {
        Provider::ChatGpt => "sk-",
        Provider::Claude => "sk-ant-",
        Provider::Gemini => "",
    };
    let fine = k.len() >= 20 && k.len() <= 400 && k.chars().all(|c| c.is_ascii_graphic()) && k.starts_with(start) && !(p == Provider::ChatGpt && k.starts_with("sk-ant-"));
    if fine { Ok(()) } else { Err(say(format!("ده مش شكل مفتاح {}. راجعه وجرّب تاني.", p.company()), format!("This does not look like {} key. Check it and try again.", if p == Provider::Gemini { "a Google" } else if p == Provider::ChatGpt { "an OpenAI" } else { "an Anthropic" }))) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bridge() -> Bridge {
        Bridge { exe: r"C:\Apps\Qam ra\qamra.exe".into(), pipe: r"\\.\pipe\qamra-tools-1".into(), key: "ONETIMESECRET".into() }
    }
    fn homes() -> Homes {
        Homes::under(Path::new("/data"))
    }
    fn args(l: &Launch) -> Vec<String> {
        l.args.iter().map(|a| a.to_string_lossy().into_owned()).collect()
    }

    #[test]
    fn no_secret_is_on_a_command_line() {
        let b = bridge();
        let all = [
            claude_screen(Path::new("c"), &homes(), &b, "i", true),
            claude_key(Path::new("c"), &homes(), &b, "i", "sk-ant-APIKEY", None),
            codex(Path::new("c"), &homes(), Some(&b), "i", Way::Key),
            agy(Path::new("c"), &homes(), Some("GEMKEY"), None),
        ];
        for l in all {
            let line = args(&l).join(" ");
            for s in ["ONETIMESECRET", "APIKEY", "GEMKEY"] {
                assert!(!line.contains(s), "{line}");
            }
        }
    }

    #[test]
    fn built_in_tools_are_off() {
        let b = bridge();
        for l in [claude_screen(Path::new("c"), &homes(), &b, "i", false), claude_key(Path::new("c"), &homes(), &b, "i", "k", Some("s"))] {
            let a = args(&l);
            let at = a.iter().position(|x| x == "--tools").unwrap();
            assert_eq!(a[at + 1], "", "an empty list of built-in tools");
            assert!(a.contains(&"--strict-mcp-config".into()));
            assert!(!a.iter().any(|x| x.contains("bypass") || x.contains("dangerously")));
        }
        let a = args(&codex(Path::new("c"), &homes(), Some(&b), "i", Way::Account)).join(" ");
        for w in ["features.shell_tool=false", "features.unified_exec=false", "web_search=\"disabled\"", "features.multi_agent=false"] {
            assert!(a.contains(w), "{w}");
        }
        let a = args(&agy(Path::new("c"), &homes(), None, None)).join(" ");
        for w in ["command(*)", "write_file(*)", "read_file(*)", "read_url(*)", "request-review"] {
            assert!(a.contains(w), "{w}");
        }
    }

    #[test]
    fn an_account_start_carries_no_key_and_drops_stray_ones() {
        let l = claude_screen(Path::new("c"), &homes(), &bridge(), "i", true);
        assert!(l.without.contains(&"ANTHROPIC_API_KEY"));
        assert!(!l.env.iter().any(|(k, _)| k == "ANTHROPIC_API_KEY" || k == "CLAUDE_CONFIG_DIR"));
        // a subscription is never driven through print mode
        assert!(!args(&l).iter().any(|a| a == "-p" || a == "--bare"));
    }

    #[test]
    fn claudes_own_screen_has_no_other_way_to_act() {
        let a = args(&claude_screen(Path::new("c"), &homes(), &bridge(), "i", true));
        let after = |k: &str| a[a.iter().position(|x| x == k).unwrap() + 1].clone();
        assert_eq!((after("--tools"), after("--allowedTools"), after("--permission-mode")), ("".into(), "mcp__qamra".into(), "default".into()));
        // neither his own settings nor what a folder remembers
        assert_eq!(after("--setting-sources"), "project");
        let s: serde_json::Value = serde_json::from_str(&after("--settings")).unwrap();
        for k in ["disableAllHooks", "disableAgentView", "disableWorkflows", "disableClaudeAiConnectors", "disableRemoteControl"] {
            assert_eq!(s[k], true, "{k}");
        }
        assert_eq!((&s["enableArtifact"], &s["disableAutoMode"], &s["permissions"]["disableBypassPermissionsMode"]), (&json!(false), &json!("disable"), &json!("disable")));
        assert!(s["permissions"]["deny"].as_array().unwrap().contains(&json!("Bash")) && s["permissions"].get("allow").is_none());
        assert_eq!(s["theme"], "dark");
        // one server, and it is ours
        let m: serde_json::Value = serde_json::from_str(&after("--mcp-config")).unwrap();
        assert_eq!(m["mcpServers"].as_object().unwrap().keys().collect::<Vec<_>>(), ["qamra"]);
    }
    #[test]
    fn signing_in_is_the_clients_own_command() {
        let l = sign_in(Provider::Claude, Path::new("c"), &homes()).unwrap();
        assert_eq!(args(&l), ["auth", "login"]);
        assert!(sign_in(Provider::ChatGpt, Path::new("c"), &homes()).is_none());
    }

    #[test]
    fn toml_strings_cannot_end_early() {
        assert_eq!(toml("a\"\n\\b"), "\"a\\\"\\u000A\\\\b\"");
        assert!(args(&codex(Path::new("c"), &homes(), Some(&bridge()), "i", Way::Account)).iter().any(|a| a == r#"mcp_servers.qamra.command="C:\\Apps\\Qam ra\\qamra.exe""#));
    }

    #[test]
    fn only_a_real_program_with_a_full_path_is_found() {
        let there = |want: &'static str| move |p: &Path| p == Path::new(want);
        let (h, l) = (Path::new("/home"), Path::new("/local"));
        assert_eq!(find(Provider::Claude, h, l, "", &there("/home/.local/bin/claude.exe")), Some("/home/.local/bin/claude.exe".into()));
        assert_eq!(find(Provider::ChatGpt, h, l, ".;bin;/opt/x", &there("/opt/x/codex.exe")), Some("/opt/x/codex.exe".into()));
        assert_eq!(find(Provider::ChatGpt, h, l, ".;", &there("./codex.exe")), None);
        assert_eq!(find(Provider::ChatGpt, h, l, "/opt/x", &there("/opt/x/codex.cmd")), None);
    }

    #[test]
    fn versions_are_read() {
        assert_eq!(version_of("2.1.89 (Claude Code)"), Some((2, 1, 89)));
        assert_eq!(version_of("codex-cli 0.98.0-alpha.1"), Some((0, 98, 0)));
        assert_eq!(version_of("agy version v1.6"), Some((1, 6, 0)));
        assert_eq!(version_of("hello"), None);
        assert!(!new_enough(Provider::Gemini, (1, 5, 9)));
    }

    #[test]
    fn keys_of_another_provider_are_noticed() {
        assert!(key_shape(Provider::Claude, "sk-ant-aaaaaaaaaaaaaaaaaaaa").is_ok());
        assert!(key_shape(Provider::ChatGpt, "sk-ant-aaaaaaaaaaaaaaaaaaaa").is_err());
        assert!(key_shape(Provider::Gemini, "short").is_err());
        assert!(key_shape(Provider::Gemini, "has space in it aaaaaaaaaaaaa").is_err());
    }

    #[test]
    fn signers() {
        assert!(Provider::Claude.signer_ok("Anthropic, PBC"));
        assert!(!Provider::Claude.signer_ok("Not Anthropic"));
    }
}
