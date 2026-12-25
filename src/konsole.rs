//! Talks to Konsole over D-Bus and reads /proc to find out what each tab is running.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

const WINDOW: &str = "org.kde.konsole.Window";
const SESSION: &str = "org.kde.konsole.Session";
pub const ACCOUNT_CHECK_OFF: &str = "CLAUDE_CODE_DISABLE_ACCOUNT_DIALOG";

/// What a tab was running when it was captured.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Program {
    Shell,
    /// `config` is CLAUDE_CONFIG_DIR: it decides the account (None = the default one).
    Claude {
        id: Option<String>,
        name: Option<String>,
        config: Option<String>,
        /// Set when the conversation belongs to another account (see `resumed_file`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        file: Option<String>,
        /// Whether it was started with Claude's own account check turned off.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        no_account_check: bool,
    },
    Agy { id: Option<String> },
    /// Anything else: offered again as a typed command, never run by itself.
    Command { line: String },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Tab {
    /// Only set when the tab has a fixed, hand-given title.
    pub title: Option<String>,
    pub cwd: String,
    pub program: Program,
}

/// A Konsole window that is open right now.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WindowRef {
    pub pid: u32,
    /// Start time of the process, so a reused pid is never mistaken for it.
    pub start: u64,
    pub path: String,
}

#[derive(Clone, Debug)]
pub struct LiveWindow {
    pub at: WindowRef,
    pub tabs: Vec<Tab>,
    /// Agents that say they are in the middle of something.
    pub busy: usize,
    /// agy doesn't say whether it is working.
    pub unknown: usize,
}

impl Program {
    pub fn conversation(&self) -> Option<&str> {
        match self {
            Program::Claude { id, .. } | Program::Agy { id } => id.as_deref(),
            _ => None,
        }
    }
    pub fn is_agent(&self) -> bool {
        matches!(self, Program::Claude { .. } | Program::Agy { .. })
    }
}

// ---------------------------------------------------------------- D-Bus

fn busctl(args: &[&str]) -> Option<String> {
    let out = Command::new("busctl")
        .args(["--user", "--timeout=3"])
        .args(args)
        .stderr(Stdio::null())
        .output()
        .ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

fn call(service: &str, path: &str, iface: &str, method: &str, args: &[&str]) -> Option<Value> {
    let mut full = vec!["--json=short", "call", service, path, iface, method];
    full.extend(args);
    let v: Value = serde_json::from_str(&busctl(&full)?).ok()?;
    v.get("data")?.get(0).cloned()
}

fn service(pid: u32) -> String {
    format!("org.kde.konsole-{pid}")
}

fn konsole_pids() -> Vec<u32> {
    let mut pids: Vec<u32> = busctl(&["--no-legend", "--no-pager", "list"])
        .unwrap_or_default()
        .lines()
        .filter_map(|l| l.split_whitespace().next()?.strip_prefix("org.kde.konsole-")?.parse().ok())
        .collect();
    pids.sort();
    pids.dedup();
    pids
}

fn window_paths(pid: u32) -> Vec<String> {
    busctl(&["--list", "--no-pager", "tree", &service(pid)])
        .unwrap_or_default()
        .lines()
        .map(str::trim)
        .filter(|l| l.strip_prefix("/Windows/").is_some_and(|n| n.parse::<u32>().is_ok()))
        // Konsole keeps the object of a closed window around, without tabs.
        .filter(|path| {
            call(&service(pid), path, WINDOW, "sessionList", &[])
                .is_some_and(|l| l.as_array().is_some_and(|l| !l.is_empty()))
        })
        .map(String::from)
        .collect()
}

// ---------------------------------------------------------------- /proc

struct Procs {
    children: HashMap<u32, Vec<u32>>,
}

impl Procs {
    fn read() -> Self {
        let mut children: HashMap<u32, Vec<u32>> = HashMap::new();
        for e in fs::read_dir("/proc").into_iter().flatten().flatten() {
            if let Some(pid) = e.file_name().to_str().and_then(|n| n.parse().ok()) {
                if let Some(parent) = stat(pid).map(|s| s.0) {
                    children.entry(parent).or_default().push(pid);
                }
            }
        }
        children.values_mut().for_each(|c| c.sort());
        Self { children }
    }

    /// The process and everything under it, nearest first.
    fn tree(&self, root: u32) -> Vec<u32> {
        let mut all = vec![root];
        let mut i = 0;
        while i < all.len() {
            all.extend(self.children.get(&all[i]).into_iter().flatten());
            i += 1;
        }
        all
    }
}

/// (parent pid, start time)
fn stat(pid: u32) -> Option<(u32, u64)> {
    let s = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let f: Vec<&str> = s.rsplit_once(')')?.1.split_whitespace().collect();
    Some((f.get(1)?.parse().ok()?, f.get(19)?.parse().ok()?))
}

fn comm(pid: u32) -> String {
    fs::read_to_string(format!("/proc/{pid}/comm")).unwrap_or_default().trim().to_string()
}

fn cmdline(pid: u32) -> Vec<String> {
    let raw = fs::read(format!("/proc/{pid}/cmdline")).unwrap_or_default();
    let mut v: Vec<String> =
        raw.split(|b| *b == 0).map(|a| String::from_utf8_lossy(a).into_owned()).collect();
    v.pop();
    v
}

fn env_var(pid: u32, name: &str) -> Option<String> {
    let raw = fs::read(format!("/proc/{pid}/environ")).ok()?;
    raw.split(|b| *b == 0).find_map(|kv| {
        let kv = String::from_utf8_lossy(kv);
        let (k, v) = kv.split_once('=')?;
        (k == name && !v.is_empty()).then(|| v.to_string())
    })
}

fn cwd(pid: u32) -> Option<String> {
    let p = fs::read_link(format!("/proc/{pid}/cwd")).ok()?;
    p.is_dir().then(|| p.to_string_lossy().into_owned())
}

pub fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| "/".into())
}

pub fn is_uuid(s: &str) -> bool {
    s.len() == 36
        && s.bytes().enumerate().all(|(i, b)| match i {
            8 | 13 | 18 | 23 => b == b'-',
            _ => b.is_ascii_hexdigit(),
        })
}

fn shell_quote(a: &str) -> String {
    let plain = |c: char| c.is_alphanumeric() || "-_./=:,@%+".contains(c);
    if !a.is_empty() && a.chars().all(plain) {
        a.to_string()
    } else {
        format!("'{}'", a.replace('\'', r"'\''"))
    }
}

// ---------------------------------------------------------------- agents

struct Found {
    program: Program,
    cwd: Option<String>,
    busy: bool,
}

/// Claude Code keeps `<config>/sessions/<pid>.json` for each running session.
fn claude(pid: u32) -> Option<Found> {
    if comm(pid) != "claude" {
        return None;
    }
    let config = env_var(pid, "CLAUDE_CONFIG_DIR");
    let dir = config.as_ref().map(PathBuf::from).unwrap_or_else(|| home().join(".claude"));
    let info: Value = fs::read(dir.join(format!("sessions/{pid}.json")))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or(Value::Null);
    let text = |k: &str| info.get(k).and_then(Value::as_str).map(String::from);
    // Nothing has been said yet: there is no conversation on disk to go back to.
    let id = text("sessionId").filter(|id| is_uuid(id));
    let file = id.as_ref().and_then(|id| resumed_file(pid, id));
    let id = id.filter(|id| file.is_some() || has_transcript(&dir, id));
    Some(Found {
        busy: text("status").is_some_and(|s| s != "idle"),
        cwd: text("cwd").filter(|c| Path::new(c).is_dir()),
        program: Program::Claude {
            id,
            name: text("name"),
            config,
            file,
            no_account_check: env_var(pid, ACCOUNT_CHECK_OFF).is_some(),
        },
    })
}

/// Whether the conversation is saved under this account.
fn has_transcript(config: &Path, id: &str) -> bool {
    fs::read_dir(config.join("projects"))
        .into_iter()
        .flatten()
        .flatten()
        .any(|p| p.path().join(format!("{id}.jsonl")).exists())
}

/// The conversation's file, if Claude was started on that file rather than on an id. That is how
/// a conversation is continued on an account it doesn't belong to.
fn resumed_file(pid: u32, id: &str) -> Option<String> {
    let name = format!("{id}.jsonl");
    cmdline(pid)
        .into_iter()
        .map(|a| a.strip_prefix("--resume=").map(String::from).unwrap_or(a))
        .find(|a| Path::new(a).is_absolute() && a.ends_with(&name) && Path::new(a).exists())
}

/// agy keeps `presence/<conversation>.lock` open, for the current conversation only
/// (after /clear it still has the old database open, so that one can't be trusted).
fn agy(pid: u32) -> Option<Found> {
    if comm(pid) != "agy" || cmdline(pid).iter().any(|a| a == "--bg-updater") {
        return None;
    }
    let id = fs::read_dir(format!("/proc/{pid}/fd")).into_iter().flatten().flatten().find_map(|e| {
        let target = fs::read_link(e.path()).ok()?;
        if target.parent()?.file_name()? != "presence" {
            return None;
        }
        let id = target.file_name()?.to_str()?.strip_suffix(".lock")?;
        is_uuid(id).then(|| id.to_string())
    });
    Some(Found { program: Program::Agy { id }, cwd: cwd(pid), busy: false })
}

// ---------------------------------------------------------------- reading windows

fn read_tab(service: &str, id: &str, procs: &Procs) -> Option<(Tab, bool)> {
    let path = format!("/Sessions/{id}");
    let number = |m| Some(call(service, &path, SESSION, m, &[])?.as_i64()? as u32);
    let shell = number("processId").filter(|p| *p > 0)?;
    let front = number("foregroundProcessId").filter(|p| *p > 0).unwrap_or(shell);

    let format = call(service, &path, SESSION, "tabTitleFormat", &["i", "0"]);
    let title = format
        .as_ref()
        .and_then(Value::as_str)
        .filter(|t| !t.trim().is_empty() && !t.contains('%'))
        .map(String::from);

    // Look through the whole tab: an agent started by a script isn't the front process.
    if let Some(f) = procs.tree(shell).into_iter().find_map(|p| claude(p).or_else(|| agy(p))) {
        let cwd = f.cwd.or_else(|| cwd(shell)).unwrap_or_else(default_dir);
        return Some((Tab { title, cwd, program: f.program }, f.busy));
    }
    let args = cmdline(front);
    let program = if let Some(line) = crate::store::offered_command(&args) {
        // Offered after a reopen, but not run yet.
        Program::Command { line }
    } else if front == shell || args.is_empty() {
        Program::Shell
    } else {
        Program::Command { line: args.iter().map(|a| shell_quote(a)).collect::<Vec<_>>().join(" ") }
    };
    let cwd = cwd(front).or_else(|| cwd(shell)).unwrap_or_else(default_dir);
    Some((Tab { title, cwd, program }, false))
}

fn default_dir() -> String {
    home().to_string_lossy().into_owned()
}

fn read_window(at: WindowRef, procs: &Procs) -> Option<LiveWindow> {
    let service = service(at.pid);
    let ids = call(&service, &at.path, WINDOW, "sessionList", &[])?;
    let read: Vec<(Tab, bool)> = ids
        .as_array()?
        .iter()
        .filter_map(|id| read_tab(&service, id.as_str()?, procs))
        .collect();
    if read.is_empty() {
        return None;
    }
    Some(LiveWindow {
        at,
        busy: read.iter().filter(|t| t.1).count(),
        unknown: read.iter().filter(|t| matches!(t.0.program, Program::Agy { .. })).count(),
        tabs: read.into_iter().map(|t| t.0).collect(),
    })
}

/// Every open Konsole window with its tabs.
pub fn windows() -> Vec<LiveWindow> {
    let procs = Procs::read();
    konsole_pids()
        .into_iter()
        .filter_map(|pid| Some((pid, stat(pid)?.1)))
        .flat_map(|(pid, start)| {
            window_paths(pid).into_iter().map(move |path| WindowRef { pid, start, path })
        })
        .filter_map(|at| read_window(at, &procs))
        .collect()
}

pub enum Closed {
    Yes,
    /// Everything in it stopped, but Konsole still shows the window.
    Emptied,
    No,
}

impl WindowRef {
    pub fn new(pid: u32, path: &str) -> Option<Self> {
        Some(Self { pid, start: stat(pid)?.1, path: path.into() })
    }

    pub fn is_open(&self) -> bool {
        stat(self.pid).is_some_and(|s| s.1 == self.start)
            && window_paths(self.pid).contains(&self.path)
    }

    pub fn read(&self) -> Option<LiveWindow> {
        if !self.is_open() {
            return None;
        }
        read_window(self.clone(), &Procs::read())
    }

    /// Bring the window to the front. Only KWin can do that on Wayland.
    pub fn raise(&self) {
        let file = runtime_dir().join(format!("konsole-capture-raise-{}.js", std::process::id()));
        let script = format!(
            "for (const w of workspace.windowList()) {{ if (w.pid === {}) {{ w.minimized = false; workspace.activeWindow = w; }} }}",
            self.pid
        );
        if fs::write(&file, script).is_err() {
            return;
        }
        let name = format!("konsole-capture-{}", std::process::id());
        let (kwin, scripting, iface) = ("org.kde.KWin", "/Scripting", "org.kde.kwin.Scripting");
        let id = call(kwin, scripting, iface, "loadScript", &["ss", &file.to_string_lossy(), &name]);
        if let Some(id) = id.as_ref().and_then(Value::as_i64).filter(|i| *i >= 0) {
            busctl(&["call", kwin, &format!("/Scripting/Script{id}"), "org.kde.kwin.Script", "run"]);
        }
        busctl(&["call", kwin, scripting, iface, "unloadScript", "s", &name]);
        let _ = fs::remove_file(file);
    }

    /// Close this window only.
    pub fn close(&self) -> Closed {
        if !self.is_open() {
            return Closed::Yes;
        }
        let service = service(self.pid);
        let procs = Procs::read();
        let ids = call(&service, &self.path, WINDOW, "sessionList", &[]);
        let shells = ids.iter().filter_map(Value::as_array).flatten().filter_map(|id| {
            let path = format!("/Sessions/{}", id.as_str()?);
            Some(call(&service, &path, SESSION, "processId", &[])?.as_i64()? as u32)
        });
        let all: HashSet<u32> = shells.filter(|p| *p > 1).flat_map(|p| procs.tree(p)).collect();
        // Agents need a moment to finish writing; reopening before that would run them twice.
        let agents: Vec<(u32, u64)> = all
            .iter()
            .filter(|p| matches!(comm(**p).as_str(), "claude" | "agy"))
            .filter_map(|p| Some((*p, stat(*p)?.1)))
            .collect();
        let agents_gone = || agents.iter().all(|a| stat(a.0).is_none_or(|s| s.1 != a.1));
        let limit = Duration::from_secs(10);
        if window_paths(self.pid).len() == 1 {
            signal("TERM", &[self.pid]);
            return if wait_until(limit, || !self.is_open() && agents_gone()) { Closed::Yes } else { Closed::No };
        }
        // Other windows share the process: hang up this window's tabs, as a closed terminal does.
        signal("HUP", &all.into_iter().collect::<Vec<_>>());
        if !wait_until(limit, agents_gone) {
            return Closed::No;
        }
        // Konsole takes that for a crash and keeps the tabs. Only our panel can close them.
        let panel = self.path.replace("/Windows/", "/KonsoleCapture/");
        busctl(&["call", &service, &panel, "org.kde.konsole.capture", "closeTabs"]);
        if wait_until(Duration::from_secs(4), || !self.is_open()) { Closed::Yes } else { Closed::Emptied }
    }
}

fn signal(name: &str, pids: &[u32]) {
    if !pids.is_empty() {
        let _ = Command::new("kill")
            .arg(format!("-{name}"))
            .args(pids.iter().map(u32::to_string))
            .stderr(Stdio::null())
            .status();
    }
}

fn wait_until(limit: Duration, mut done: impl FnMut() -> bool) -> bool {
    let end = Instant::now() + limit;
    loop {
        if done() {
            return true;
        }
        if Instant::now() > end {
            return false;
        }
        std::thread::sleep(Duration::from_millis(150));
    }
}

pub fn runtime_dir() -> PathBuf {
    std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).unwrap_or_else(std::env::temp_dir)
}

/// Open a new Konsole window whose tabs run `konsole-capture --tab <id> <n>`.
pub fn open(id: &str, tabs: &[Tab]) -> Result<WindowRef, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let exe = exe.to_string_lossy();
    if exe.contains(char::is_whitespace) {
        return Err("konsole-capture can't be in a folder with spaces in its name".into());
    }
    let title = |t: &Tab| t.title.as_ref().map(|t| t.replace([';', '\n'], " "));
    let mut list = String::new();
    let last = tabs.len().checked_sub(1).ok_or("There are no tabs to open")?;
    // The last tab goes on the command line: with only a file, Konsole adds an empty tab.
    for (n, tab) in tabs.iter().enumerate().take(last) {
        if let Some(t) = title(tab) {
            list += &format!("title: {t};; ");
        }
        list += &format!("command: {exe} --tab {id} {n}\n");
    }
    let file = runtime_dir().join(format!("konsole-capture-{id}.tabs"));
    fs::write(&file, list).map_err(|e| e.to_string())?;

    let mut cmd = Command::new("konsole");
    cmd.arg("--separate");
    if last > 0 {
        cmd.arg("--tabs-from-file").arg(&file);
    }
    if let Some(t) = title(&tabs[last]) {
        cmd.arg("-p").arg(format!("LocalTabTitleFormat={t}"));
    }
    cmd.args(["-e", &exe, "--tab", id, &last.to_string()]);
    // Don't hand our own surroundings (such as being started from inside Claude) to the tabs.
    for (k, _) in std::env::vars_os() {
        let k = k.to_string_lossy();
        if k.starts_with("CLAUDE") || k.starts_with("KONSOLE_DBUS") || k == "KONSOLE_VERSION" || k == "SHELL_SESSION_ID" {
            cmd.env_remove(&*k);
        }
    }
    use std::os::unix::process::CommandExt;
    cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).process_group(0);
    let mut child = cmd.spawn().map_err(|e| format!("Konsole didn't start: {e}"))?;
    let pid = child.id();
    let start = stat(pid).map(|s| s.1).unwrap_or(0);
    std::thread::spawn(move || child.wait());

    let mut path = None;
    wait_until(Duration::from_secs(12), || {
        path = window_paths(pid).into_iter().next();
        path.is_some()
    });
    path.map(|path| WindowRef { pid, start, path }).ok_or_else(|| "Konsole didn't open a window".into())
}
