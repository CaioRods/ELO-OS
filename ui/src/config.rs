//! Config: the system settings app — appearance, dock, display & sound, network, about.
//! Settings apply immediately (they are read everywhere through `view::settings()`) and are
//! saved to %APPDATA%\Elo\settings.txt.

use crate::text::Weight;
use crate::view::{ACCENTS, Node, Settings, ink, settings};

pub const TABS: [&str; 5] = ["Appearance", "Dock", "Display & Sound", "Network", "About"];
pub const WALLPAPERS: [&str; 4] = ["Big Sur", "Lake", "Dusk", "Graphite"];

/// What the About tab shows about this machine.
pub struct About {
    pub gpu: String,
    pub screen: (u32, u32, f64),
}

/// Live values Config shows that belong to other parts of the system.
pub struct Shared {
    pub brightness: f64,
    pub volume: f64,
    pub wifi: bool,
    pub bt: bool,
    pub focus: bool,
}

fn path() -> std::path::PathBuf {
    std::path::Path::new(&std::env::var("APPDATA").unwrap_or_else(|_| ".".into())).join("Elo").join("settings.txt")
}

pub fn load() -> Settings {
    let mut s = Settings::default();
    let Ok(text) = std::fs::read_to_string(path()) else { return s };
    for line in text.lines() {
        let Some((k, v)) = line.split_once('=') else { continue };
        let (k, v) = (k.trim(), v.trim());
        let num = v.parse::<f64>().ok();
        let flag = v == "true";
        match k {
            "dark" => s.dark = flag,
            "accent" => s.accent = num.unwrap_or(0.0) as usize % ACCENTS.len(),
            "translucency" => s.translucency = num.unwrap_or(s.translucency).clamp(0.0, 1.0),
            "wallpaper" => s.wallpaper = num.unwrap_or(0.0) as usize % WALLPAPERS.len(),
            "dock_size" => s.dock_size = num.unwrap_or(s.dock_size).clamp(36.0, 80.0),
            "magnify" => s.magnify = flag,
            "magnify_amount" => s.magnify_amount = num.unwrap_or(s.magnify_amount).clamp(0.0, 0.8),
            "reduce_motion" => s.reduce_motion = flag,
            _ => {}
        }
    }
    s
}

pub fn save(s: &Settings) {
    let text = format!(
        "dark={}\naccent={}\ntranslucency={:.2}\nwallpaper={}\ndock_size={:.0}\nmagnify={}\nmagnify_amount={:.2}\nreduce_motion={}\n",
        s.dark, s.accent, s.translucency, s.wallpaper, s.dock_size, s.magnify, s.magnify_amount, s.reduce_motion
    );
    let p = path();
    if let Some(dir) = p.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(p, text);
}

fn title(t: &str) -> Node {
    Node::Text(t.into(), 22.0, Weight::Bold, ink(0.95))
}

fn note(t: &str) -> Node {
    Node::Text(t.into(), 13.0, Weight::Regular, ink(0.5))
}

/// The Config window for the current tab.
pub fn body(tab: usize, width: f64, shared: &Shared, about: &About) -> Node {
    let s = settings();
    let pct = |v: f64| (v * 100.0).round();
    let content = match tab {
        0 => vec![
            title("Appearance"),
            Node::Section("THEME".into()),
            Node::Segmented { id: "cfg:theme", options: vec!["Light", "Dark"], selected: s.dark as usize },
            Node::Swatches { id: "cfg:accent", label: "Accent color".into(), colors: ACCENTS.iter().map(|a| a.1).collect(), selected: s.accent },
            Node::Slider { id: "cfg:transl", label: "Glass translucency".into(), value: pct(s.translucency), min: 0.0, max: 100.0, enabled: true, unit: "%" },
            note("Lower values frost the glass more; higher values make it clearer."),
            Node::Section("WALLPAPER".into()),
            Node::Segmented { id: "cfg:wall", options: WALLPAPERS.to_vec(), selected: s.wallpaper },
        ],
        1 => vec![
            title("Dock"),
            Node::Slider { id: "cfg:dock", label: "Icon size".into(), value: s.dock_size, min: 36.0, max: 80.0, enabled: true, unit: " px" },
            Node::Toggle { id: "cfg:magnify", label: "Magnify on hover".into(), on: s.magnify },
            Node::Slider { id: "cfg:mag", label: "Magnification".into(), value: pct(s.magnify_amount), min: 0.0, max: 80.0, enabled: s.magnify, unit: "%" },
            note("Hover the dock to try it."),
        ],
        2 => vec![
            title("Display & Sound"),
            Node::Slider { id: "bright", label: "Brightness".into(), value: shared.brightness, min: 0.0, max: 100.0, enabled: true, unit: "%" },
            Node::Slider { id: "vol", label: "Volume".into(), value: shared.volume, min: 0.0, max: 100.0, enabled: true, unit: "%" },
            Node::Toggle { id: "cfg:motion", label: "Reduce motion".into(), on: s.reduce_motion },
            note("With reduced motion, animations stop bouncing and settle quickly."),
        ],
        3 => vec![
            title("Network"),
            Node::Toggle { id: "wifi", label: "Wi-Fi".into(), on: shared.wifi },
            note(if shared.wifi { "Connected to Elo-Home" } else { "Off" }),
            Node::Toggle { id: "bt", label: "Bluetooth".into(), on: shared.bt },
            Node::Toggle { id: "focus", label: "Focus (do not disturb)".into(), on: shared.focus },
        ],
        _ => {
            let (w, h, sc) = about.screen;
            let row = |k: &str, v: String| {
                Node::Row(12.0, vec![
                    Node::Fixed(150.0, Box::new(Node::Text(k.into(), 14.0, Weight::Regular, ink(0.55)))),
                    Node::Text(v, 14.0, Weight::Semibold, ink(0.88)),
                ])
            };
            vec![
                Node::Text("Elo OS".into(), 30.0, Weight::Bold, ink(0.95)),
                note("Developer Preview · 0.5"),
                Node::Divider,
                row("Graphics", about.gpu.clone()),
                row("Display", format!("{w} × {h}  ({:.0}% scale)", sc * 100.0)),
                row("Language", "Elo 0.5 — bytecode VM + interpreter".into()),
                row("Renderer", "Vello + wgpu · Liquid Glass compositor".into()),
                row("Host", "Windows (development build)".into()),
                row("Wallpaper", "Big Sur — Bradley Lembach, Unsplash".into()),
            ]
        }
    };
    let side_w = 180.0;
    let content_w = width - 2.0 * 22.0 - side_w - 24.0;
    let mut content = Node::Col(16.0, content);
    // Keep the window the same height on every tab.
    let h = content.height(content_w);
    if h < 380.0 {
        if let Node::Col(_, items) = &mut content {
            items.push(Node::Space(380.0 - h - 16.0));
        }
    }
    let mut side = vec![Node::Text("Config".into(), 24.0, Weight::Bold, ink(0.95)), Node::Space(4.0)];
    side.extend(TABS.iter().enumerate().map(|(i, t)| Node::Nav { id: "cfgnav", index: i, label: (*t).into(), selected: i == tab }));
    Node::Glass {
        id: "config",
        pad: 22.0,
        radius: 30.0,
        width: Some(width),
        child: Box::new(Node::Row(24.0, vec![Node::Fixed(side_w, Box::new(Node::Col(6.0, side))), content])),
    }
}

/// Applies a change and saves it.
pub fn update(f: impl FnOnce(&mut Settings)) -> Settings {
    let mut s = settings();
    f(&mut s);
    crate::view::set_settings(s);
    save(&s);
    s
}

