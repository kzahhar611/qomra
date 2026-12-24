//! What each client says and what we say to it, line by line. Nothing here starts a program: lines go in, events come out, so all of it
//! is tested with recorded shapes.
//!
//! Sources (read 2026-12-23): code.claude.com/docs/en/headless and cli-reference; developers.openai.com/codex/app-server and
//! config-reference; antigravity.google/docs/cli/headless, permissions and hooks.
//!
//! Second lock: the command line switches a client's own tools off ([`crate::provider`]). If one is used all the same (a newer version, a
//! setting we do not know), the client is ended here.

use std::collections::VecDeque;

use serde_json::{Value, json};

use crate::say;

#[derive(Clone, Debug, PartialEq)]
pub enum Trouble {
    SignIn,
    /// The API key was not accepted.
    Key,
    /// The account's or the key's limit or balance.
    Limit,
    Offline,
    /// The provider is overloaded.
    Busy,
    /// The client does not know an option we need.
    OldClient,
    /// Our tools could not be reached.
    NoTools,
    /// It used a tool of its own (its name).
    Forbidden(String),
    /// Anything else, in the provider's words.
    Other(String),
}

impl Trouble {
    /// (title, what to do)
    pub fn text(&self) -> (String, String) {
        match self {
            Trouble::SignIn => (say("محتاج تسجل الدخول تاني", "You need to sign in again"), say("الدخول عند المزود خلص أو اتلغى.", "Your sign-in with the provider ended.")),
            Trouble::Key => (say("المفتاح مش شغال", "The key did not work"), say("راجعه وجرّب تاني.", "Check it and try again.")),
            Trouble::Limit => (
                say("وصلت لحد الاستخدام في حسابك", "You reached your account limit"),
                say("الحد ده من المزود. فحص الجهاز العادي لسه شغال.", "The limit comes from your provider. The normal PC check still works."),
            ),
            Trouble::Offline => (
                say("مفيش إنترنت", "You are offline"),
                say("سؤالك محفوظ وهيتبعت لما ترجع وتوافق.", "Your question is saved. It is sent once you are back online and agree."),
            ),
            Trouble::Busy => (say("المزود مشغول دلوقتي", "The provider is busy right now"), say("جرّب بعد شوية.", "Try again in a little while.")),
            Trouble::OldClient => (say("برنامج المزود محتاج تحديث", "The provider's program needs an update"), say("حدّثه وجرّب تاني.", "Update it and try again.")),
            Trouble::NoTools => (
                say("المساعد مقدرش يوصل لأدوات قمرة", "The assistant could not reach Qomra's tools"),
                say("وقفناه قبل ما يعمل حاجة. جرّب تاني.", "We stopped it before it did anything. Try again."),
            ),
            Trouble::Forbidden(_) => (
                say("وقفنا المساعد", "We stopped the assistant"),
                say("حاول يستخدم أداة من بره قمرة، وده مش مسموح.", "It tried to use a tool from outside Qomra, which is not allowed."),
            ),
            Trouble::Other(why) => (say("المساعد ما كملش", "The assistant did not finish"), if why.is_empty() { say("جرّب تاني.", "Try again.") } else { crate::short(&crate::visible(why), 200) }),
        }
    }
}

/// Finds the plain meaning of an error text or code of any of the three.
pub fn trouble_of(text: &str) -> Trouble {
    let t = text.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| t.contains(w));
    if has(&["unknown option", "unknown flag", "flag provided but not defined", "unexpected argument", "unrecognized option", "unknown command"]) {
        Trouble::OldClient
    } else if has(&["invalid api key", "invalid x-api-key", "incorrect api key", "api key not valid", "invalid_api_key"]) {
        Trouble::Key
    } else if has(&["authentication", "unauthorized", "not logged in", "log in", "login", "oauth", "401"]) {
        Trouble::SignIn
    } else if has(&["usagelimitexceeded", "usage limit", "rate_limit", "rate limit", "quota", "billing", "credit balance", "limit reached", "account_on_hold", "429"]) {
        Trouble::Limit
    } else if has(&["enotfound", "econnrefused", "econnreset", "etimedout", "getaddrinfo", "no such host", "network", "offline", "dns", "connection failed", "httpconnectionfailed", "connection error", "unable to connect"]) {
        Trouble::Offline
    } else if has(&["overloaded", "server_error", "serveroverloaded", "503", "529", "internalservererror"]) {
        Trouble::Busy
    } else {
        Trouble::Other(crate::short(text.trim(), 300))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// It is up, with our tools.
    Ready,
    /// More of the answer.
    Text(String),
    /// It is trying again by itself.
    Retrying,
    /// Whether an account is linked in it.
    Account(bool),
    /// The provider's own sign-in page, to open in the browser.
    SignInPage(String),
    SignedIn(Result<(), String>),
    /// This answer is complete.
    Done,
    Stopped,
    Trouble(Trouble),
}

#[derive(Debug, Default, PartialEq)]
pub struct Out {
    pub events: Vec<Event>,
    /// Lines to write back.
    pub write: Vec<String>,
    /// End the client now.
    pub kill: bool,
}
impl Out {
    fn event(e: Event) -> Out {
        Out { events: vec![e], ..Out::default() }
    }
    fn stop(t: Trouble) -> Out {
        Out { events: vec![Event::Trouble(t)], write: Vec::new(), kill: true }
    }
}

pub trait Talk: Send {
    /// Written as soon as it runs.
    fn hello(&mut self) -> Vec<String> {
        Vec::new()
    }
    fn ask(&mut self, text: &str) -> Vec<String>;
    fn line(&mut self, line: &str) -> Out;
    /// Asks it to stop the answer. Empty: there is no way to ask, it is ended.
    fn interrupt(&mut self) -> Vec<String> {
        Vec::new()
    }
    /// One question per run: its input is closed after it.
    fn once(&self) -> bool {
        false
    }
    /// The provider's name for this conversation, to go on with it in a new run.
    fn conversation(&self) -> Option<String>;
    /// `key`: an API key; `None`: the provider's own sign-in page.
    fn sign_in(&mut self, _key: Option<&str>) -> Vec<String> {
        Vec::new()
    }
    fn sign_out(&mut self) -> Vec<String> {
        Vec::new()
    }
}

fn str_at<'a>(v: &'a Value, path: &str) -> &'a str {
    v.pointer(path).and_then(Value::as_str).unwrap_or("")
}

// ------------------------------------------------------------------------------------------------ Claude Code, print mode

/// `claude --bare -p --output-format stream-json`: one run per question, the question on stdin.
#[derive(Default)]
pub struct Claude {
    session: Option<String>,
    /// The message in hand came in pieces, so its whole copy is not shown again.
    streamed: bool,
    said: bool,
    /// The last reason it gave for trying again.
    last_error: String,
}
impl Claude {
    pub fn resume(session: Option<String>) -> Claude {
        Claude { session, ..Claude::default() }
    }
}
/// `EndConversation` only ends the conversation, and Claude Code keeps it whatever `--tools` says.
fn claude_tool_ok(name: &str) -> bool {
    name.starts_with("mcp__qamra__") || name == "EndConversation"
}

impl Talk for Claude {
    fn ask(&mut self, text: &str) -> Vec<String> {
        vec![text.to_string()]
    }
    fn once(&self) -> bool {
        true
    }
    fn conversation(&self) -> Option<String> {
        self.session.clone()
    }
    fn line(&mut self, line: &str) -> Out {
        let Ok(v) = serde_json::from_str::<Value>(line) else { return Out::default() };
        match str_at(&v, "/type") {
            "system" => match str_at(&v, "/subtype") {
                "init" => {
                    if let Some(id) = v["session_id"].as_str() {
                        self.session = Some(id.to_string());
                    }
                    if let Some(own) = v["tools"].as_array().into_iter().flatten().filter_map(Value::as_str).find(|t| !claude_tool_ok(t)) {
                        return Out::stop(Trouble::Forbidden(own.to_string()));
                    }
                    let up = v["mcp_servers"].as_array().into_iter().flatten().any(|s| s["name"] == "qamra" && s["status"] == "connected");
                    // (this comes before the first request to the model: nothing was spent)
                    if up { Out::event(Event::Ready) } else { Out::stop(Trouble::NoTools) }
                }
                "api_retry" => {
                    self.last_error = str_at(&v, "/error").to_string();
                    Out::event(Event::Retrying)
                }
                _ => Out::default(),
            },
            "stream_event" => {
                if str_at(&v, "/event/type") == "message_start" {
                    self.streamed = false;
                }
                if str_at(&v, "/event/delta/type") == "text_delta" {
                    let text = str_at(&v, "/event/delta/text");
                    // two messages of one answer (before and after a tool) are two paragraphs
                    let gap = if self.said && !self.streamed { "\n\n" } else { "" };
                    self.streamed = true;
                    self.said = true;
                    return Out::event(Event::Text(format!("{gap}{text}")));
                }
                Out::default()
            }
            "assistant" => {
                let mut out = Out::default();
                for b in v.pointer("/message/content").and_then(Value::as_array).into_iter().flatten() {
                    match str_at(b, "/type") {
                        "tool_use" if !claude_tool_ok(str_at(b, "/name")) => return Out::stop(Trouble::Forbidden(str_at(b, "/name").to_string())),
                        "text" if !self.streamed => {
                            let gap = if self.said { "\n\n" } else { "" };
                            self.said = true;
                            out.events.push(Event::Text(format!("{gap}{}", str_at(b, "/text"))));
                        }
                        _ => {}
                    }
                }
                out
            }
            "result" => {
                self.said = false;
                self.streamed = false;
                if v["is_error"] == true || str_at(&v, "/subtype").starts_with("error") {
                    let said = format!("{} {}", self.last_error, str_at(&v, "/result"));
                    // with a key there is no sign-in to repeat: it is the key
                    let t = match trouble_of(&said) {
                        Trouble::SignIn => Trouble::Key,
                        t => t,
                    };
                    return Out::event(Event::Trouble(t));
                }
                Out::event(Event::Done)
            }
            _ => Out::default(),
        }
    }
}

// ------------------------------------------------------------------------------------------------ Codex app-server

/// `codex app-server`: one run for the whole chat.
pub struct Codex {
    cwd: String,
    next: u64,
    /// The numbers of requests in flight and what they were.
    waiting: Vec<(u64, Asked)>,
    thread: Option<String>,
    turn: Option<String>,
    queue: VecDeque<String>,
    said: bool,
    item: String,
    /// Stop was pressed before the turn had a number.
    stop_early: bool,
    /// It answered our hello: nothing else may be asked before that.
    up: bool,
    /// A sign-in to send once it is up: `Some(key)` or the browser way.
    sign_in: Option<Option<String>>,
    /// A key was sent and not answered yet: questions wait for it.
    signing: bool,
}
#[derive(Clone, Copy, PartialEq)]
enum Asked {
    Hello,
    Account,
    Thread,
    Turn,
    Login,
    Other,
}

impl Codex {
    pub fn new(cwd: &str) -> Codex {
        Codex { cwd: cwd.into(), next: 1, waiting: Vec::new(), thread: None, turn: None, queue: VecDeque::new(), said: false, item: String::new(), stop_early: false, up: false, sign_in: None, signing: false }
    }
    fn request(&mut self, what: Asked, method: &str, params: Value) -> String {
        let id = self.next;
        self.next += 1;
        self.waiting.push((id, what));
        json!({"method": method, "id": id, "params": params}).to_string()
    }
    fn turn_start(&mut self, thread: &str, text: &str) -> String {
        self.said = false;
        self.request(Asked::Turn, "turn/start", json!({"threadId": thread, "input": [{"type": "text", "text": text}]}))
    }
    /// Begins the conversation when there is a question for it and nothing to wait for.
    fn begin(&mut self) -> Vec<String> {
        if !self.up || self.signing || self.queue.is_empty() || self.waiting.iter().any(|w| w.1 == Asked::Thread) {
            return Vec::new();
        }
        let cwd = self.cwd.clone();
        // "on-request": what the read-only sandbox does not allow must be asked for, and we answer no. ("untrusted", which asked for
        // everything, is retired.) Its shell is switched off on the command line in any case.
        vec![self.request(Asked::Thread, "thread/start", json!({"cwd": cwd, "approvalPolicy": "on-request", "sandbox": "read-only", "serviceName": "qamra"}))]
    }
    fn log_in(&mut self, key: Option<String>) -> String {
        let params = match key {
            Some(k) => {
                self.signing = true;
                json!({"type": "apiKey", "apiKey": k})
            }
            None => json!({"type": "chatgpt"}),
        };
        self.request(Asked::Login, "account/login/start", params)
    }
    fn account(&mut self) -> String {
        self.request(Asked::Account, "account/read", json!({"refreshToken": false}))
    }
    fn reply(&mut self, id: u64, v: &Value) -> Out {
        let Some(at) = self.waiting.iter().position(|w| w.0 == id) else { return Out::default() };
        let what = self.waiting.remove(at).1;
        if let Some(e) = v.get("error") {
            let text = str_at(e, "/message").to_string();
            return match what {
                Asked::Login => {
                    if std::mem::take(&mut self.signing) {
                        // a key that is refused: the question goes no further
                        self.queue.clear();
                        return Out { events: vec![Event::SignedIn(Err(text)), Event::Trouble(Trouble::Key)], ..Out::default() };
                    }
                    Out::event(Event::SignedIn(Err(text)))
                }
                Asked::Other => Out::default(),
                // our tools are marked as required: without them no thread starts
                Asked::Thread if text.to_lowercase().contains("mcp") => Out::stop(Trouble::NoTools),
                _ => Out::event(Event::Trouble(trouble_of(&text))),
            };
        }
        let r = &v["result"];
        match what {
            Asked::Hello => {
                self.up = true;
                let mut write = vec![json!({"method": "initialized", "params": {}}).to_string()];
                write.push(match self.sign_in.take() {
                    Some(key) => self.log_in(key),
                    None => self.account(),
                });
                write.extend(self.begin());
                Out { write, ..Out::default() }
            }
            Asked::Account => Out::event(Event::Account(r["account"].is_object())),
            Asked::Thread => {
                let Some(id) = r.pointer("/thread/id").and_then(Value::as_str).map(str::to_string) else {
                    return Out::event(Event::Trouble(Trouble::OldClient));
                };
                self.thread = Some(id.clone());
                let mut out = Out::event(Event::Ready);
                if let Some(text) = self.queue.pop_front() {
                    out.write.push(self.turn_start(&id, &text));
                }
                out
            }
            Asked::Turn => {
                self.turn = r.pointer("/turn/id").and_then(Value::as_str).map(str::to_string);
                Out { write: if self.stop_early { self.interrupt() } else { Vec::new() }, ..Out::default() }
            }
            Asked::Login => match r["authUrl"].as_str() {
                Some(url) if openai_page(url) => Out::event(Event::SignInPage(url.to_string())),
                Some(_) => Out::event(Event::SignedIn(Err(say("صفحة الدخول مش من OpenAI.", "The sign-in page is not OpenAI's.")))),
                // (a key is taken at once, with no page)
                None => {
                    self.signing = false;
                    Out { events: vec![Event::SignedIn(Ok(()))], write: self.begin(), ..Out::default() }
                }
            },
            Asked::Other => Out::default(),
        }
    }
}

/// The page is opened in the user's browser only when it is OpenAI's own.
fn openai_page(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else { return false };
    let host = rest.split(['/', '?', '#']).next().unwrap_or("").to_lowercase();
    !url.chars().any(|c| c.is_control() || c.is_whitespace() || matches!(c, '"' | '\\' | '<' | '>'))
        && (host == "chatgpt.com" || host == "openai.com" || host.ends_with(".openai.com"))
}

/// Its own ways to act: a command, a file change, the web, another agent, somebody else's MCP server.
fn codex_forbidden(item: &Value) -> Option<String> {
    let kind = str_at(item, "/type");
    if kind == "mcpToolCall" {
        let server = str_at(item, "/server");
        return (server != "qamra").then(|| format!("{server}/{}", str_at(item, "/tool")));
    }
    let k = kind.to_lowercase();
    (["execution", "change", "toolcall", "search", "imageview", "imagegeneration"].iter().any(|w| k.contains(w))).then(|| kind.to_string())
}

impl Talk for Codex {
    fn hello(&mut self) -> Vec<String> {
        vec![self.request(Asked::Hello, "initialize", json!({"clientInfo": {"name": "qamra", "title": "Qomra", "version": env!("CARGO_PKG_VERSION")}}))]
    }
    fn ask(&mut self, text: &str) -> Vec<String> {
        self.stop_early = false;
        if let Some(t) = self.thread.clone() {
            return vec![self.turn_start(&t, text)];
        }
        self.queue.push_back(text.to_string());
        self.begin()
    }
    fn interrupt(&mut self) -> Vec<String> {
        match (self.thread.clone(), self.turn.clone()) {
            (Some(t), Some(turn)) => vec![self.request(Asked::Other, "turn/interrupt", json!({"threadId": t, "turnId": turn}))],
            _ => {
                self.stop_early = true;
                Vec::new()
            }
        }
    }
    fn conversation(&self) -> Option<String> {
        self.thread.clone()
    }
    fn sign_in(&mut self, key: Option<&str>) -> Vec<String> {
        let key = key.map(str::to_string);
        if self.up {
            return vec![self.log_in(key)];
        }
        self.signing = key.is_some();
        self.sign_in = Some(key);
        Vec::new()
    }
    fn sign_out(&mut self) -> Vec<String> {
        vec![self.request(Asked::Other, "account/logout", json!({}))]
    }

    fn line(&mut self, line: &str) -> Out {
        let Ok(v) = serde_json::from_str::<Value>(line) else { return Out::default() };
        let Some(method) = v["method"].as_str() else {
            return v["id"].as_u64().map(|id| self.reply(id, &v)).unwrap_or_default();
        };
        if let Some(id) = v.get("id") {
            // it asks us for something. Whatever it is, the answer is no.
            let result = match method {
                "item/commandExecution/requestApproval" | "item/fileChange/requestApproval" => json!({"decision": "decline"}),
                "item/permissions/requestApproval" => json!({"permissions": {}, "scope": "turn"}),
                "mcpServer/elicitation/request" => json!({"action": "decline", "content": null}),
                _ => return Out { write: vec![json!({"id": id, "error": {"code": -32601, "message": "Not available"}}).to_string()], ..Out::default() },
            };
            return Out { write: vec![json!({"id": id, "result": result}).to_string()], ..Out::default() };
        }
        let p = &v["params"];
        match method {
            "item/started" | "item/completed" => match codex_forbidden(&p["item"]) {
                Some(what) => Out::stop(Trouble::Forbidden(what)),
                None => Out::default(),
            },
            "item/agentMessage/delta" => {
                let item = str_at(p, "/itemId").to_string();
                let gap = if self.said && item != self.item { "\n\n" } else { "" };
                self.said = true;
                self.item = item;
                Out::event(Event::Text(format!("{gap}{}", str_at(p, "/delta"))))
            }
            "turn/completed" => {
                self.turn = None;
                self.said = false;
                match str_at(p, "/turn/status") {
                    "failed" => {
                        let info = p.pointer("/turn/error/codexErrorInfo").map(Value::to_string).unwrap_or_default();
                        Out::event(Event::Trouble(match trouble_of(&info) {
                            Trouble::Other(_) => trouble_of(str_at(p, "/turn/error/message")),
                            t => t,
                        }))
                    }
                    "interrupted" => Out::event(Event::Stopped),
                    _ => Out::event(Event::Done),
                }
            }
            "error" if p["willRetry"] == true => Out::event(Event::Retrying),
            "account/login/completed" => {
                let ok = p["success"] == true;
                let mut out = Out::event(Event::SignedIn(if ok { Ok(()) } else { Err(str_at(p, "/error").to_string()) }));
                if ok {
                    out.write.push(self.account());
                }
                out
            }
            _ => Out::default(),
        }
    }
}

// ------------------------------------------------------------------------------------------------ Antigravity CLI

/// `agy --input-format stream-json --output-format stream-json`.
#[derive(Default)]
pub struct Antigravity {
    conversation: Option<String>,
    /// Told once, before the first question: this client has no option for it.
    pub preface: String,
    step: i64,
    said: bool,
}

/// Its tools that the session's deny rules cover: they may be asked for, and come back refused.
const AGY_DENIED: [&str; 12] =
    ["run_command", "read_file", "write_file", "edit_file", "view_file", "write_to_file", "replace_file_content", "read_url", "read_url_content", "execute_url", "list_dir", "grep_search"];
/// These only talk.
const AGY_HARMLESS: [&str; 2] = ["ask_question", "ask_permission"];

fn agy_forbidden(s: &Value) -> Option<String> {
    let name = s["tool_name"].as_str().or_else(|| s.pointer("/tool_info/name").and_then(Value::as_str)).unwrap_or("");
    if name.starts_with("mcp_qamra_") || AGY_HARMLESS.contains(&name) {
        return None;
    }
    let done = s["state"] == "DONE";
    if matches!(name, "call_mcp_tool" | "list_resources" | "read_resource") {
        // its parameters may only be there at the end
        return match s.pointer("/tool_info/parameters/ServerName").and_then(Value::as_str) {
            Some("qamra") => None,
            Some(other) => Some(other.to_string()),
            None if !done => None,
            None => Some(name.to_string()),
        };
    }
    if AGY_DENIED.contains(&name) {
        let refused = s.pointer("/tool_info/error").is_some_and(|e| !e.is_null());
        return (done && !refused).then(|| name.to_string());
    }
    Some(name.to_string())
}

impl Antigravity {
    pub fn resume(conversation: Option<String>, preface: String) -> Antigravity {
        Antigravity { conversation, preface, step: -1, said: false }
    }
}

impl Talk for Antigravity {
    fn ask(&mut self, text: &str) -> Vec<String> {
        let preface = std::mem::take(&mut self.preface);
        let content = if preface.is_empty() { text.to_string() } else { format!("{preface}\n\n---\n\n{text}") };
        vec![json!({"event": "user", "message": {"content": content}}).to_string()]
    }
    fn conversation(&self) -> Option<String> {
        self.conversation.clone()
    }
    fn line(&mut self, line: &str) -> Out {
        let Ok(v) = serde_json::from_str::<Value>(line) else { return Out::default() };
        let id = ["/conversation_id", "/step_update/conversation_id", "/result/conversation_id"].iter().map(|p| str_at(&v, p)).find(|s| !s.is_empty());
        if let Some(id) = id {
            self.conversation = Some(id.to_string());
        }
        match str_at(&v, "/event") {
            "init" => {
                if str_at(&v, "/init/permission_mode") == "always-proceed" {
                    // the user's own setting lets everything through: our deny rules still hold, but nothing else would
                    return Out::stop(Trouble::Forbidden("always-proceed".into()));
                }
                Out::event(Event::Ready)
            }
            "step_update" => {
                let s = &v["step_update"];
                match str_at(s, "/step_type") {
                    "tool" => match agy_forbidden(s) {
                        Some(name) => Out::stop(Trouble::Forbidden(name)),
                        None => Out::default(),
                    },
                    _ if s.get("subagent_info").is_some_and(|i| !i.is_null()) => Out::stop(Trouble::Forbidden("subagent".into())),
                    "agent_response" => {
                        let text = str_at(s, "/text_delta");
                        if text.is_empty() {
                            return Out::default();
                        }
                        let step = s["step_index"].as_i64().unwrap_or(-1);
                        let gap = if self.said && step != self.step { "\n\n" } else { "" };
                        self.said = true;
                        self.step = step;
                        Out::event(Event::Text(format!("{gap}{text}")))
                    }
                    _ => Out::default(),
                }
            }
            "result" => {
                self.said = false;
                match str_at(&v, "/result/status") {
                    "SUCCESS" => Out::event(Event::Done),
                    "CANCELED" | "INTERRUPTED" => Out::event(Event::Stopped),
                    _ => Out::event(Event::Trouble(trouble_of(str_at(&v, "/result/error")))),
                }
            }
            _ => Out::default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn feed(t: &mut dyn Talk, lines: &[Value]) -> (Vec<Event>, bool) {
        let (mut all, mut kill) = (Vec::new(), false);
        for l in lines {
            let o = t.line(&l.to_string());
            all.extend(o.events);
            kill |= o.kill;
        }
        (all, kill)
    }
    fn text(e: &[Event]) -> String {
        e.iter().filter_map(|e| if let Event::Text(t) = e { Some(t.as_str()) } else { None }).collect()
    }
    fn claude_init(tools: Value, status: &str) -> Value {
        json!({"type":"system","subtype":"init","session_id":"s1","tools":tools,"mcp_servers":[{"name":"qamra","status":status}]})
    }

    #[test]
    fn claude_streams_an_answer_once() {
        let mut c = Claude::default();
        let delta = |t: &str| json!({"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":t}}});
        let start = json!({"type":"stream_event","event":{"type":"message_start"}});
        let (e, kill) = feed(&mut c, &[
            claude_init(json!(["mcp__qamra__drives", "EndConversation"]), "connected"),
            start.clone(), delta("أهلا"), delta(" بيك"),
            json!({"type":"assistant","message":{"content":[{"type":"text","text":"أهلا بيك"},{"type":"tool_use","name":"mcp__qamra__drives"}]}}),
            start, delta("تمام"),
            json!({"type":"result","subtype":"success","is_error":false}),
        ]);
        assert!(!kill);
        assert_eq!(text(&e), "أهلا بيك\n\nتمام");
        assert_eq!((e.first(), e.last()), (Some(&Event::Ready), Some(&Event::Done)));
        assert_eq!(c.conversation().as_deref(), Some("s1"));
    }

    #[test]
    fn claude_with_a_tool_of_its_own_is_ended() {
        for tools in [json!(["Bash", "mcp__qamra__drives"]), json!(["mcp__other__x"])] {
            assert!(feed(&mut Claude::default(), &[claude_init(tools, "connected")]).1);
        }
        assert!(feed(&mut Claude::default(), &[json!({"type":"assistant","message":{"content":[{"type":"tool_use","name":"Write"}]}})]).1);
        assert_eq!(feed(&mut Claude::default(), &[claude_init(json!([]), "failed")]).0, vec![Event::Trouble(Trouble::NoTools)]);
    }

    #[test]
    fn claude_errors_in_plain_kinds() {
        let r = |error: &str, result: &str| {
            feed(&mut Claude::default(), &[json!({"type":"system","subtype":"api_retry","error":error}), json!({"type":"result","subtype":"success","is_error":true,"result":result})]).0.pop().unwrap()
        };
        assert_eq!(r("authentication_failed", ""), Event::Trouble(Trouble::Key));
        assert_eq!(r("rate_limit", ""), Event::Trouble(Trouble::Limit));
        assert_eq!(r("overloaded", ""), Event::Trouble(Trouble::Busy));
        assert_eq!(r("unknown", "getaddrinfo ENOTFOUND api.anthropic.com"), Event::Trouble(Trouble::Offline));
    }

    #[test]
    fn codex_says_hello_then_waits_for_its_thread() {
        let mut c = Codex::new("C:\\w");
        assert!(c.hello()[0].contains("initialize"));
        let o = c.line(r#"{"id":1,"result":{}}"#);
        assert!(o.write[0].contains("initialized") && o.write[1].contains("account/read"));
        assert_eq!(c.line(r#"{"id":2,"result":{"account":{"type":"chatgpt","planType":"plus"}}}"#).events, vec![Event::Account(true)]);
        let w = c.ask("one");
        assert!(w[0].contains("thread/start") && w[0].contains("read-only") && w[0].contains("on-request"));
        let o = c.line(r#"{"id":3,"result":{"thread":{"id":"t1"}}}"#);
        assert_eq!(o.events, vec![Event::Ready]);
        assert!(o.write[0].contains("turn/start") && o.write[0].contains("one"));
        assert!(c.interrupt().is_empty(), "the turn has no number yet");
        assert!(c.line(r#"{"id":4,"result":{"turn":{"id":"u1"}}}"#).write[0].contains("turn/interrupt"));
        assert_eq!(c.line(r#"{"method":"turn/completed","params":{"turn":{"status":"interrupted"}}}"#).events, vec![Event::Stopped]);
        assert!(c.ask("two")[0].contains("\"threadId\":\"t1\""));
    }

    #[test]
    fn a_question_waits_for_the_hello_and_for_the_key() {
        let mut c = Codex::new("w");
        c.hello();
        assert!(c.sign_in(Some("sk-1")).is_empty() && c.ask("q").is_empty());
        let w = c.line(r#"{"id":1,"result":{}}"#).write;
        assert!(w.len() == 2 && w[1].contains("account/login/start") && w[1].contains("sk-1"), "{w:?}");
        let mut refused = Codex::new("w");
        refused.hello();
        refused.sign_in(Some("bad"));
        refused.ask("q");
        refused.line(r#"{"id":1,"result":{}}"#);
        let o = refused.line(r#"{"id":2,"error":{"message":"no"}}"#);
        assert!(o.write.is_empty() && o.events.contains(&Event::Trouble(Trouble::Key)));
        assert!(c.line(r#"{"id":2,"result":{"type":"apiKey"}}"#).write[0].contains("thread/start"));
    }

    #[test]
    fn codex_text_and_limits() {
        let mut c = Codex::new("w");
        let d = |i: &str, t: &str| json!({"method":"item/agentMessage/delta","params":{"itemId":i,"delta":t}});
        let (e, _) = feed(&mut c, &[d("1", "a"), d("1", "b"), d("2", "c"), json!({"method":"turn/completed","params":{"turn":{"status":"completed"}}})]);
        assert_eq!(text(&e), "ab\n\nc");
        let f = |info: Value, m: &str| Codex::new("w").line(&json!({"method":"turn/completed","params":{"turn":{"status":"failed","error":{"message":m,"codexErrorInfo":info}}}}).to_string()).events.remove(0);
        assert_eq!(f(json!("usageLimitExceeded"), "x"), Event::Trouble(Trouble::Limit));
        assert_eq!(f(json!("unauthorized"), "x"), Event::Trouble(Trouble::SignIn));
        assert_eq!(f(json!({"httpConnectionFailed":{"httpStatusCode":null}}), "x"), Event::Trouble(Trouble::Offline));
    }

    #[test]
    fn codex_gets_no_for_every_question_and_is_ended_when_it_acts() {
        for m in ["item/commandExecution/requestApproval", "item/fileChange/requestApproval", "mcpServer/elicitation/request"] {
            let o = Codex::new("w").line(&json!({"id":7,"method":m,"params":{}}).to_string());
            assert!(o.write[0].contains("decline"), "{m}");
        }
        assert!(Codex::new("w").line(r#"{"id":7,"method":"something/new","params":{}}"#).write[0].contains("error"));
        for (item, bad) in [
            (json!({"type":"commandExecution"}), true),
            (json!({"type":"fileChange"}), true),
            (json!({"type":"webSearch"}), true),
            (json!({"type":"collabToolCall"}), true),
            (json!({"type":"mcpToolCall","server":"other","tool":"x"}), true),
            (json!({"type":"mcpToolCall","server":"qamra","tool":"drives"}), false),
            (json!({"type":"agentMessage"}), false),
            (json!({"type":"reasoning"}), false),
        ] {
            assert_eq!(feed(&mut Codex::new("w"), &[json!({"method":"item/started","params":{"item":item}})]).1, bad, "{item}");
        }
    }

    #[test]
    fn only_openais_own_page_is_opened() {
        let mut c = Codex::new("w");
        c.up = true;
        c.sign_in(None);
        let o = c.line(r#"{"id":1,"result":{"loginId":"l","authUrl":"https://auth.openai.com/oauth?x=1"}}"#);
        assert!(matches!(&o.events[0], Event::SignInPage(_)));
        for bad in ["http://auth.openai.com/", "https://auth.openai.com.evil.com/", "https://evil.com/openai.com", "https://openai.com@evil.com/", "file:///C:/x", "https://auth.openai.com/\" & calc"] {
            assert!(!openai_page(bad), "{bad}");
        }
    }

    #[test]
    fn antigravity_streams_and_goes_on() {
        let mut a = Antigravity::resume(None, "RULES".into());
        assert!(a.ask("q1")[0].contains("RULES"));
        assert!(!a.ask("q2")[0].contains("RULES"));
        let s = |i: i64, t: &str| json!({"event":"step_update","step_update":{"conversation_id":"c1","step_index":i,"state":"ACTIVE","step_type":"agent_response","text_delta":t}});
        let (e, kill) = feed(&mut a, &[
            json!({"event":"init","conversation_id":"c1","init":{"tools":["run_command"],"permission_mode":"request-review"}}),
            s(1, "ap"), s(1, "ple"),
            json!({"event":"step_update","step_update":{"state":"DONE","step_type":"tool","tool_name":"call_mcp_tool","tool_info":{"parameters":{"ServerName":"qamra","ToolName":"drives"}}}}),
            s(3, "pie"),
            json!({"event":"result","result":{"status":"SUCCESS"}}),
        ]);
        assert!(!kill);
        assert_eq!(text(&e), "apple\n\npie");
        assert_eq!(a.conversation().as_deref(), Some("c1"));
    }

    #[test]
    fn antigravity_own_tools() {
        let run = |s: Value| feed(&mut Antigravity::default(), &[json!({"event":"step_update","step_update":s})]).1;
        let tool = |name: &str, state: &str, info: Value| json!({"step_type":"tool","tool_name":name,"state":state,"tool_info":info});
        assert!(run(tool("run_command", "DONE", json!({"output":"x"}))));
        assert!(!run(tool("run_command", "DONE", json!({"error":{"type":"denied"}}))), "refused by our rules: nothing happened");
        assert!(run(tool("search_web", "ACTIVE", json!({}))));
        assert!(run(tool("brand_new_tool", "ACTIVE", json!({}))));
        assert!(run(tool("call_mcp_tool", "ACTIVE", json!({"parameters":{"ServerName":"github"}}))));
        assert!(run(json!({"step_type":"subagent","state":"ACTIVE","subagent_info":{"subagents":[]}})));
        assert!(feed(&mut Antigravity::default(), &[json!({"event":"init","init":{"permission_mode":"always-proceed"}})]).1);
    }

    #[test]
    fn noise_is_passed_over() {
        for l in ["", "Update available!", "{", "null", "[1]", "{\"type\":5}"] {
            assert_eq!(Claude::default().line(l), Out::default());
            assert_eq!(Codex::new("w").line(l), Out::default());
            assert_eq!(Antigravity::default().line(l), Out::default());
        }
    }

    #[test]
    fn an_old_client_is_named_as_such() {
        assert_eq!(trouble_of("error: unknown option '--strict-mcp-config'"), Trouble::OldClient);
        assert_eq!(trouble_of("flag provided but not defined: -settings"), Trouble::OldClient);
    }
}
