use super::*;
#[test]
fn all_pages_keep_the_page_caption_and_a_working_primary_control_at_supported_scales() {
    let records = [rows::tests::record(90, 10, 0)];
    for (width, height, zoom, dpi) in [
        (690., 450., 1.75, 1.25),
        (1100., 720., 1., 1.),
        (1920., 1080., 1.25, 2.),
    ] {
        for dark in [false, true] {
            let ctx = Context::default();
            crate::fonts(&ctx);
            ctx.set_theme(if dark {
                ThemePreference::Dark
            } else {
                ThemePreference::Light
            });
            let mut shell = Shell::default();
            let mut management = crate::management::Management::offline_fixture();
            let mut perf = crate::performance::Performance::default();
            let mut settings = crate::settings::Settings::default();
            let mut updates = crate::updates::Updates::default();
            let mut snapshots = crate::snapshots::Workbench::default();
            for page in Page::ALL {
                shell.navigate(page);
                let mut out = None;
                for _ in 0..3 {
                    let mut i = geometry_input(dpi * zoom, vec![]);
                    i.screen_rect = Some(Rect::from_min_size(
                        Pos2::ZERO,
                        vec2(width / zoom, height / zoom),
                    ));
                    ctx.begin_pass(i);
                    shell.show(&ctx, &records, 1, Default::default(), |p, ui, q| match p {
                        Page::Settings => {
                            settings.show_filtered(ui, q, &mut updates).unwrap();
                        }
                        Page::Performance => perf.show_filtered(ui, q),
                        Page::Snapshots => {
                            snapshots.show(ui, q, &records);
                        }
                        _ => management.show(p, ui, q, &records),
                    });
                    out = Some(ctx.end_pass());
                }
                let out = out.unwrap();
                let text_visible = |text: &str| {
                    out.shapes.iter().any(|s| {
                        if let Shape::Text(t) = &s.shape
                            && t.galley.job.text == text
                        {
                            let b = t.galley.rect.translate(t.pos.to_vec2());
                            !t.galley.elided
                                && s.clip_rect.expand(1.).contains_rect(b)
                                && b.right() <= width / zoom + 1.
                                && b.bottom() <= height / zoom + 1.
                        } else {
                            false
                        }
                    })
                };
                assert!(
                    text_visible(page.title()),
                    "{page:?}, {width}, {zoom}: heading clipped"
                );
                let action = match page {
                    Page::Processes | Page::Details => "Ресурсы…",
                    Page::Settings => "Общие",
                    Page::Snapshots => "Снять A",
                    Page::Startup => "Все  0",
                    Page::History => "Сеть Windows",
                    Page::Performance => "Получение показателей оборудования…",
                    _ => "Обновить",
                };
                assert!(
                    text_visible(action),
                    "{page:?}, {width}, {zoom}: {action} clipped"
                );
            }
        }
    }
}
