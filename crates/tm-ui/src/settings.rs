use crate::shell::{Page, ShellPreferences};
use eframe::egui;
use serde::{Deserialize, Serialize};
use std::{
    fs, io,
    path::{Path, PathBuf},
    time::Duration,
};
mod page;

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq)]
enum Theme {
    Light,
    Dark,
    #[default]
    System,
}
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub enum LanguageChoice {
    #[default]
    Auto,
    Russian,
    English,
}
impl LanguageChoice {
    pub fn resolve(self) -> tm_windows::i18n::Lang {
        match self {
            Self::Auto => tm_windows::i18n::Lang::detect(),
            Self::Russian => tm_windows::i18n::Lang::Ru,
            Self::English => tm_windows::i18n::Lang::En,
        }
    }
}
use LanguageChoice as LangChoice;
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq)]
enum Rate {
    High,
    #[default]
    Normal,
    Low,
    Paused,
}
#[derive(Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Settings {
    pub window_size: Option<[f32; 2]>,
    pub performance_device_width: f32,
    pub maximized: bool,
    theme: Theme,
    rate: Rate,
    resume_rate: Rate,
    start: usize,
    remember_last: bool,
    last_work: usize,
    pub graphs: crate::performance::GraphPreferences,
    pub performance: crate::performance::PerformanceWorkspace,
    pub on_top: bool,
    pub minimize_on_switch: bool,
    pub hide_minimized: bool,
    pub confirm_efficiency: bool,
    pub hwinfo_fallback: bool,
    pub auto_update: bool,
    pub next_update_check: u64,
    pub shell: ShellPreferences,
    zoom: u16,
    compact: bool,
    language: LangChoice,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            window_size: None,
            performance_device_width: crate::performance::DEFAULT_DEVICE_WIDTH,
            maximized: false,
            theme: Theme::System,
            rate: Rate::Normal,
            resume_rate: Rate::Normal,
            start: 0,
            remember_last: false,
            last_work: 0,
            graphs: Default::default(),
            performance: Default::default(),
            on_top: false,
            minimize_on_switch: false,
            hide_minimized: false,
            confirm_efficiency: true,
            hwinfo_fallback: false,
            auto_update: true,
            next_update_check: 0,
            shell: Default::default(),
            zoom: 100,
            compact: false,
            language: LanguageChoice::Auto,
        }
    }
}
impl Settings {
    pub fn path() -> io::Result<PathBuf> {
        std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .map(|p| p.join("TM-TaskManager").join("settings.json"))
            .ok_or_else(|| io::Error::other("Windows не предоставила каталог LocalAppData."))
    }
    pub fn load(path: &Path) -> io::Result<Self> {
        match fs::read(path) {
            Ok(bytes) => {
                let mut s: Self = serde_json::from_slice(&bytes).map_err(io::Error::other)?;
                s.zoom = s.zoom.clamp(80, 175);
                if s.start >= Page::ALL.len() {
                    s.start = Page::Processes as usize;
                }
                Ok(s)
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e),
        }
    }
    pub fn save(&self, path: &Path) -> io::Result<()> {
        let parent = path
            .parent()
            .ok_or_else(|| io::Error::other("Недоступен каталог настроек."))?;
        fs::create_dir_all(parent)?;
        let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
        fs::write(&tmp, serde_json::to_vec_pretty(self)?)?;
        let result = fs::rename(&tmp, path);
        if result.is_err() {
            let _ = fs::remove_file(tmp);
        }
        result
    }
    pub fn page(&self) -> Page {
        Page::from_slot(self.start).unwrap_or_default()
    }
    pub fn launch_page(&self) -> Page {
        if self.remember_last {
            Page::from_slot(self.last_work)
                .filter(|p| *p != Page::Settings)
                .unwrap_or_default()
        } else {
            self.page()
        }
    }
    pub fn visited(&mut self, page: Page) {
        if self.remember_last && page != Page::Settings {
            self.last_work = page as usize;
        }
    }
    pub fn interval(&self) -> Option<Duration> {
        match self.rate {
            Rate::High => Some(Duration::from_millis(500)),
            Rate::Normal => Some(Duration::from_secs(1)),
            Rate::Low => Some(Duration::from_secs(4)),
            Rate::Paused => None,
        }
    }
    fn set_rate(&mut self, rate: Rate) {
        if rate != Rate::Paused {
            self.resume_rate = rate;
        } else if self.rate != Rate::Paused {
            self.resume_rate = self.rate;
        }
        self.rate = rate;
    }
    pub fn toggle_updates(&mut self) {
        self.set_rate(if self.rate != Rate::Paused {
            Rate::Paused
        } else if self.resume_rate == Rate::Paused {
            Rate::Normal
        } else {
            self.resume_rate
        });
    }
    pub fn apply(&self, ctx: &egui::Context, previous: Option<&Self>) {
        if previous.is_none_or(|p| p.language != self.language) {
            tm_windows::i18n::set(self.language.resolve());
            ctx.request_repaint();
        }
        if previous.is_none_or(|p| p.zoom != self.zoom) {
            ctx.set_zoom_factor(f32::from(self.zoom.clamp(80, 175)) / 100.);
        }
        if previous.is_none_or(|p| p.compact != self.compact) {
            crate::appearance::set_density(ctx, self.compact);
        }
        if previous.is_none_or(|old| old.theme != self.theme) {
            let (client, frame) = match self.theme {
                Theme::System => (
                    egui::ThemePreference::System,
                    egui::SystemTheme::SystemDefault,
                ),
                Theme::Dark => (egui::ThemePreference::Dark, egui::SystemTheme::Dark),
                Theme::Light => (egui::ThemePreference::Light, egui::SystemTheme::Light),
            };
            ctx.set_theme(client);
            ctx.send_viewport_cmd(egui::ViewportCommand::SetTheme(frame));
        }
        if previous.is_none_or(|old| old.on_top != self.on_top) {
            ctx.send_viewport_cmd(egui::ViewportCommand::WindowLevel(if self.on_top {
                egui::WindowLevel::AlwaysOnTop
            } else {
                egui::WindowLevel::Normal
            }));
        }
    }
    pub fn zoom_shortcuts(&mut self, ctx: &egui::Context) {
        use egui::{Key, Modifiers};
        if ctx.memory(|m| m.top_modal_layer().is_some()) || egui::Popup::is_any_open(ctx) {
            return;
        }
        ctx.input_mut(|i| {
            if i.consume_key(Modifiers::CTRL, Key::Plus)
                || i.consume_key(Modifiers::CTRL, Key::Equals)
            {
                self.zoom = self.zoom.saturating_add(10).clamp(80, 175);
            } else if i.consume_key(Modifiers::CTRL, Key::Minus) {
                self.zoom = self.zoom.saturating_sub(10).clamp(80, 175);
            } else if i.consume_key(Modifiers::CTRL, Key::Num0) {
                self.zoom = 100;
            }
        });
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pause_survives_restart_without_losing_rate_or_last_working_page() {
        let mut shell = crate::shell::Shell::default();
        shell.navigate(Page::Performance);
        shell.navigate(Page::Settings);
        let mut s = Settings {
            remember_last: true,
            ..Default::default()
        };
        s.visited(shell.working_page().unwrap());
        s.set_rate(Rate::Low);
        s.toggle_updates();
        s.visited(Page::Settings);
        let mut restored: Settings =
            serde_json::from_slice(&serde_json::to_vec(&s).unwrap()).unwrap();
        assert_eq!(restored.interval(), None);
        assert_eq!(restored.launch_page(), Page::Performance);
        restored.toggle_updates();
        assert_eq!(restored.interval(), Some(Duration::from_secs(4)));
        restored.remember_last = false;
        assert_eq!(restored.launch_page(), Page::Processes);
        let mut old: Settings = serde_json::from_str(r#"{"rate":"Paused","start":6}"#).unwrap();
        assert!(!old.hwinfo_fallback);
        old.hwinfo_fallback = true;
        let old_json = serde_json::to_vec(&old).unwrap();
        old = serde_json::from_slice(&old_json).unwrap();
        assert!(old.hwinfo_fallback && old.interval().is_none());
        old.toggle_updates();
        assert_eq!(old.interval(), Some(Duration::from_secs(1)));
        assert_eq!(
            old.performance,
            crate::performance::PerformanceWorkspace::default()
        );
        old.performance.hide_inactive_devices = false;
        old.performance.pinned_devices.push("gpu-0".into());
        let saved = serde_json::to_vec(&old).unwrap();
        let reloaded: Settings = serde_json::from_slice(&saved).unwrap();
        assert!(!reloaded.performance.hide_inactive_devices);
        assert_eq!(
            reloaded.performance.pinned_devices,
            vec!["gpu-0".to_owned()]
        );
        assert_eq!(old.launch_page(), Page::Services);
    }
    #[test]
    fn native_caption_follows_theme_changes_but_is_not_reset_on_refresh() {
        use egui::{SystemTheme, ViewportCommand, ViewportId};
        let ctx = egui::Context::default();
        let mut previous = None;
        for (theme, expected) in [
            (Theme::Dark, Some(SystemTheme::Dark)),
            (Theme::Dark, None),
            (Theme::Light, Some(SystemTheme::Light)),
            (Theme::System, Some(SystemTheme::SystemDefault)),
        ] {
            let settings = Settings {
                theme,
                ..Default::default()
            };
            let frame = ctx.run(Default::default(), |ctx| {
                settings.apply(ctx, previous.as_ref())
            });
            let commands: Vec<_> = frame.viewport_output[&ViewportId::ROOT]
                .commands
                .iter()
                .filter_map(|command| match command {
                    ViewportCommand::SetTheme(t) => Some(*t),
                    _ => None,
                })
                .collect();
            assert_eq!(commands, expected.into_iter().collect::<Vec<_>>());
            previous = Some(settings);
        }
    }
    #[test]
    fn settings_roundtrip_and_migration() {
        let p: Settings =
            serde_json::from_str(r#"{"theme":"Dark","start":3,"on_top":true}"#).unwrap();
        assert_eq!(p.page(), Page::Startup);
        assert_eq!(
            p.performance_device_width,
            crate::performance::DEFAULT_DEVICE_WIDTH
        );
        assert!(p.on_top && p.confirm_efficiency);
        assert_eq!(p.zoom, 100);
        assert!(!p.compact);
        let value = serde_json::to_vec(&p).unwrap();
        assert!(p == serde_json::from_slice(&value).unwrap());
    }
    #[test]
    fn zoom_shortcuts_roundtrip_without_resetting_other_preferences() {
        let ctx = egui::Context::default();
        let mut settings = Settings {
            on_top: true,
            compact: true,
            ..Default::default()
        };
        let mut press = |key| {
            let _ = ctx.run(
                egui::RawInput {
                    events: vec![egui::Event::Key {
                        key,
                        physical_key: Some(key),
                        pressed: true,
                        repeat: false,
                        modifiers: egui::Modifiers::CTRL,
                    }],
                    ..Default::default()
                },
                |ctx| settings.zoom_shortcuts(ctx),
            );
            serde_json::from_slice::<Settings>(&serde_json::to_vec(&settings).unwrap()).unwrap()
        };
        assert_eq!(press(egui::Key::Equals).zoom, 110);
        assert_eq!(press(egui::Key::Plus).zoom, 120);
        assert_eq!(press(egui::Key::Minus).zoom, 110);
        let reset = press(egui::Key::Num0);
        assert!(reset.zoom == 100 && reset.compact && reset.on_top);
    }
    #[test]
    fn device_list_width_survives_settings_roundtrip() {
        let settings = Settings {
            performance_device_width: 347.0,
            ..Settings::default()
        };
        let restored: Settings =
            serde_json::from_slice(&serde_json::to_vec(&settings).unwrap()).unwrap();
        assert_eq!(restored.performance_device_width, 347.0);
    }
}
