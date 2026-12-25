//! Colours, opacity and font come from the running Plasma theme, so the window looks like the others.

use crate::{konsole::home, shadow::Shape};
use gpui::{App, AssetSource, Hsla, Pixels, Rgba, SharedString, hsla, px};
use gpui_component::{Theme, ThemeMode};
use std::{borrow::Cow, collections::HashMap, fs};

/// Same corners as Klassy's windows.
pub const RADIUS: Pixels = px(12.);

#[derive(Clone, Copy, PartialEq)]
pub struct Palette {
    pub window: Hsla,
    pub view: Hsla,
    pub button: Hsla,
    pub accent: Hsla,
    pub text: Hsla,
    pub dim: Hsla,
    pub good: Hsla,
    pub bad: Hsla,
    /// Klassy's window buttons under the pointer.
    pub hover: Hsla,
    pub close: Hsla,
    pub glass: f32,
}

fn read_ini(path: &str) -> HashMap<(String, String), String> {
    let mut group = String::new();
    let mut out = HashMap::new();
    for line in fs::read_to_string(home().join(path)).unwrap_or_default().lines() {
        let line = line.trim();
        if let Some(g) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            group = g.to_string();
        } else if let Some((k, v)) = line.split_once('=') {
            out.insert((group.clone(), k.to_string()), v.to_string());
        }
    }
    out
}

fn colour(v: &str) -> Option<Hsla> {
    let c: Vec<u8> = match v.strip_prefix('#') {
        Some(h) if h.len() == 6 => (0..3)
            .map(|i| u8::from_str_radix(h.get(i * 2..i * 2 + 2)?, 16).ok())
            .collect::<Option<_>>()?,
        _ => v.split(',').take(3).map(|n| n.trim().parse().ok()).collect::<Option<_>>()?,
    };
    let [r, g, b] = c.as_slice() else { return None };
    let f = |x: &u8| *x as f32 / 255.;
    Some(Rgba { r: f(r), g: f(g), b: f(b), a: 1. }.into())
}

/// The shadow chosen in Klassy, or the one it and Breeze have by default.
pub fn shadow() -> Option<Shape> {
    let klassy = read_ini(".config/klassy/klassyrc");
    let size = klassy.iter().find(|((_, k), _)| k == "ShadowSize").map(|(_, v)| v.as_str());
    Shape::named(size)
}

impl Palette {
    pub fn read() -> Self {
        let kde = read_ini(".config/kdeglobals");
        let klassy = read_ini(".config/klassy/klassyrc");
        let get = |g: &str, k: &str, or: &str| {
            let key = (format!("Colors:{g}"), k.to_string());
            kde.get(&key).and_then(|v| colour(v)).or_else(|| colour(or)).unwrap()
        };
        let glass = klassy
            .get(&("TitleBarOpacity".into(), "TitleBarOpacityActive".into()))
            .and_then(|v| v.parse::<f32>().ok())
            .map_or(1., |v| (v / 100.).clamp(0.3, 1.));
        let (window, accent) = (
            get("Window", "BackgroundNormal", "#101424"),
            get("Window", "DecorationFocus", "#2c45a0"),
        );
        let bad = get("Window", "ForegroundNegative", "#FF6A9D");
        Self {
            hover: window.blend(accent.opacity(0.7)),
            close: hsla(bad.h, 1., 0.5, 1.),
            window,
            view: get("View", "BackgroundNormal", "#090c16"),
            button: get("Button", "BackgroundAlternate", "#171e36"),
            accent,
            text: get("Window", "ForegroundNormal", "#ffffff"),
            dim: get("Window", "ForegroundInactive", "#73757f"),
            good: get("Window", "ForegroundPositive", "#31C193"),
            bad,
            glass,
        }
    }

    pub fn apply(&self, cx: &mut App) {
        let font = read_ini(".config/kdeglobals")
            .get(&("General".into(), "font".into()))
            .and_then(|f| {
                let mut f = f.split(',');
                Some((f.next()?.to_string(), f.next()?.parse::<f32>().ok()?))
            })
            .filter(|f| !f.0.is_empty() && f.1 > 0.);
        let (family, points) = font.unwrap_or(("Inter".into(), 10.));
        let p = *self;
        let mode = if p.window.l < 0.5 { ThemeMode::Dark } else { ThemeMode::Light };
        Theme::change(mode, None, cx);
        Theme::update(cx, |t| {
            t.font_family = family.into();
            t.font_size = px(points * 96. / 72.);
            t.radius = px(8.);
            let c = &mut t.colors;
            c.background = p.window;
            c.popover = p.window;
            c.popover_foreground = p.text;
            c.foreground = p.text;
            c.muted_foreground = p.dim;
            c.input = p.text.opacity(0.14);
            c.border = p.text.opacity(0.1);
            c.caret = p.text;
            c.ring = p.accent;
            c.primary = p.accent;
            c.selection = p.accent.opacity(0.6);
        });
    }
}

pub struct Assets;

macro_rules! icons {
    ($($n:literal),*) => {
        impl AssetSource for Assets {
            fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
                Ok(match path {
                    $($n => Some(Cow::Borrowed(include_bytes!(concat!("../assets/", $n)).as_slice())),)*
                    _ => None,
                })
            }
            fn list(&self, _: &str) -> gpui::Result<Vec<SharedString>> {
                Ok(vec![$($n.into()),*])
            }
        }
    };
}
icons!["minimize.svg", "maximize.svg", "restore.svg", "close.svg", "capture.svg", "trash.svg"];
