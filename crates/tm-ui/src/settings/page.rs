use super::{LangChoice, Page, Rate, Settings, Theme};
use eframe::egui::{self, Ui};
use tm_fluent::{Palette, Tone, notice, section, switch_row};
use tm_windows::i18n::tr;

#[derive(Copy, Clone, Eq, PartialEq)]
enum Key {
    Start,
    Rate,
    Admin,
    AlwaysAdmin,
    Top,
    Switch,
    Tray,
    Theme,
    Zoom,
    Compact,
    Reset,
    Confirm,
    Hwinfo,
    ProductUpdates,
    Language,
}
struct Pref(Key, &'static str, &'static str, &'static str);
const GROUPS: &[(&str, &[Pref])] = &[
    (
        "Общие",
        &[
            Pref(
                Key::Start,
                "Начальная страница",
                "Раздел, который откроется при запуске.",
                "старт раздел",
            ),
            Pref(
                Key::Rate,
                "Скорость обновления",
                "На паузе F5 по-прежнему получает один снимок.",
                "интервал частота пауза сбор",
            ),
            Pref(
                Key::Language,
                "Язык интерфейса",
                "Автоматически по языку Windows или вручную. Переключение применяется сразу.",
                "язык english русский language locale",
            ),
            Pref(
                Key::Admin,
                "Права администратора",
                "Перезапуск открывает доступ к дополнительным системным операциям.",
                "повышенные права uac",
            ),
            Pref(
                Key::AlwaysAdmin,
                "Всегда запускать от имени администратора",
                "Со следующего запуска TM будет запрашивать повышение прав. Если отменить запрос, окно откроется с обычными правами.",
                "запуск права при старте uac",
            ),
            Pref(
                Key::Hwinfo,
                "Дополнять датчики GPU из HWiNFO",
                "Обычно TM читает датчики сам. Если показания нет, разрешить чтение из уже работающей HWiNFO с включённым обменом Shared Memory.",
                "видеокарта драйвер напряжение температура hotspot источник",
            ),
        ],
    ),
    (
        "Внешний вид",
        &[
            Pref(
                Key::Theme,
                "Тема приложения",
                "Цвет выделения берётся из персонализации Windows.",
                "светлая темная тёмная система цвет акцент контраст",
            ),
            Pref(
                Key::Zoom,
                "Масштаб интерфейса",
                "Ctrl+плюс и Ctrl+минус меняют масштаб. Ctrl+0 возвращает 100 %.",
                "размер шрифт увеличение",
            ),
            Pref(
                Key::Compact,
                "Компактные строки таблиц",
                "Уменьшить интервал между строками, сохранив размер текста.",
                "плотность высота список",
            ),
            Pref(
                Key::Reset,
                "Исходное оформление",
                "Системная тема, масштаб 100 % и обычная плотность таблиц.",
                "сбросить настройки по умолчанию",
            ),
        ],
    ),
    (
        "Управление окнами",
        &[
            Pref(
                Key::Top,
                "Поверх остальных окон",
                "Оставлять диспетчер видимым при работе в других приложениях.",
                "закрепить всегда окно",
            ),
            Pref(
                Key::Switch,
                "Сворачивать после переключения",
                "При выборе «Переключиться» переходить в окно приложения.",
                "свернуть задача",
            ),
            Pref(
                Key::Tray,
                "Скрывать при сворачивании",
                "Вернуться в диспетчер можно через значок в области уведомлений.",
                "трей панель задач значок",
            ),
        ],
    ),
    (
        "Управление процессами",
        &[Pref(
            Key::Confirm,
            "Подтверждать режим эффективности",
            "Спрашивать перед включением режима для выбранного процесса.",
            "энергия eco запросить подтверждение",
        )],
    ),
    (
        "Обновления TM",
        &[Pref(
            Key::ProductUpdates,
            "Обновление приложения с GitHub",
            "",
            "версия релизы репозиторий автообновление при выходе",
        )],
    ),
];
fn matches(q: &str, group: &str, p: &Pref) -> bool {
    if q.is_empty() {
        return true;
    }
    let hay = format!("{group} {} {} {}", p.1, p.2, p.3)
        .to_lowercase()
        .replace('ё', "е");
    q.split_whitespace().all(|v| hay.contains(v))
}
fn setting(ui: &mut Ui, p: &Pref, space: f32, control: impl FnOnce(&mut Ui, egui::Id)) {
    egui::Frame::new()
        .inner_margin(egui::Margin::symmetric(8, 6))
        .show(ui, |ui| {
            let width = ui.available_width();
            ui.set_width(width);
            let caption = |ui: &mut Ui| {
                let title = ui.label(tr(p.1));
                ui.add(egui::Label::new(egui::RichText::new(tr(p.2)).small().weak()).wrap());
                title.id
            };
            if width < space + 205. {
                let title = caption(ui);
                ui.add_space(2.);
                control(ui, title);
            } else {
                ui.horizontal(|ui| {
                    let title = ui
                        .allocate_ui_with_layout(
                            egui::vec2(width - space - 12., 0.),
                            egui::Layout::top_down(egui::Align::Min),
                            caption,
                        )
                        .inner;
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        control(ui, title)
                    });
                });
            }
        });
}

fn admin_launch_switch(ui: &mut Ui, p: &Pref) -> std::io::Result<()> {
    use tm_windows::installation::{always_run_as_admin, set_always_run_as_admin};
    match always_run_as_admin() {
        Ok(mut enabled) => {
            if switch_row(ui, tr(p.1), tr(p.2), &mut enabled).changed() {
                set_always_run_as_admin(enabled)?;
            }
        }
        Err(e) => {
            ui.add_enabled_ui(false, |ui| {
                switch_row(
                    ui,
                    p.1,
                    &tm_windows::i18n::fmt_tr(
                        "Не удалось прочитать параметр: {0}",
                        &[e.to_string()],
                    ),
                    &mut false,
                );
            });
        }
    }
    Ok(())
}

impl Settings {
    pub fn show_filtered(
        &mut self,
        ui: &mut Ui,
        query: &mut String,
        updates: &mut crate::updates::Updates,
    ) -> std::io::Result<bool> {
        let mut elevate = Ok(false);
        let q = query.trim().to_lowercase().replace('ё', "е");
        let elevated = crate::instance::elevated();
        let colors = Palette::get(ui.ctx());
        egui::ScrollArea::vertical()
            .id_salt("settings-list")
            .show(ui, |ui| {
                ui.set_width(ui.available_width().min(880.));
                let mut any = false;
                for &(group, items) in GROUPS {
                    let mut visible = items
                        .iter()
                        .filter(|p| (p.0 != Key::Admin || !elevated) && matches(&q, group, p))
                        .peekable();
                    if visible.peek().is_none() {
                        continue;
                    }
                    ui.add_space(if any { 13. } else { 3. });
                    any = true;
                    ui.label(section(ui, tr(group), 17.));
                    egui::Frame::new()
                        .fill(colors.surface)
                        .stroke(egui::Stroke::new(1.0_f32, colors.border))
                        .corner_radius(7)
                        .inner_margin(egui::Margin::symmetric(5, 3))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            for (i, p) in visible.enumerate() {
                                if i > 0 {
                                    ui.separator();
                                }
                                ui.push_id(p.1, |ui| match p.0 {
                                    Key::ProductUpdates => updates.controls(ui, self),
                                    Key::Top
                                    | Key::Switch
                                    | Key::Tray
                                    | Key::Compact
                                    | Key::Hwinfo
                                    | Key::Confirm => {
                                        let val = match p.0 {
                                            Key::Top => &mut self.on_top,
                                            Key::Switch => &mut self.minimize_on_switch,
                                            Key::Tray => &mut self.hide_minimized,
                                            Key::Compact => &mut self.compact,
                                            Key::Hwinfo => &mut self.hwinfo_fallback,
                                            _ => &mut self.confirm_efficiency,
                                        };
                                        switch_row(ui, tr(p.1), tr(p.2), val);
                                    }
                                    Key::Start => setting(ui, p, 226., |ui, title| {
                                        egui::ComboBox::from_id_salt("start-page")
                                            .width(ui.available_width().min(215.))
                                            .truncate()
                                            .selected_text(if self.remember_last {
                                                tr("Последний рабочий раздел")
                                            } else {
                                                self.page().title()
                                            })
                                            .show_ui(ui, |ui| {
                                                if ui
                                                    .selectable_label(
                                                        self.remember_last,
                                                        tr("Последний рабочий раздел"),
                                                    )
                                                    .clicked()
                                                {
                                                    self.remember_last = true;
                                                    ui.close();
                                                }
                                                for page in Page::ALL
                                                    .into_iter()
                                                    .filter(|p| *p != Page::Settings)
                                                {
                                                    if ui
                                                        .selectable_label(
                                                            !self.remember_last
                                                                && self.start == page as usize,
                                                            page.title(),
                                                        )
                                                        .clicked()
                                                    {
                                                        self.remember_last = false;
                                                        self.start = page as usize;
                                                        ui.close();
                                                    }
                                                }
                                            })
                                            .response
                                            .labelled_by(title);
                                    }),
                                    Key::Rate => setting(ui, p, 185., |ui, title| {
                                        let rates = [
                                            (Rate::High, "Часто · 0,5 с"),
                                            (Rate::Normal, "Обычно · 1 с"),
                                            (Rate::Low, "Редко · 4 с"),
                                            (Rate::Paused, "Пауза"),
                                        ];
                                        let label =
                                            rates.iter().find(|(r, _)| *r == self.rate).unwrap().1;
                                        egui::ComboBox::from_id_salt("refresh-rate")
                                            .selected_text(tr(label))
                                            .show_ui(ui, |ui| {
                                                for (r, name) in rates {
                                                    if ui
                                                        .selectable_label(self.rate == r, tr(name))
                                                        .clicked()
                                                    {
                                                        self.set_rate(r);
                                                        ui.close();
                                                    }
                                                }
                                            })
                                            .response
                                            .labelled_by(title);
                                    }),
                                    Key::Language => setting(ui, p, 205., |ui, title| {
                                        let selected = match self.language {
                                            LangChoice::Auto => tr("Авто (язык Windows)"),
                                            LangChoice::Russian => "Русский",
                                            LangChoice::English => "English",
                                        };
                                        egui::ComboBox::from_id_salt("interface-language")
                                            .selected_text(selected)
                                            .show_ui(ui, |ui| {
                                                for (v, name) in [
                                                    (LangChoice::Auto, tr("Авто (язык Windows)")),
                                                    (LangChoice::Russian, "Русский"),
                                                    (LangChoice::English, "English"),
                                                ] {
                                                    ui.selectable_value(
                                                        &mut self.language,
                                                        v,
                                                        name,
                                                    );
                                                }
                                            })
                                            .response
                                            .labelled_by(title);
                                    }),
                                    Key::Admin => setting(ui, p, 180., |ui, _| {
                                        if ui
                                            .button(tr("Перезапустить…"))
                                            .on_hover_text(tr(
                                                "Перезапустить с правами администратора",
                                            ))
                                            .clicked()
                                        {
                                            elevate = Ok(true);
                                        }
                                    }),
                                    Key::AlwaysAdmin => {
                                        if let Err(e) = admin_launch_switch(ui, p) {
                                            elevate = Err(e);
                                        }
                                    }
                                    Key::Theme => setting(ui, p, 295., |ui, _| {
                                        ui.horizontal_wrapped(|ui| {
                                            for (v, name) in [
                                                (Theme::System, "Как в системе"),
                                                (Theme::Light, "Светлая"),
                                                (Theme::Dark, "Тёмная"),
                                            ] {
                                                tm_fluent::tab(ui, &mut self.theme, v, tr(name));
                                            }
                                        });
                                    }),
                                    Key::Zoom => setting(ui, p, 110., |ui, title| {
                                        egui::ComboBox::from_id_salt("ui-zoom")
                                            .selected_text(format!("{} %", self.zoom))
                                            .show_ui(ui, |ui| {
                                                let mut v = vec![
                                                    80, 90, 100, 110, 125, 150, 175, self.zoom,
                                                ];
                                                v.sort_unstable();
                                                v.dedup();
                                                for n in v {
                                                    ui.selectable_value(
                                                        &mut self.zoom,
                                                        n,
                                                        format!("{n} %"),
                                                    );
                                                }
                                            })
                                            .response
                                            .labelled_by(title);
                                    }),
                                    Key::Reset => setting(ui, p, 190., |ui, _| {
                                        if ui.button(tr("Сбросить оформление")).clicked()
                                        {
                                            self.theme = Theme::System;
                                            self.zoom = 100;
                                            self.compact = false;
                                        }
                                    }),
                                });
                            }
                        });
                }
                if !any {
                    notice(
                        ui,
                        Tone::Info,
                        "Параметры не найдены",
                        "Попробуйте название настройки, например «тема» или «масштаб».",
                        |ui| {
                            if ui.button(tr("Очистить поиск")).clicked() {
                                query.clear();
                            }
                        },
                    );
                }
            });
        elevate
    }
}
