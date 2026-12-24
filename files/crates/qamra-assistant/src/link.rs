//! One linked provider at work: its client, the job it lives in, the pipe to our tools, and the desk behind that.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::driver::{Adopt, Session};
use crate::gate::Gate;
use crate::provider::{self, Bridge, Homes, Provider, Way};
use crate::talk::{Antigravity, Claude, Codex, Event, Talk, Trouble};
use crate::tools::{Desk, instructions};
use crate::pty::Pane;
use crate::screen::Colours;
use crate::win::Job;
use crate::{keys, mcp};

pub struct Link {
    pub provider: Provider,
    pub way: Way,
    exe: PathBuf,
    homes: Homes,
    bridge: Bridge,
    on: Arc<dyn Fn(Event) + Send + Sync>,
    // (in the order they end: the client, then its job, then the way to the tools)
    session: Option<Session>,
    screen: Option<Arc<Pane>>,
    job: Arc<Job>,
    _gate: Gate,
}

fn other(e: impl std::fmt::Display) -> Trouble {
    Trouble::Other(e.to_string())
}

impl Link {
    /// Makes everything ready. No client runs yet.
    pub fn new(provider: Provider, way: Way, exe: &Path, homes: Homes, desk: Arc<Desk>, on: impl Fn(Event) + Send + Sync + 'static) -> io::Result<Link> {
        for d in [&homes.work, &homes.codex, &homes.claude] {
            std::fs::create_dir_all(d)?;
        }
        let job = Arc::new(Job::new()?);
        let gate = Gate::open(job.clone(), move |line| mcp::answer(line, &desk))?;
        let bridge = Bridge { exe: std::env::current_exe()?, pipe: gate.name.clone(), key: gate.key.clone() };
        Ok(Link { provider, way, exe: exe.to_path_buf(), homes, bridge, on: Arc::new(on), session: None, screen: None, job, _gate: gate })
    }

    fn start(&mut self, resume: Option<String>) -> Result<(), Trouble> {
        let text = instructions(rf_core::qamra::arabic());
        let key = match self.way {
            Way::Key => Some(keys::load(self.provider).ok_or(Trouble::Key)?),
            Way::Account => None,
        };
        let (launch, talk): (_, Box<dyn Talk>) = match (self.provider, &key) {
            (Provider::ChatGpt, _) => (
                provider::codex(&self.exe, &self.homes, Some(&self.bridge), &text, self.way),
                // (a conversation of an earlier start is not taken up again: its thread may have other tools)
                Box::new(Codex::new(&self.homes.work.to_string_lossy())),
            ),
            (Provider::Claude, Some(k)) => (provider::claude_key(&self.exe, &self.homes, &self.bridge, &text, k, resume.as_deref()), Box::new(Claude::resume(resume))),
            // an account's Claude has its own screen: see `screen`
            (Provider::Claude, None) => return Err(other("Claude")),
            (Provider::Gemini, k) => {
                let file = provider::agy_mcp_file(&self.homes);
                file.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::write(&file, provider::agy_mcp(&self.bridge))).map_err(other)?;
                let preface = if resume.is_none() { text } else { String::new() };
                (provider::agy(&self.exe, &self.homes, k.as_deref(), resume.as_deref()), Box::new(Antigravity::resume(resume, preface)))
            }
        };
        let (job, on) = (self.job.clone(), self.on.clone());
        let adopt: Adopt = Arc::new(move |c| job.adopt(c));
        let s = Session::start(&launch, talk, Some(adopt), move |e| on(e))?;
        if self.provider == Provider::ChatGpt && key.is_some() {
            s.sign_in(key.as_deref());
        }
        self.session = Some(s);
        Ok(())
    }

    fn running(&self) -> bool {
        self.session.as_ref().is_some_and(Session::alive)
    }

    /// Asks. `conversation` is the one to go on with when a new start is needed.
    pub fn ask(&mut self, text: &str, conversation: Option<String>) -> Result<(), Trouble> {
        // (Claude answers one question per start)
        if !self.running() || self.provider == Provider::Claude {
            self.session = None;
            self.start(conversation)?;
        }
        if let Some(s) = &self.session {
            s.ask(text);
        }
        Ok(())
    }

    /// Starts the client without a question: Codex tells whether an account is linked.
    pub fn wake(&mut self) -> Result<(), Trouble> {
        if self.running() { Ok(()) } else { self.start(None) }
    }
    /// The provider's own page, for Codex.
    pub fn sign_in(&mut self) -> Result<(), Trouble> {
        self.wake()?;
        if let Some(s) = &self.session {
            s.sign_in(None);
        }
        Ok(())
    }
    /// Codex forgets the account it was given here. The others are the user's own programs: he signs out in them.
    pub fn sign_out(&mut self) {
        if self.provider == Provider::ChatGpt && self.way == Way::Account && self.wake().is_ok() {
            if let Some(s) = &self.session {
                s.sign_out();
            }
            std::thread::sleep(std::time::Duration::from_secs(2));
        }
    }
    pub fn stop(&self) {
        if let Some(s) = &self.session {
            s.stop();
        }
    }
    pub fn conversation(&self) -> Option<String> {
        self.session.as_ref().and_then(Session::conversation)
    }

    /// Claude Code's own screen, with our tools. The one that is open already, or a new one.
    pub fn screen(&mut self, size: (usize, usize), colours: Colours, dark: bool, on: impl Fn() + Send + Sync + 'static) -> io::Result<Arc<Pane>> {
        if let Some(p) = self.screen.as_ref().filter(|p| !p.ended()) {
            return Ok(p.clone());
        }
        let l = provider::claude_screen(&self.exe, &self.homes, &self.bridge, &instructions(rf_core::qamra::arabic()), dark);
        let p = Arc::new(Pane::start(&l, self.job.clone(), size.0, size.1, colours, on)?);
        self.screen = Some(p.clone());
        Ok(p)
    }
}

/// The client's own sign-in on a screen of its own, in a job of its own.
pub fn sign_in(provider: Provider, exe: &Path, homes: &Homes, size: (usize, usize), colours: Colours, on: impl Fn() + Send + Sync + 'static) -> io::Result<Arc<Pane>> {
    std::fs::create_dir_all(&homes.work)?;
    let l = provider::sign_in(provider, exe, homes).ok_or(io::ErrorKind::Unsupported)?;
    Ok(Arc::new(Pane::start(&l, Arc::new(Job::new()?), size.0, size.1, colours, on)?))
}

impl Drop for Link {
    fn drop(&mut self) {
        self.session = None;
        // (the page may still hold it, to show its last words)
        if let Some(p) = &self.screen {
            p.end();
        }
        if self.provider == Provider::Gemini {
            let _ = std::fs::remove_file(provider::agy_mcp_file(&self.homes));
        }
    }
}
