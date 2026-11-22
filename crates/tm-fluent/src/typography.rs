use egui::{Context, FontData, FontDefinitions, FontFamily, FontId, RichText, TextStyle, Ui};

pub fn fonts(ctx: &Context) {
    let mut defs = FontDefinitions::default();
    let dir = std::path::PathBuf::from(
        std::env::var_os("WINDIR").unwrap_or_else(|| r"C:\Windows".into()),
    )
    .join("Fonts");
    let mut register = |family: FontFamily, name: &str, files: &[&str]| {
        let mut fallback = defs
            .families
            .get(&family)
            .unwrap_or(&defs.families[&FontFamily::Proportional])
            .clone();
        if let Some(bytes) = files
            .iter()
            .find_map(|file| std::fs::read(dir.join(file)).ok())
        {
            defs.font_data
                .insert(name.into(), FontData::from_owned(bytes).into());
            fallback.insert(0, name.into());
        }
        defs.families.insert(family, fallback);
    };
    register(FontFamily::Proportional, "Segoe UI", &["segoeui.ttf"]);
    register(
        FontFamily::Name("semibold".into()),
        "Segoe UI Semibold",
        &["seguisb.ttf"],
    );
    register(
        FontFamily::Name("icons".into()),
        "Fluent symbols",
        &["SegoeIcons.ttf", "segmdl2.ttf"],
    );
    register(FontFamily::Monospace, "Consolas", &["consola.ttf"]);
    ctx.set_fonts(defs);
    ctx.options_mut(|o| o.zoom_with_keyboard = false);
    ctx.all_styles_mut(|s| {
        for (role, font) in [
            (TextStyle::Small, FontId::proportional(13.)),
            (TextStyle::Body, FontId::proportional(15.)),
            (
                TextStyle::Button,
                FontId::new(14., FontFamily::Name("semibold".into())),
            ),
            (
                TextStyle::Heading,
                FontId::new(22., FontFamily::Name("semibold".into())),
            ),
            (TextStyle::Monospace, FontId::monospace(14.)),
        ] {
            s.text_styles.insert(role, font);
        }
    });
}

pub fn section(ui: &Ui, text: &str, size: f32) -> RichText {
    let family = FontFamily::Name("semibold".into());
    let font = if ui.fonts(|f| f.families().contains(&family)) {
        family
    } else {
        FontFamily::Proportional
    };
    RichText::new(text).font(FontId::new(size, font)).strong()
}
