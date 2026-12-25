use crate::{
    konsole::{self, LiveWindow, Program, Tab},
    store::{self, Reopened, Saved},
    shadow::Shadow,
    style::{self, Assets, Palette, RADIUS},
};
use gpui::{prelude::*, *};
use gpui_component::{
    Root, Theme,
    input::{Input, InputEvent, InputState},
};
use std::time::Duration;

enum Mode {
    List,
    Pick(Vec<LiveWindow>),
    Name { window: LiveWindow, input: Entity<InputState>, _enter: Subscription },
}

#[derive(Clone, PartialEq)]
enum Ask {
    Close(String, String),
    Forget(String),
}

struct Main {
    colours: Palette,
    saved: Vec<(Saved, bool)>,
    mode: Mode,
    ask: Option<Ask>,
    /// What is happening now; the buttons wait meanwhile.
    busy: Option<SharedString>,
    note: Option<(SharedString, bool)>,
    moving: bool,
    /// Colour of the hovered window button, which the window's outline takes, as in Klassy.
    hot: Option<Hsla>,
    focus: FocusHandle,
    shadow: Option<Shadow>,
}

pub fn run() {
    gpui_platform::application().with_assets(Assets).run(|cx: &mut App| {
        // Not gpui_component::init: that also puts the library's own border and shadow around
        // the window. Only its theme and text field are used.
        gpui_component::theme::init(cx);
        gpui_base::init(cx);
        Palette::read().apply(cx);
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::centered(None, size(px(480.), px(600.)), cx)),
            window_min_size: Some(size(px(400.), px(420.))),
            titlebar: Some(TitlebarOptions {
                title: Some("Konsole Capture".into()),
                appears_transparent: true,
                ..Default::default()
            }),
            window_background: WindowBackgroundAppearance::Blurred,
            window_decorations: Some(WindowDecorations::Client),
            app_id: Some("konsole-capture".into()),
            ..Default::default()
        };
        cx.open_window(options, |window, cx| {
            let main = cx.new(|cx| Main::new(window, cx));
            cx.new(|cx| Root::new(main, window, cx))
        })
        .detach();
        cx.activate(true);
    });
}

fn read_saved() -> Result<Vec<(Saved, bool)>, String> {
    Ok(store::load()?
        .into_iter()
        .map(|s| {
            let open = s.window.as_ref().is_some_and(|w| w.is_open());
            (s, open)
        })
        .collect())
}

/// The window has no frame, so its own edges resize it.
fn resize_edges() -> impl Iterator<Item = Div> {
    use ResizeEdge::*;
    const EDGE: Pixels = px(4.);
    const CORNER: Pixels = px(12.);
    // Corners last: they lie over the ends of the sides.
    [Top, Bottom, Left, Right, TopLeft, BottomLeft, BottomRight].into_iter().map(|edge| {
        let strip = div().absolute().occlude();
        let strip = match edge {
            // Stops before the window buttons, which reach the very top.
            Top => strip.top_0().left_0().right(px(130.)).h(EDGE).cursor_ns_resize(),
            Bottom => strip.bottom_0().left_0().right_0().h(EDGE).cursor_ns_resize(),
            Left => strip.left_0().top_0().bottom_0().w(EDGE).cursor_ew_resize(),
            Right => strip.right_0().top(px(28.)).bottom_0().w(EDGE).cursor_ew_resize(),
            TopLeft => strip.top_0().left_0().size(CORNER / 2.).cursor_nwse_resize(),
            BottomLeft => strip.bottom_0().left_0().size(CORNER).cursor_nesw_resize(),
            _ => strip.bottom_0().right_0().size(CORNER).cursor_nwse_resize(),
        };
        strip.on_mouse_down(MouseButton::Left, move |_, window, cx| {
            cx.stop_propagation();
            window.start_window_resize(edge);
        })
    })
}

/// "3 Claude · 1 agy · 2 shells"
fn contents(tabs: &[Tab]) -> String {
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
fn describe(tab: &Tab) -> (String, String) {
    let folder = store::folder_name(&tab.cwd);
    match &tab.program {
        Program::Shell => ("Shell".into(), folder),
        Program::Command { line } => (line.clone(), folder),
        Program::Claude { id, name, config, .. } => {
            // ~/.claude-work shows as "Claude (work)"
            let account = config
                .as_deref()
                .map(|c| store::folder_name(c).replace(".claude", ""))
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

impl Main {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() {
                let now = Palette::read();
                if now != this.colours {
                    this.colours = now;
                    now.apply(cx);
                }
            }
            cx.notify();
        })
        .detach();
        // Windows can be closed by hand, so keep the "open" marks honest.
        cx.spawn_in(window, async move |this, cx| {
            loop {
                let Ok(active) = this.update_in(cx, |this, w, _| {
                    w.is_window_active() && this.busy.is_none() || this.saved.is_empty()
                }) else {
                    return;
                };
                if active {
                    let read = cx.background_spawn(async { read_saved() }).await;
                    let _ = this.update(cx, |this, cx| {
                        if this.busy.is_none() {
                            this.show(read, cx);
                        }
                    });
                }
                cx.background_executor().timer(Duration::from_secs(2)).await;
            }
        })
        .detach();
        let (saved, note) = match read_saved() {
            Ok(s) => (s, None),
            Err(e) => (vec![], Some((e.into(), true))),
        };
        Self {
            colours: Palette::read(),
            saved,
            mode: Mode::List,
            ask: None,
            busy: None,
            note,
            moving: false,
            hot: None,
            focus,
            shadow: style::shadow().and_then(|s| Shadow::new(window, s, f32::from(RADIUS))),
        }
    }

    fn show(&mut self, read: Result<Vec<(Saved, bool)>, String>, cx: &mut Context<Self>) {
        match read {
            Ok(saved) if saved != self.saved => {
                self.saved = saved;
                cx.notify();
            }
            Ok(_) => {}
            Err(e) => {
                self.note = Some((e.into(), true));
                cx.notify();
            }
        }
    }

    /// Do something slow without freezing the window, then refresh the list.
    fn work<T: Send + 'static>(
        &mut self,
        doing: impl Into<SharedString>,
        job: impl FnOnce() -> T + Send + 'static,
        done: impl FnOnce(&mut Self, T, &mut Window, &mut Context<Self>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy.is_some() {
            return;
        }
        self.busy = Some(doing.into());
        self.note = None;
        self.ask = None;
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let (out, saved) = cx.background_spawn(async move { (job(), read_saved()) }).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.busy = None;
                this.show(saved, cx);
                done(this, out, window, cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn report(&mut self, result: Result<impl Into<SharedString>, String>) {
        self.note = Some(match result {
            Ok(t) => (t.into(), false),
            Err(e) => (e.into(), true),
        });
    }

    fn capture(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.work(
            "Looking at your Konsole windows…",
            konsole::windows,
            |this, mut found, window, cx| match found.len() {
                0 => this.report(Err::<&str, _>("There is no Konsole window open.".into())),
                1 => this.ask_name(found.remove(0), window, cx),
                _ => this.mode = Mode::Pick(found),
            },
            window,
            cx,
        );
    }

    fn ask_name(&mut self, w: LiveWindow, window: &mut Window, cx: &mut Context<Self>) {
        let all: Vec<Saved> = self.saved.iter().map(|s| s.0.clone()).collect();
        let name = store::belonging_to(&all, &w)
            .map_or_else(|| store::default_name(&w.tabs), |s| s.name.clone());
        let input = cx.new(|cx| InputState::new(window, cx).default_value(name));
        input.update(cx, |i, cx| i.focus(window, cx));
        let _enter = cx.subscribe_in(&input, window, |this, _, e: &InputEvent, window, cx| {
            if matches!(e, InputEvent::PressEnter { .. }) {
                this.save(window, cx);
            }
        });
        self.mode = Mode::Name { window: w, input, _enter };
        cx.notify();
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Mode::Name { window: w, input, .. } = &self.mode else { return };
        let typed = input.read(cx).value().trim().to_string();
        let name = if typed.is_empty() { store::default_name(&w.tabs) } else { typed };
        let w = w.clone();
        self.back(window, cx);
        self.work(
            "Saving…",
            move || store::capture(&w, &name),
            |this, r, _, _| this.report(r.map(|s| format!("Saved “{}”.", s.name))),
            window,
            cx,
        );
    }

    fn back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.mode = Mode::List;
        self.ask = None;
        self.focus.focus(window, cx);
        cx.notify();
    }

    fn reopen(&mut self, s: &Saved, window: &mut Window, cx: &mut Context<Self>) {
        let (id, name) = (s.id.clone(), s.name.clone());
        self.work(
            format!("Opening “{name}”…"),
            move || store::reopen(&id),
            move |this, r, _, _| {
                this.report(r.map(|r| match r {
                    Reopened::New => format!("“{name}” is open again."),
                    Reopened::AlreadyOpen => format!("“{name}” was already open."),
                }))
            },
            window,
            cx,
        );
    }

    /// Ask first if closing would interrupt an agent.
    fn check_close(&mut self, s: &Saved, window: &mut Window, cx: &mut Context<Self>) {
        let (id, at, s) = (s.id.clone(), s.window.clone(), s.clone());
        self.work(
            "Checking…",
            move || at.and_then(|w| w.read()),
            move |this, live, window, cx| {
                let agents = |n: usize| format!("{n} agent{}", if n == 1 { "" } else { "s" });
                let warning = match live {
                    Some(w) if w.busy > 0 => Some(format!(
                        "{} still working. Close anyway?",
                        if w.busy == 1 { "1 agent is".into() } else { format!("{} are", agents(w.busy)) }
                    )),
                    Some(w) if w.unknown > 0 => {
                        Some("agy may still be working. Close anyway?".to_string())
                    }
                    _ => None,
                };
                match warning {
                    Some(w) => this.ask = Some(Ask::Close(id, w)),
                    None => this.close(&s, window, cx),
                }
            },
            window,
            cx,
        );
    }

    fn close(&mut self, s: &Saved, window: &mut Window, cx: &mut Context<Self>) {
        let (id, name) = (s.id.clone(), s.name.clone());
        self.work(
            format!("Saving and closing “{name}”…"),
            move || store::close(&id),
            move |this, r, _, _| this.report(r.map(|_| format!("Saved and closed “{name}”."))),
            window,
            cx,
        );
    }

    // ------------------------------------------------------------ pieces

    fn button(&self, id: impl Into<ElementId>, text: &'static str, main: bool) -> Stateful<Div> {
        let p = self.colours;
        let bg = if main { p.accent } else { p.text.opacity(0.08) };
        let hover = if main { p.accent.blend(p.text.opacity(0.14)) } else { p.text.opacity(0.16) };
        div()
            .id(id)
            .px_3()
            .h(px(30.))
            .flex()
            .flex_none()
            .items_center()
            .rounded(px(8.))
            .bg(bg)
            .cursor_pointer()
            .hover(move |s| s.bg(hover))
            .active(|s| s.opacity(0.8))
            .child(text)
    }

    fn icon(&self, name: &'static str, side: f32) -> Svg {
        svg().path(name).size(px(side)).flex_none().text_color(self.colours.text)
    }

    /// The title bar is part of the window: same glass, no line under it.
    fn title_bar(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let p = self.colours;
        let active = window.is_window_active();
        let full = window.is_maximized();
        // Klassy's shape: hanging from the top edge, 38 px wide, 43 px apart.
        let button = |id: &'static str, icon: &'static str, bad: bool| {
            let (fill, edge) = if bad { (p.close, p.close) } else { (p.hover, p.accent) };
            div()
                .id(id)
                .w(px(38.))
                .h(px(28.))
                .flex()
                .items_center()
                .justify_center()
                .rounded_b(px(9.))
                .when(bad && !full, |d| d.rounded_tr(RADIUS))
                .hover(move |s| s.bg(fill))
                .active(|s| s.opacity(0.8))
                .on_hover(cx.listener(move |this, over: &bool, _, cx| {
                    this.hot = over.then_some(edge);
                    cx.notify();
                }))
                .on_mouse_down(MouseButton::Left, |_, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                })
                .child(self.icon(icon, 16.))
        };
        div()
            .id("title-bar")
            .relative()
            .flex_none()
            .h(px(36.))
            .flex()
            .items_start()
            .justify_end()
            .gap(px(5.))
            .when(!active, |d| d.opacity(0.6))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, e: &MouseDownEvent, window, _| {
                    if e.click_count == 2 {
                        this.moving = false;
                        window.zoom_window();
                    } else {
                        this.moving = true;
                    }
                }),
            )
            .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, _| this.moving = false))
            .on_mouse_down_out(cx.listener(|this, _, _, _| this.moving = false))
            .on_mouse_move(cx.listener(|this, _, window, _| {
                if std::mem::take(&mut this.moving) {
                    window.start_window_move();
                }
            }))
            .on_mouse_down(MouseButton::Right, |e, window, _| window.show_window_menu(e.position))
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .h(px(28.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child("Konsole Capture"),
            )
            .child(
                button("minimize", "minimize.svg", false)
                    .on_click(|_, window, _| window.minimize_window()),
            )
            .child(
                button("maximize", if full { "restore.svg" } else { "maximize.svg" }, false)
                    .on_click(|_, window, _| window.zoom_window()),
            )
            .child(
                button("close", "close.svg", true).on_click(|_, window, _| window.remove_window()),
            )
            .into_any_element()
    }

    fn capture_button(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = self.colours;
        let hover = p.accent.blend(p.text.opacity(0.12));
        let idle = self.busy.is_none();
        div()
            .id("capture")
            .flex_none()
            .h(px(84.))
            .flex()
            .items_center()
            .justify_center()
            .gap_3()
            .rounded(RADIUS)
            .bg(p.accent)
            .text_size(px(20.))
            .font_weight(FontWeight::SEMIBOLD)
            .child(self.icon("capture.svg", 30.))
            .child("Capture")
            .when(!idle, |d| d.opacity(0.5))
            .when(idle, |d| {
                d.cursor_pointer()
                    .hover(move |s| s.bg(hover))
                    .active(|s| s.opacity(0.85))
                    .on_click(cx.listener(|this, _, window, cx| this.capture(window, cx)))
            })
            .into_any_element()
    }

    fn card(&self) -> Div {
        div().p_3().rounded(px(10.)).bg(self.colours.view.opacity(0.55))
    }

    fn line(&self, text: impl Into<SharedString>, dim: bool) -> Div {
        div()
            .min_w_0()
            .truncate()
            .when(dim, |d| d.text_size(px(12.)).text_color(self.colours.text.opacity(0.62)))
            .child(text.into())
    }

    fn row(&self, n: usize, s: &Saved, open: bool, cx: &mut Context<Self>) -> AnyElement {
        let p = self.colours;
        let ask = self.ask.as_ref().filter(|a| match a {
            Ask::Close(id, _) | Ask::Forget(id) => *id == s.id,
        });
        let info = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(2.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .when(open, |d| d.child(div().size(px(8.)).flex_none().rounded_full().bg(p.good)))
                    .child(self.line(s.name.clone(), false).font_weight(FontWeight::MEDIUM)),
            )
            .child(self.line(contents(&s.tabs), true));
        let act = |f: fn(&mut Self, &Saved, &mut Window, &mut Context<Self>)| {
            let s = s.clone();
            cx.listener(move |this, _: &ClickEvent, window, cx| f(this, &s, window, cx))
        };
        let row = self.card().flex().items_center().gap_2().group("row");
        match ask {
            Some(ask) => {
                let (text, yes) = match ask {
                    Ask::Close(_, t) => (t.clone(), "Close"),
                    Ask::Forget(_) => (format!("Delete “{}” from the list?", s.name), "Delete"),
                };
                let bad = p.bad.opacity(0.75);
                let go: fn(&mut Self, &Saved, &mut Window, &mut Context<Self>) = match ask {
                    Ask::Close(..) => Self::close,
                    Ask::Forget(_) => |this, s, window, cx| {
                        let id = s.id.clone();
                        this.work("Deleting…", move || store::forget(&id), |this, r, _, _| {
                            if let Err(e) = r { this.report(Err::<&str, _>(e)) }
                        }, window, cx)
                    },
                };
                row.child(div().flex_1().min_w_0().child(text))
                    .child(self.button(("no", n), "Cancel", false).on_click(cx.listener(
                        |this, _, _, cx| {
                            this.ask = None;
                            cx.notify();
                        },
                    )))
                    .child(self.button(("yes", n), yes, false).bg(bad).on_click(act(go)))
                    .into_any_element()
            }
            None => {
                let id = s.id.clone();
                row.child(info)
                    .child(
                        div()
                            .id(("forget", n))
                            .size(px(30.))
                            .flex()
                            .flex_none()
                            .items_center()
                            .justify_center()
                            .rounded(px(8.))
                            .cursor_pointer()
                            .opacity(0.35)
                            .hover(move |s| s.opacity(1.).bg(p.text.opacity(0.1)))
                            .child(self.icon("trash.svg", 16.))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.ask = Some(Ask::Forget(id.clone()));
                                cx.notify();
                            })),
                    )
                    .when(open, |d| {
                        d.child(self.button(("close", n), "Close", false).on_click(act(Self::check_close)))
                    })
                    .child(
                        self.button(("open", n), if open { "Show" } else { "Reopen" }, !open)
                            .on_click(act(Self::reopen)),
                    )
                    .into_any_element()
            }
        }
    }

    fn tab_lines(&self, tabs: &[Tab]) -> Vec<Div> {
        tabs.iter()
            .map(|t| {
                let (what, place) = describe(t);
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .child(self.line(what, false).flex_1())
                    .child(self.line(place, true).flex_none())
            })
            .collect()
    }

    fn body(&self, cx: &mut Context<Self>) -> AnyElement {
        let list = div().id("list").flex_1().min_h_0().overflow_y_scroll().flex().flex_col().gap_2();
        let cancel = |this: &Self| {
            this.button("cancel", "Cancel", false)
                .on_click(cx.listener(|this, _, window, cx| this.back(window, cx)))
        };
        match &self.mode {
            Mode::List if self.saved.is_empty() => div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .text_center()
                .text_color(self.colours.text.opacity(0.6))
                .child("Nothing saved yet.")
                .into_any_element(),
            Mode::List => list
                .children(
                    self.saved.iter().enumerate().map(|(n, (s, open))| self.row(n, s, *open, cx)),
                )
                .into_any_element(),
            Mode::Pick(found) => {
                let hover = self.colours.accent.opacity(0.45);
                let cards = found.iter().enumerate().map(|(n, w)| {
                    let picked = w.clone();
                    self.card()
                        .id(("window", n))
                        .flex_none()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .cursor_pointer()
                        .hover(move |s| s.bg(hover))
                        .child(
                            self.line(store::default_name(&w.tabs), false)
                                .font_weight(FontWeight::MEDIUM),
                        )
                        .children(self.tab_lines(&w.tabs).into_iter().map(|l| l.text_size(px(12.))))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.ask_name(picked.clone(), window, cx)
                        }))
                });
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(self.line("Which window?", false).font_weight(FontWeight::SEMIBOLD))
                    .child(list.children(cards))
                    .child(div().flex().justify_end().child(cancel(self)))
                    .into_any_element()
            }
            Mode::Name { window: w, input, .. } => div()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .gap_3()
                .child(self.line("Name", false).font_weight(FontWeight::SEMIBOLD))
                .child(Input::new(input))
                .child(list.child(
                    self.card().flex_none().flex().flex_col().gap_1().children(self.tab_lines(&w.tabs)),
                ))
                .child(
                    div().flex().justify_end().gap_2().child(cancel(self)).child(
                        self.button("save", "Save", true)
                            .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
                    ),
                )
                .into_any_element(),
        }
    }
}

impl Render for Main {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.colours;
        let status = match (&self.busy, &self.note) {
            (Some(t), _) => Some((t.clone(), p.text.opacity(0.7))),
            (None, Some((t, bad))) => Some((t.clone(), if *bad { p.bad } else { p.good })),
            _ => None,
        };
        let round = if window.is_maximized() { px(0.) } else { RADIUS };
        // Kept while maximised, as decorations do: KWin blends the old and new window when it
        // animates the change, and they only line up if both have the shadow.
        if let Some(s) = &mut self.shadow {
            s.show(!window.is_fullscreen());
        }
        window.set_client_inset(px(0.));
        window.set_client_corner_radii(Corners::all(round));
        let theme = Theme::global(cx);
        let (font, size) = (theme.font_family.clone(), theme.font_size);
        window.set_rem_size(size);
        let outline = self.hot.map(|c| {
            div().absolute().inset_0().rounded(round).border_2().border_color(c)
        });
        div()
            .relative()
            .size_full()
            .rounded(round)
            .bg(p.window.opacity(p.glass))
            .flex()
            .flex_col()
            .text_color(p.text)
            .font_family(font)
            .text_size(size)
            .track_focus(&self.focus)
            .capture_key_down(cx.listener(|this, e: &KeyDownEvent, window, cx| {
                if e.keystroke.key == "escape" {
                    this.back(window, cx);
                }
            }))
            .child(self.title_bar(window, cx))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .px_4()
                    .pb_2()
                    .pt_1()
                    .child(self.capture_button(cx))
                    .child(self.body(cx))
                    // Always takes its line, so nothing moves under the pointer.
                    .child(div().flex_none().h(px(18.)).text_size(px(12.)).children(
                        status.map(|(t, c)| self.line(t, false).text_color(c)),
                    )),
            )
            .children(outline)
            .when(!window.is_maximized(), |d| d.children(resize_edges()))
    }
}
