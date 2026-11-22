use egui::{Color32, Context, Id, Stroke, Theme};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Contrast {
    window: Color32,
    text: Color32,
    highlight: Color32,
    on_highlight: Color32,
    control: Color32,
    on_control: Color32,
    link: Color32,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SystemLook {
    accent: Option<Color32>,
    contrast: Option<Contrast>,
    motion: bool,
}
impl Default for SystemLook {
    fn default() -> Self {
        Self {
            accent: None,
            contrast: None,
            motion: true,
        }
    }
}

#[derive(Clone, Copy)]
pub struct Palette {
    pub chrome: Color32,
    pub surface: Color32,
    pub control: Color32,
    pub on_control: Color32,
    pub border: Color32,
    pub selected: Color32,
    pub hover: Color32,
    pub accent: Color32,
    pub on_accent: Color32,
    pub ink: Color32,
    pub muted: Color32,
    pub on_selected: Color32,
    pub green: Color32,
    pub contrast: bool,
}
fn luminance(c: Color32) -> f32 {
    let [r, g, b, _] = egui::Rgba::from(c).to_array();
    0.2126 * r + 0.7152 * g + 0.0722 * b
}
fn ratio(a: Color32, b: Color32) -> f32 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}
fn ink_on(bg: Color32) -> Color32 {
    if ratio(Color32::WHITE, bg) > ratio(Color32::BLACK, bg) {
        Color32::WHITE
    } else {
        Color32::BLACK
    }
}
fn accent_on(accent: Color32, bg: Color32) -> Color32 {
    let towards = ink_on(bg);
    (0..=16)
        .map(|i| accent.lerp_to_gamma(towards, i as f32 / 16.))
        .find(|&c| ratio(c, bg) >= 4.5)
        .unwrap_or(towards)
}
impl SystemLook {
    #[cfg(windows)]
    pub fn read() -> Self {
        use windows::UI::ViewManagement::{UIColorType, UISettings};
        use windows_sys::Win32::{
            Graphics::Gdi::*,
            UI::{
                Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW},
                WindowsAndMessaging::*,
            },
        };
        let mut hc = HIGHCONTRASTW {
            cbSize: size_of::<HIGHCONTRASTW>() as u32,
            ..Default::default()
        };
        let hc_on = unsafe {
            SystemParametersInfoW(SPI_GETHIGHCONTRAST, hc.cbSize, (&raw mut hc).cast(), 0)
        } != 0
            && hc.dwFlags & HCF_HIGHCONTRASTON != 0;
        let color = |index| {
            let b = unsafe { GetSysColor(index) }.to_le_bytes();
            Color32::from_rgb(b[0], b[1], b[2])
        };
        let contrast = hc_on.then(|| Contrast {
            window: color(COLOR_WINDOW),
            text: color(COLOR_WINDOWTEXT),
            highlight: color(COLOR_HIGHLIGHT),
            on_highlight: color(COLOR_HIGHLIGHTTEXT),
            control: color(COLOR_BTNFACE),
            on_control: color(COLOR_BTNTEXT),
            link: color(COLOR_HOTLIGHT),
        });
        let mut motion = 1i32;
        unsafe {
            SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, (&raw mut motion).cast(), 0)
        };
        let accent = UISettings::new()
            .and_then(|s| s.GetColorValue(UIColorType::Accent))
            .ok()
            .map(|c| Color32::from_rgb(c.R, c.G, c.B));
        Self {
            contrast,
            accent,
            motion: motion != 0,
        }
    }
    #[cfg(not(windows))]
    pub fn read() -> Self {
        Self::default()
    }
    fn palette(self, dark: bool) -> Palette {
        if let Some(c) = self.contrast {
            return Palette {
                chrome: c.window,
                surface: c.window,
                control: c.control,
                on_control: c.on_control,
                border: c.text,
                selected: c.highlight,
                hover: c.control,
                accent: c.highlight,
                on_accent: c.on_highlight,
                ink: c.text,
                muted: c.text,
                on_selected: c.on_highlight,
                green: c.text,
                contrast: true,
            };
        }
        let gray = Color32::from_gray;
        let surface = gray(if dark { 39 } else { 255 });
        let chrome = gray(if dark { 32 } else { 243 });
        let raw = self.accent.unwrap_or(if dark {
            Color32::from_rgb(96, 205, 255)
        } else {
            Color32::from_rgb(0, 95, 184)
        });
        let accent = accent_on(raw, if dark { surface } else { chrome });
        let ink = gray(if dark { 243 } else { 26 });
        Palette {
            chrome,
            surface,
            ink,
            control: gray(if dark { 49 } else { 250 }),
            on_control: ink,
            border: gray(if dark { 64 } else { 219 }),
            muted: gray(if dark { 198 } else { 83 }),
            hover: gray(if dark { 52 } else { 239 }),
            selected: surface.lerp_to_gamma(accent, if dark { 0.17 } else { 0.11 }),
            on_selected: ink,
            accent,
            on_accent: ink_on(accent),
            green: if dark {
                Color32::from_rgb(101, 203, 79)
            } else {
                Color32::from_rgb(18, 113, 51)
            },
            contrast: false,
        }
    }
    pub fn install(self, ctx: &Context) {
        let palettes = [self.palette(false), self.palette(true)];
        ctx.data_mut(|d| d.insert_temp(Id::new("tm-fluent-palettes"), palettes));
        for (theme, p) in [Theme::Light, Theme::Dark].into_iter().zip(palettes) {
            ctx.style_mut_of(theme, |s| {
                let v = &mut s.visuals;
                v.dark_mode = if p.contrast {
                    luminance(p.surface) < luminance(p.ink)
                } else {
                    theme == Theme::Dark
                };
                v.panel_fill = p.chrome;
                v.window_fill = p.surface;
                v.extreme_bg_color = p.surface;
                v.weak_text_color = Some(p.muted);
                v.text_edit_bg_color = Some(if p.contrast { p.surface } else { p.control });
                v.faint_bg_color = if p.contrast {
                    p.surface
                } else {
                    p.surface.lerp_to_gamma(p.ink, 0.028)
                };
                v.code_bg_color = p.control;
                v.hyperlink_color = self.contrast.map_or(p.accent, |c| c.link);
                v.selection.bg_fill = p.selected;
                v.selection.stroke =
                    Stroke::new(1.5_f32, if p.contrast { p.on_selected } else { p.accent });
                v.error_fg_color = if p.contrast {
                    p.ink
                } else if v.dark_mode {
                    Color32::from_rgb(255, 153, 164)
                } else {
                    Color32::from_rgb(164, 38, 44)
                };
                v.warn_fg_color = if p.contrast {
                    p.ink
                } else if v.dark_mode {
                    Color32::from_rgb(255, 210, 118)
                } else {
                    Color32::from_rgb(126, 76, 0)
                };
                v.window_stroke = Stroke::new(if p.contrast { 2.0_f32 } else { 1.0_f32 }, p.border);
                v.window_corner_radius = 8.into();
                v.menu_corner_radius = 6.into();
                let base = if v.dark_mode {
                    egui::Visuals::dark()
                } else {
                    egui::Visuals::light()
                };
                v.window_shadow = if p.contrast {
                    egui::epaint::Shadow::NONE
                } else {
                    base.window_shadow
                };
                v.popup_shadow = if p.contrast {
                    egui::epaint::Shadow::NONE
                } else {
                    base.popup_shadow
                };
                v.widgets.noninteractive.fg_stroke.color = p.ink;
                v.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, p.border);
                v.widgets.noninteractive.bg_fill = p.surface;
                v.widgets.noninteractive.weak_bg_fill = p.surface;
                for (w, fill, fg) in [
                    (&mut v.widgets.inactive, p.control, p.on_control),
                    (&mut v.widgets.hovered, p.hover, p.on_control),
                    (&mut v.widgets.active, p.selected, p.on_selected),
                    (&mut v.widgets.open, p.selected, p.on_selected),
                ] {
                    w.bg_fill = fill;
                    w.weak_bg_fill = fill;
                    w.corner_radius = 4.into();
                    w.expansion = 0.;
                    w.bg_stroke = Stroke::new(1.0_f32, p.border);
                    w.fg_stroke.color = fg;
                }
                v.widgets.active.bg_stroke = Stroke::new(1.5_f32, p.accent);
                s.spacing.button_padding = egui::vec2(9., 4.);
                s.interaction.tooltip_delay = 0.45;
                s.animation_time = if self.motion && !p.contrast { 0.12 } else { 0. };
                s.scroll_animation = if self.motion && !p.contrast {
                    Default::default()
                } else {
                    egui::style::ScrollAnimation::none()
                };
            });
        }
    }
}
impl Palette {
    pub fn new(dark: bool) -> Self {
        SystemLook::default().palette(dark)
    }
    pub fn get(ctx: &Context) -> Self {
        let dark = ctx.style().visuals.dark_mode;
        ctx.data(|d| d.get_temp::<[Self; 2]>(Id::new("tm-fluent-palettes")))
            .map_or_else(|| Self::new(dark), |v| v[dark as usize])
    }
    pub fn text(self) -> Color32 {
        self.ink
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn personalized_extreme_accents_leave_legible_actions_in_either_theme() {
        for c in [
            Color32::BLACK,
            Color32::WHITE,
            Color32::YELLOW,
            Color32::DARK_RED,
            Color32::from_rgb(120, 118, 122),
        ] {
            for dark in [true, false] {
                let p = SystemLook {
                    accent: Some(c),
                    ..Default::default()
                }
                .palette(dark);
                for (fg, bg) in [
                    (p.accent, p.chrome),
                    (p.on_accent, p.accent),
                    (p.ink, p.selected),
                    (p.muted, p.surface),
                ] {
                    assert!(ratio(fg, bg) >= 4.5, "{c:?} {dark} {fg:?} on {bg:?}");
                }
            }
        }
    }
    #[test]
    fn switching_contrast_does_not_flatten_user_color_pairs_or_leave_motion_disabled() {
        let ctx = Context::default();
        let c = Contrast {
            window: Color32::DARK_BLUE,
            text: Color32::WHITE,
            highlight: Color32::YELLOW,
            on_highlight: Color32::BLACK,
            control: Color32::BLACK,
            on_control: Color32::GREEN,
            link: Color32::LIGHT_BLUE,
        };
        for c in [
            c,
            Contrast {
                window: Color32::WHITE,
                text: Color32::BLACK,
                control: Color32::BLACK,
                on_control: Color32::WHITE,
                highlight: Color32::BLACK,
                on_highlight: Color32::YELLOW,
                ..c
            },
        ] {
            SystemLook {
                contrast: Some(c),
                ..Default::default()
            }
            .install(&ctx);
            for t in [Theme::Light, Theme::Dark] {
                let s = ctx.style_of(t);
                assert_eq!(s.visuals.window_fill, c.window);
                assert_eq!(s.visuals.dark_mode, luminance(c.window) < luminance(c.text));
                assert_eq!(s.visuals.text_edit_bg_color, Some(c.window));
                assert_eq!(s.visuals.widgets.inactive.fg_stroke.color, c.on_control);
                assert_eq!(s.visuals.widgets.active.fg_stroke.color, c.on_highlight);
                assert_eq!(s.animation_time, 0.);
            }
        }
        SystemLook {
            motion: false,
            ..Default::default()
        }
        .install(&ctx);
        assert_eq!(ctx.style_of(Theme::Light).animation_time, 0.);
        SystemLook::default().install(&ctx);
        assert!(!ctx.style_of(Theme::Light).visuals.dark_mode);
        assert!(ctx.style_of(Theme::Light).animation_time > 0.);
    }
}
