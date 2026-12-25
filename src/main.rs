mod konsole;
mod shadow;
mod store;
mod style;
mod ui;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let result = match args.as_slice() {
        [] => {
            ui::run();
            Ok(())
        }
        ["--tab", id, n] => store::become_tab(id, n),
        ["list"] => {
            for w in konsole::windows() {
                println!("{} {} busy={} unknown={}", w.at.pid, w.at.path, w.busy, w.unknown);
                w.tabs.iter().for_each(|t| println!("   {t:?}"));
                println!("   default name: {}", store::default_name(&w.tabs));
            }
            Ok(())
        }
        ["saved"] => store::load().map(|all| {
            for s in all {
                let open = s.window.as_ref().is_some_and(|w| w.is_open());
                println!("{} open={open} {:?}", s.id, s.name);
                s.tabs.iter().for_each(|t| println!("   {t:?}"));
            }
        }),
        // For the panel inside Konsole.
        ["panel"] => store::panel(None).map(|j| println!("{j}")),
        ["panel", pid, path] => {
            store::panel(pid.parse().ok().map(|p| (p, *path))).map(|j| println!("{j}"))
        }
        ["warning", id] => store::load().map(|all| {
            let live = all.iter().find(|s| s.id == *id).and_then(|s| s.window.as_ref()?.read());
            if let Some(w) = live.as_ref().and_then(store::warning) {
                println!("{w}");
            }
        }),
        ["capture", pid, path, name] => konsole::windows()
            .into_iter()
            .find(|w| w.at.pid.to_string() == *pid && w.at.path == *path)
            .ok_or("No such window".to_string())
            .and_then(|w| store::capture(&w, name))
            .map(|s| println!("{}", s.id)),
        ["reopen", id] => store::reopen(id).map(|r| {
            println!("{}", if matches!(r, store::Reopened::New) { "opened" } else { "already open" })
        }),
        ["close", id] => store::close(id),
        ["forget", id] => store::forget(id),
        _ => Err("usage: konsole-capture [list | saved | capture PID WINDOW NAME | reopen ID | close ID | forget ID]".into()),
    };
    if let Err(e) = result {
        eprintln!("{e}");
        std::process::exit(1);
    }
}
