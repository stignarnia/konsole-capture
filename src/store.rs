//! The saved sessions, and what can be done with them.

use crate::konsole::{self, Closed, LiveWindow, Program, Tab, WindowRef, home};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{
    fs,
    io::Write,
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Saved {
    pub id: String,
    pub name: String,
    pub tabs: Vec<Tab>,
    /// The window it was captured from or reopened as, if that is still open.
    pub window: Option<WindowRef>,
}

fn file() -> PathBuf {
    std::env::var_os("KONSOLE_CAPTURE_DATA")
        .map(PathBuf::from)
        .or_else(|| Some(PathBuf::from(std::env::var_os("XDG_DATA_HOME")?).join("konsole-capture")))
        .unwrap_or_else(|| home().join(".local/share/konsole-capture"))
        .join("sessions.json")
}

pub fn load() -> Result<Vec<Saved>, String> {
    match fs::read(file()) {
        Ok(b) => serde_json::from_slice(&b)
            .map_err(|e| format!("{} can't be read: {e}", file().display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(vec![]),
        Err(e) => Err(format!("{}: {e}", file().display())),
    }
}

/// Written next to the old file and swapped in, so a crash can't lose the list.
/// Only readable by you: commands can contain private things.
fn save(all: &[Saved]) -> Result<(), String> {
    let path = file();
    let tmp = path.with_extension("tmp");
    let write = || -> std::io::Result<()> {
        fs::create_dir_all(path.parent().unwrap())?;
        let _ = fs::remove_file(&tmp);
        let mut f = fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&tmp)?;
        f.write_all(&serde_json::to_vec_pretty(all)?)?;
        f.sync_all()?;
        fs::rename(&tmp, &path)
    };
    write().map_err(|e| format!("Couldn't save: {e}"))
}

fn update(id: &str, change: impl FnOnce(&mut Saved)) -> Result<(), String> {
    let mut all = load()?;
    let s = all.iter_mut().find(|s| s.id == id).ok_or("That session is no longer saved")?;
    change(s);
    save(&all)
}

pub fn folder_name(path: &str) -> String {
    if Path::new(path) == home() {
        return "Home".into();
    }
    Path::new(path).file_name().map_or_else(|| path.into(), |n| n.to_string_lossy().into_owned())
}

/// "website – 3 agents"
pub fn default_name(tabs: &[Tab]) -> String {
    let agents: Vec<&Tab> = tabs.iter().filter(|t| t.program.is_agent()).collect();
    let mut folders: Vec<(String, usize)> = vec![];
    for t in if agents.is_empty() { tabs.iter().collect() } else { agents.clone() } {
        let f = folder_name(&t.cwd);
        match folders.iter_mut().find(|x| x.0 == f) {
            Some(x) => x.1 += 1,
            None => folders.push((f, 1)),
        }
    }
    folders.sort_by_key(|f| std::cmp::Reverse(f.1));
    let place = match folders.as_slice() {
        [] => "Konsole".to_string(),
        [a] => a.0.clone(),
        [a, b] => format!("{} + {}", a.0, b.0),
        [a, rest @ ..] => format!("{} + {}", a.0, rest.len()),
    };
    format!("{place} – {}", summary(tabs, agents.len()))
}

fn summary(tabs: &[Tab], agents: usize) -> String {
    let (n, word) = if agents > 0 { (agents, "agent") } else { (tabs.len(), "tab") };
    format!("{n} {word}{}", if n == 1 { "" } else { "s" })
}

/// The saved session this window belongs to, if any.
pub fn belonging_to<'a>(all: &'a [Saved], w: &LiveWindow) -> Option<&'a Saved> {
    all.iter().find(|s| s.window.as_ref() == Some(&w.at))
}

/// Save a window. Capturing one that is already in the list updates it.
pub fn capture(w: &LiveWindow, name: &str) -> Result<Saved, String> {
    let mut all = load()?;
    let known = belonging_to(&all, w).map(|s| s.id.clone());
    let saved = Saved {
        id: known.clone().unwrap_or_else(new_id),
        name: name.trim().to_string(),
        tabs: w.tabs.clone(),
        window: Some(w.at.clone()),
    };
    match all.iter_mut().find(|s| Some(&s.id) == known.as_ref()) {
        Some(s) => *s = saved.clone(),
        None => all.insert(0, saved.clone()),
    }
    save(&all)?;
    Ok(saved)
}

/// "3 Claude · 1 agy · 2 shells"
pub fn contents(tabs: &[Tab]) -> String {
    let count = |f: fn(&Program) -> bool| tabs.iter().filter(|t| f(&t.program)).count();
    let plural = |n: usize, one: &str| format!("{n} {one}{}", if n == 1 { "" } else { "s" });
    let mut parts = vec![];
    match count(|p| matches!(p, Program::Claude { .. })) {
        0 => {}
        n => parts.push(format!("{n} Claude")),
    }
    match count(|p| matches!(p, Program::Agy { .. })) {
        0 => {}
        n => parts.push(format!("{n} agy")),
    }
    match count(|p| matches!(p, Program::Command { .. })) {
        0 => {}
        n => parts.push(plural(n, "command")),
    }
    match count(|p| matches!(p, Program::Shell)) {
        0 => {}
        n => parts.push(plural(n, "shell")),
    }
    parts.join(" · ")
}

/// What one tab will come back as.
pub fn describe(tab: &Tab) -> (String, String) {
    let folder = folder_name(&tab.cwd);
    match &tab.program {
        Program::Shell => ("Shell".into(), folder),
        Program::Command { line } => (line.clone(), folder),
        Program::Claude { id, name, config, .. } => {
            // ~/.claude-work shows as "Claude (work)"
            let account = config
                .as_deref()
                .map(|c| folder_name(c).replace(".claude", ""))
                .map(|c| c.trim_matches(['-', '_', '.']).to_string())
                .filter(|c| !c.is_empty())
                .map_or(String::new(), |c| format!(" ({c})"));
            let what = match (id, name) {
                (None, _) => "New conversation".into(),
                (_, Some(n)) => n.clone(),
                _ => "Conversation".into(),
            };
            (what, format!("Claude{account} · {folder}"))
        }
        Program::Agy { id } => {
            let what = if id.is_some() { "Conversation" } else { "New conversation" };
            (what.into(), format!("agy · {folder}"))
        }
    }
}

/// What to ask before closing this window, if that would interrupt an agent.
pub fn warning(w: &LiveWindow) -> Option<String> {
    match (w.busy, w.unknown) {
        (0, 0) => None,
        (0, _) => Some("agy may still be working. Close anyway?".into()),
        (1, _) => Some("1 agent is still working. Close anyway?".into()),
        (n, _) => Some(format!("{n} agents are still working. Close anyway?")),
    }
}

/// Everything the panel inside Konsole shows, as JSON. With a window, also what's in it.
pub fn panel(window: Option<(u32, &str)>) -> Result<String, String> {
    let all = load()?;
    let live = window.and_then(|(pid, path)| WindowRef::new(pid, path)?.read());
    let sessions: Vec<_> = all
        .iter()
        .map(|s| {
            json!({
                "id": s.id,
                "name": s.name,
                "contents": contents(&s.tabs),
                "open": s.window.as_ref().is_some_and(WindowRef::is_open),
                "window": s.window.as_ref().map(|w| (w.pid.to_string(), &w.path)),
            })
        })
        .collect();
    let live = live.map(|w| {
        let name = belonging_to(&all, &w).map_or_else(|| default_name(&w.tabs), |s| s.name.clone());
        json!({ "name": name, "tabs": w.tabs.iter().map(describe).collect::<Vec<_>>() })
    });
    Ok(json!({ "sessions": sessions, "window": live }).to_string())
}

fn new_id() -> String {
    let t = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    format!("{:x}", t.as_nanos())
}

pub enum Reopened {
    New,
    AlreadyOpen,
}

/// Open the session again, or bring it to the front if it is open. The same conversation
/// is never opened twice, even if you reopened it by hand in some other window.
pub fn reopen(id: &str) -> Result<Reopened, String> {
    let all = load()?;
    let s = all.iter().find(|s| s.id == id).ok_or("That session is no longer saved")?;
    let mut open = s.window.clone().filter(WindowRef::is_open);
    if open.is_none() {
        let wanted: Vec<&str> = s.tabs.iter().filter_map(|t| t.program.conversation()).collect();
        let has = |w: &LiveWindow| {
            w.tabs.iter().filter_map(|t| t.program.conversation()).any(|c| wanted.contains(&c))
        };
        open = konsole::windows().into_iter().find(has).map(|w| w.at);
    }
    if let Some(at) = open {
        at.raise();
        // Only claim it if it isn't another saved session's window.
        if !all.iter().any(|o| o.id != id && o.window.as_ref() == Some(&at)) {
            update(id, |s| s.window = Some(at))?;
        }
        return Ok(Reopened::AlreadyOpen);
    }
    let at = konsole::open(id, &s.tabs)?;
    update(id, |s| s.window = Some(at))?;
    Ok(Reopened::New)
}

/// Save the window as it is now (it may have new tabs or conversations), then close it.
pub fn close(id: &str) -> Result<(), String> {
    let all = load()?;
    let s = all.iter().find(|s| s.id == id).ok_or("That session is no longer saved")?;
    let Some(at) = s.window.clone().filter(WindowRef::is_open) else {
        return update(id, |s| s.window = None);
    };
    let now = at.read().ok_or("Couldn't read the window's tabs, so it was left open")?;
    update(id, |s| s.tabs = now.tabs)?;
    let closed = at.close();
    if matches!(closed, Closed::No) {
        return Err("The window is still open: something in it didn't stop".into());
    }
    update(id, |s| s.window = None)?;
    match closed {
        Closed::Emptied => Err("Saved and stopped. Close the empty window yourself".into()),
        _ => Ok(()),
    }
}

pub fn forget(id: &str) -> Result<(), String> {
    let mut all = load()?;
    all.retain(|s| s.id != id);
    save(&all)
}

/// Runs inside each reopened tab and becomes whatever the tab was. Never returns.
pub fn become_tab(id: &str, n: &str) -> ! {
    use std::os::unix::process::CommandExt;
    let tab = load().ok().and_then(|all| {
        all.into_iter().find(|s| s.id == id)?.tabs.into_iter().nth(n.parse().ok()?)
    });
    let Some(tab) = tab else {
        eprintln!("konsole-capture: this tab is no longer saved");
        let _ = std::process::Command::new(shell()).exec();
        std::process::exit(1)
    };
    if std::env::set_current_dir(&tab.cwd).is_err() {
        eprintln!("konsole-capture: {} is gone, starting in your home folder", tab.cwd);
        let _ = std::env::set_current_dir(home());
    }
    let mut c = std::process::Command::new("bash");
    c.env("KC_SHELL", shell());
    match &tab.program {
        Program::Shell => c = std::process::Command::new(shell()),
        Program::Claude { id, config, file, no_account_check, .. } => {
            let resume = file.as_ref().or(id.as_ref()).map_or("", String::as_str);
            c.args(["-c", CLAUDE, "bash", config.as_deref().unwrap_or(""), resume]);
            c.arg(if *no_account_check { konsole::ACCOUNT_CHECK_OFF } else { "" });
        }
        Program::Agy { id } => {
            c.args(["-c", AGY, "bash", id.as_deref().unwrap_or("")]);
        }
        Program::Command { line } => {
            c.args(["-c", COMMAND, "bash", line]);
        }
    }
    let err = c.exec();
    eprintln!("konsole-capture: {err}");
    std::process::exit(1)
}

/// The command a reopened tab is offering, from that tab's own command line.
pub fn offered_command(args: &[String]) -> Option<String> {
    (args.len() == 5 && args[1] == "-c" && args[2] == COMMAND).then(|| args[4].clone())
}

fn shell() -> String {
    std::env::var("SHELL").unwrap_or_else(|_| "/bin/bash".into())
}

// The agent runs in a subshell, so its account doesn't leak into the shell left behind.
// set -m makes the agent the tab's front program, so Konsole titles the tab after it; a
// suspended agent is brought straight back, since no shell is there to resume it.
const CLAUDE: &str = r#"
s=$KC_SHELL; unset KC_SHELL
set -m
( config=$1 resume=$2 off=$3; set --
  [ -n "$config" ] && export CLAUDE_CONFIG_DIR="$config"
  [ -n "$off" ] && export "$off=1"
  [ -n "$resume" ] && set -- --resume "$resume"
  PATH="$HOME/.local/bin:$PATH" exec claude "$@" )
while [ -n "$(jobs -s)" ]; do fg >/dev/null 2>&1 || break; done
set +m
exec "$s"
"#;
const AGY: &str = r#"
s=$KC_SHELL; unset KC_SHELL
set -m
( id=$1; set --; [ -n "$id" ] && set -- --conversation "$id"
  PATH="$HOME/.local/bin:$PATH" exec agy "$@" )
while [ -n "$(jobs -s)" ]; do fg >/dev/null 2>&1 || break; done
set +m
exec "$s"
"#;
// Shown ready to edit; runs only if you press Enter. Ctrl+C skips it.
const COMMAND: &str = r#"
s=$KC_SHELL; unset KC_SHELL
printf '\e[2mThis tab was running the command below. Enter runs it, Ctrl+C skips it.\e[0m\n'
trap 'echo; exec "$s"' INT
if IFS= read -r -e -p '> ' -i "$1" line; then trap - INT; [ -n "$line" ] && "$s" -ic "$line"; fi
exec "$s"
"#;
