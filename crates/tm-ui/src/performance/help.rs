use tm_windows::i18n::{fmt_tr, tr};
mod topics;

use eframe::egui::{self, Id, Key, Rect, RichText, Sense, Ui};
use std::{hash::Hash, time::Duration};
use tm_windows::performance::{Kind, Snapshot, Unit};

struct Card {
    title: String,
    value: String,
    meaning: &'static str,
    source: &'static str,
    context: String,
}
impl Card {
    fn show(&self, ui: &mut Ui, pinned: bool) {
        ui.spacing_mut().item_spacing.y = 5.;
        ui.label(crate::appearance::section(ui, &self.title, 17.));
        if !self.value.is_empty() {
            ui.label(
                RichText::new(&self.value)
                    .strong()
                    .color(ui.visuals().hyperlink_color),
            );
        }
        ui.label(self.meaning);
        if !self.context.is_empty() {
            ui.separator();
            ui.label(&self.context);
        }
        ui.label(RichText::new(self.source).small().weak());
        if !pinned {
            ui.label(RichText::new("Щелчок или Enter — закрепить").small().weak());
        }
    }
    fn text(&self) -> String {
        [
            &*self.title,
            &self.value,
            self.meaning,
            &self.context,
            self.source,
        ]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("\r\n")
    }
}
const DELAY: f64 = 0.75;
#[derive(Default)]
pub(super) struct Help {
    hovering: Option<(Id, f64)>,
    hidden: Option<Id>,
    last_open: Option<f64>,
    pinned: Option<(Card, egui::Pos2, Id)>,
}
impl Help {
    pub fn attach(
        &mut self,
        ui: &mut Ui,
        rect: Rect,
        salt: impl Hash,
        kind: Kind,
        key: &str,
        value: &str,
        s: &Snapshot,
    ) {
        let Some((meaning, source)) = topics::topic(kind, key) else {
            return;
        };
        let id = ui.make_persistent_id(("metric-help", salt));
        let resp = ui
            .interact(rect, id, Sense::click())
            .on_hover_cursor(egui::CursorIcon::Help);
        resp.widget_info(|| {
            egui::WidgetInfo::labeled(
                egui::WidgetType::Button,
                true,
                fmt_tr("{0}: {1}. Пояснение", &[key.to_string(), value.to_string()]),
            )
        });
        let card = || Card {
            title: key.into(),
            value: value.into(),
            meaning,
            source,
            context: context(kind, key, value, s),
        };
        if resp.has_focus() {
            ui.painter().rect_stroke(
                rect.expand(1.),
                3.,
                ui.visuals().selection.stroke,
                egui::StrokeKind::Inside,
            );
        }
        if resp.clicked() {
            self.pinned = Some((card(), rect.left_bottom(), id));
            self.hidden = Some(id);
            return;
        }
        if !resp.hovered() {
            if self.hovering.is_some_and(|(x, _)| x == id) {
                self.hovering = None;
            }
            if self.hidden == Some(id) {
                self.hidden = None;
            }
            return;
        }
        if self.pinned.is_some() || self.hidden == Some(id) {
            return;
        }
        if ui.input(|i| i.key_pressed(Key::Escape)) {
            self.hidden = Some(id);
            return;
        }
        let now = ui.input(|i| i.time);
        let start = match self.hovering {
            Some((x, t)) if x == id => t,
            _ => {
                self.hovering = Some((id, now));
                now
            }
        };
        let grace = self.last_open.is_some_and(|t| now - t < 0.18);
        if !grace && now - start < DELAY {
            ui.ctx()
                .request_repaint_after(Duration::from_secs_f64((DELAY - now + start).max(0.001)));
            return;
        }
        if !egui::Tooltip::should_show_tooltip(&resp) {
            return;
        }
        self.last_open = Some(now);
        let width = (ui.ctx().screen_rect().width() - 24.).clamp(90., 310.);
        let mut tip = egui::Tooltip::for_widget(&resp).width(width).gap(6.);
        tip.popup = tip.popup.frame(
            egui::Frame::popup(ui.style())
                .inner_margin(10)
                .corner_radius(7),
        );
        tip.show(|ui| {
            ui.set_max_width(width);
            card().show(ui, false);
        });
    }
    pub fn window(&mut self, ui: &Ui) {
        let Some((card, pos, id)) = &self.pinned else {
            return;
        };
        let mut open = true;
        let close = ui.memory(|m| m.top_modal_layer().is_none())
            && !egui::Popup::is_any_open(ui.ctx())
            && ui
                .ctx()
                .input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape));
        let w = (ui.ctx().screen_rect().width() - 36.).clamp(100., 330.);
        if !close {
            egui::Window::new(tr("Справка по показателю"))
                .id(Id::new("pinned-perf-help"))
                .open(&mut open)
                .default_pos(*pos)
                .resizable(false)
                .collapsible(false)
                .default_width(w)
                .show(ui.ctx(), |ui| {
                    ui.set_width(w);
                    egui::ScrollArea::vertical()
                        .id_salt(("metric-help-text", id))
                        .max_height((ui.ctx().screen_rect().height() - 130.).max(38.))
                        .show(ui, |ui| card.show(ui, true));
                    ui.separator();
                    ui.horizontal_wrapped(|ui| {
                        crate::appearance::copy_button(ui, id, tr("Копировать"), || {
                            card.text()
                        });
                        ui.label(
                            RichText::new(tr("Значение при открытии · Esc — закрыть"))
                                .small()
                                .weak(),
                        );
                    });
                });
        }
        if close || !open {
            ui.memory_mut(|m| m.request_focus(*id));
            self.hidden = Some(*id);
            self.pinned = None;
        }
    }
}
fn context(kind: Kind, key: &str, value: &str, s: &Snapshot) -> String {
    let bytes = |n| Unit::Bytes.format(Some(n as f64));
    if key == "Структура памяти"
        && let Some(r) = s.resources.iter().find(|r| r.kind == Kind::Memory)
    {
        return r
            .composition
            .iter()
            .map(|(k, n)| format!("{k}: {}", Unit::Bytes.format(Some(*n))))
            .collect::<Vec<_>>()
            .join("\n");
    }
    if key == "Зарезервировано аппаратно" {
        let mut facts = Vec::new();
        for g in &s.paging.gpus {
            if g.integrated == Some(true) {
                facts.push(fmt_tr("Встроенная графика: {0}.", &[g.name.clone()]));
            }
            if let Some(n) = g.dedicated_system.filter(|n| *n > 0) {
                facts.push(fmt_tr(
                    "Для {0} драйвер подтверждает выделение {1} системной ОЗУ при загрузке.",
                    &[g.name.clone(), bytes(n)],
                ));
            } else if g.integrated == Some(true) && g.dedicated_video > 0 {
                facts.push(fmt_tr("Для графики выделено {0} видеопамяти. У встроенного GPU она обычно берётся из ОЗУ. Точную долю в общем резерве {1} Windows не раскрывает.", &[bytes(g.dedicated_video), value.to_string()]));
            }
        }
        if facts.is_empty() {
            facts.push(tr("Windows не сообщила, какая часть резерва выделена графике.").into());
        }
        if let Some(r) = s.resources.iter().find(|r| r.kind == Kind::Memory)
            && let Some((_, installed)) = r.details.iter().find(|(k, _)| k == "Установлено")
            && let Some(usable) = r.series.first().and_then(|v| v.limit)
        {
            facts.insert(
                0,
                fmt_tr(
                    "Установлено {0}; Windows доступно {1}.",
                    &[installed.to_string(), Unit::Bytes.format(Some(usable))],
                ),
            );
        }
        return facts.join(" ");
    }
    if matches!(key, "Выделено" | "Запас до лимита")
        && let (Some(used), Some(max)) = (s.paging.commit, s.paging.limit)
    {
        return fmt_tr(
            "Сейчас до предела остаётся {0}. Фактическое место на диске показано во вкладке «Файл подкачки».",
            &[bytes(max.saturating_sub(used))],
        );
    }
    if key == "Доступно" && kind == Kind::Memory {
        return tr("В это число входит память в ожидании: в ней ещё есть полезные данные, но Windows может быстро отдать её программе.").into();
    }
    if key == "Температура" && kind == Kind::Cpu && value == "—" {
        return tr(
            "Проверьте состояние службы TM на вкладке «Датчики». Термозоны ACPI показаны отдельно.",
        )
        .into();
    }
    if key == "Файл подкачки" && kind == Kind::Disk && value == "Да" {
        return tr("Кнопка «Разобрать подкачку» откроет активные файлы на этом диске.").into();
    }
    if value == "—" {
        tr("Источник не вернул показание. Прочерк не означает ноль.").into()
    } else {
        String::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{Context, Event, Pos2, RawInput, Vec2};
    use std::time::Instant;
    use tm_windows::performance::paging::GpuMemory;
    fn snapshot() -> Snapshot {
        Snapshot {
            at: Instant::now(),
            resources: vec![],
            accelerators: Default::default(),
            cpu_percent: None,
            memory_percent: None,
            disk_percent: None,
            network_percent: None,
            paging: Default::default(),
        }
    }
    #[test]
    fn reserve_explanation_distinguishes_video_capacity_from_boot_allocated_ram() {
        let mut s = snapshot();
        s.paging.gpus = vec![
            GpuMemory {
                name: "discrete".into(),
                integrated: Some(false),
                dedicated_video: 16 << 30,
                ..Default::default()
            },
            GpuMemory {
                name: "integrated".into(),
                integrated: Some(true),
                dedicated_video: 2 << 30,
                dedicated_system: Some(0),
            },
        ];
        let explain =
            |s: &Snapshot| context(Kind::Memory, "Зарезервировано аппаратно", "2.4 ГБ", s);
        let text = explain(&s);
        assert!(
            text.contains("integrated")
                && text.contains("2,0 ГиБ")
                && text.contains("не раскрывает")
        );
        assert!(!text.contains("discrete") && !text.contains("при загрузке"));
        s.paging.gpus[1].dedicated_system = Some(512 << 20);
        assert!(explain(&s).contains("512,0 МиБ системной ОЗУ при загрузке"));
        s.paging.gpus.clear();
        assert!(explain(&s).contains("не сообщила"));
    }
    #[test]
    fn dwell_waits_keyboard_pins_the_reading_and_escape_dismisses_it() {
        let ctx = Context::default();
        let s = snapshot();
        let rect = Rect::from_min_size(Pos2::new(20., 20.), Vec2::new(180., 25.));
        let mut help = Help::default();
        let frame = |help: &mut Help, time, events, value: &str| {
            let _ = ctx.run(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(700., 360.))),
                    time: Some(time),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        help.attach(ui, rect, "test", Kind::Memory, "Выделено", value, &s);
                        help.window(ui);
                    });
                },
            );
        };
        let key = |key| Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        frame(&mut help, 0., vec![], "A");
        frame(
            &mut help,
            0.1,
            vec![Event::PointerMoved(rect.center())],
            "A",
        );
        frame(&mut help, 0.6, vec![], "B");
        assert!(help.last_open.is_none());
        frame(&mut help, 1.0, vec![], "B");
        assert!(help.last_open.is_some());
        frame(&mut help, 1.1, vec![key(Key::Tab)], "C");
        frame(&mut help, 1.2, vec![key(Key::Enter)], "C");
        assert_eq!(help.pinned.as_ref().map(|x| x.0.value.as_str()), Some("C"));
        frame(&mut help, 1.3, vec![], "D");
        assert_eq!(help.pinned.as_ref().unwrap().0.value, "C");
        frame(&mut help, 1.4, vec![key(Key::Escape)], "D");
        assert!(help.pinned.is_none());
    }
}
