use super::query::Query;
use crate::measures::{Dimension, Metric};
use eframe::egui::{self, Context, Id};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use tm_windows::i18n::{fmt_tr, tr};

/// Each recipe answers a different diagnostic question; users can inspect and edit the query.
pub(super) const RECIPES: &[(&str, &str, &str)] = &[
    ("ЦП", "Одновременно заняты ЦП и GPU", "cpu>5 gpu>10"),
    (
        "ЦП",
        "Нагрузка вычислений без работы диска",
        "cpu>=10 disk<64KiB/s",
    ),
    (
        "ЦП",
        "Активное приложение в режиме эффективности",
        "type:app state:eco cpu>1",
    ),
    (
        "ЦП",
        "Фоновая задача с высокой загрузкой ЦП",
        "type:background cpu>=5",
    ),
    (
        "ЦП",
        "Преимущественно работа в ядре",
        "kernelpct>=75 cputime>=1s",
    ),
    (
        "ЦП",
        "Длительные пользовательские вычисления",
        "usertime>=5min kernelpct<25",
    ),
    (
        "ЦП",
        "Большой пул почти простаивающих потоков",
        "threads>=64 cpu<1",
    ),
    (
        "ЦП",
        "Много дескрипторов на небольшом числе потоков",
        "handlesperthread>100 threads:1..16",
    ),
    (
        "Память",
        "Большой рабочий набор у простаивающей задачи",
        "ram>=512MiB cpu<1",
    ),
    (
        "Память",
        "Преимущественно нечастные резидентные страницы",
        "ws>=128MiB privatepct<30",
    ),
    (
        "Память",
        "Большой commit при малой резидентной памяти",
        "commit>=1GiB ram<128MiB",
    ),
    (
        "Память",
        "Рабочий набор значительно ниже своего пика",
        "wsgap>=256MiB has:ws",
    ),
    (
        "Память",
        "Выделенная память вернулась с высокого пика",
        "commitgap>=512MiB commit<512MiB",
    ),
    (
        "Память",
        "Высокая резидентная память на поток",
        "ramperthread>=64MiB threads>=2",
    ),
    (
        "Память",
        "Высокое потребление невыгружаемого пула",
        "nonpaged>=1MiB has:paged",
    ),
    (
        "Память",
        "Высокий выгружаемый пул у фоновой задачи",
        "paged>=4MiB type:background",
    ),
    (
        "Память",
        "Много ошибок страниц при малом рабочем наборе",
        "faults>=100000 ws<64MiB",
    ),
    (
        "Память",
        "Значительные нечастные страницы при малой частной ОЗУ",
        "nonprivate>=256MiB ram<64MiB",
    ),
    (
        "Графика",
        "GPU работает при низкой загрузке ЦП",
        "gpu>=20 cpu<5",
    ),
    (
        "Графика",
        "Видеопамять занята без активного вычисления",
        "vram>=256MiB gpu<1",
    ),
    (
        "Графика",
        "Общая память преобладает над выделенной",
        "sharedgpupct>50 gpumem>=128MiB",
    ),
    (
        "Графика",
        "Движок копирования при активной передаче",
        "engine:copy gpu>0",
    ),
    (
        "Графика",
        "Аппаратное кодирование видео",
        "engine:encode gpu>0",
    ),
    (
        "Графика",
        "Аппаратное декодирование видео",
        "engine:decode gpu>0",
    ),
    (
        "Графика",
        "Активный NPU при малой загрузке GPU",
        "npu>0 gpu<5",
    ),
    (
        "Графика",
        "Неполные показания при занятой видеопамяти",
        "state:gpu-partial vram>0",
    ),
    (
        "Графика",
        "Коррекция учёта видеопамяти",
        "state:gpu-corrected has:vram",
    ),
    (
        "Графика",
        "Отклонённый замер памяти активного GPU",
        "state:gpu-rejected gpu>0",
    ),
    (
        "Обмен",
        "Диск занят мелкими физическими операциями",
        "iops>=100 diskrequest<=16KiB",
    ),
    (
        "Обмен",
        "Крупные операции с преобладанием чтения",
        "diskrequest>=128KiB diskwritepct<20",
    ),
    (
        "Обмен",
        "Преимущественно физическая запись",
        "diskwrite>=1MiB/s diskwritepct>=80",
    ),
    (
        "Обмен",
        "Логическое чтение заметно выше физического",
        "ioread>=8MiB/s diskread<1MiB/s",
    ),
    (
        "Обмен",
        "Логическая запись без заметной физической",
        "iowrite>=4MiB/s diskwrite<128KiB/s",
    ),
    (
        "Обмен",
        "Частые мелкие логические операции",
        "ioops>=100 iorequest<4KiB",
    ),
    (
        "Обмен",
        "Фоновый сетевой обмен при подтверждённой трассировке",
        "type:background state:nettrace net>128KiB/s",
    ),
    (
        "Обмен",
        "Сеть и диск активны одновременно",
        "net>1MiB/s disk>1MiB/s",
    ),
    (
        "Обмен",
        "Дисковый трафик из резервного источника ETW",
        "source:etw disk>0",
    ),
    (
        "Обмен",
        "Первый интервал физического диска ещё не измерен",
        "source:waiting missing:disk",
    ),
    (
        "Система",
        "Интерфейс использует много объектов GDI",
        "gdi>=1000 type:app",
    ),
    (
        "Система",
        "Много объектов USER при небольшой нагрузке",
        "userobjects>=500 cpu<5",
    ),
    (
        "Система",
        "Повышенные приложения в интерактивном сеансе",
        "elevated=да type:app -session:0",
    ),
    (
        "Система",
        "32-разрядные приложения с виртуализацией UAC",
        "arch=x86 uac=включена",
    ),
    (
        "Система",
        "Системный сеанс без доступного имени пользователя",
        "session:0 missing:user",
    ),
    (
        "Система",
        "Доступные счётчики у процесса только для чтения",
        "state:readonly has:ram",
    ),
    (
        "Система",
        "Известный образ без сведений об издателе",
        "has:path missing:publisher",
    ),
    (
        "Система",
        "Неподтверждённый экземпляр с измеренной памятью",
        "missing:identity has:ram",
    ),
];

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub(super) struct Saved {
    pub name: String,
    pub query: String,
}
#[derive(Default)]
pub(super) struct Library {
    pub open: bool,
    page: usize,
    pub saved: Arc<Vec<Saved>>,
    search: String,
    name: String,
    group: Option<&'static str>,
    focus: bool,
    return_to: Option<Id>,
}
impl Library {
    pub fn load(&mut self, stored: &[Saved]) {
        let mut saved = Vec::new();
        for s in stored.iter().take(32) {
            if valid(&s.name, &s.query)
                && !saved.iter().any(|p: &Saved| same_name(&p.name, &s.name))
            {
                saved.push(s.clone());
            }
        }
        self.saved = Arc::new(saved);
    }
    pub fn begin(&mut self, ctx: &Context) {
        self.return_to = ctx.memory(|m| m.focused());
        self.focus = true;
        self.open = true;
        self.search.clear();
        self.name.clear();
    }
    fn save(&mut self, query: &str) -> bool {
        let name = self.name.trim();
        let q = query.trim();
        if !valid(name, q) {
            return false;
        }
        let entries = Arc::make_mut(&mut self.saved);
        if let Some(v) = entries.iter_mut().find(|s| same_name(&s.name, name)) {
            v.query = q.into();
        } else if entries.len() < 32 {
            entries.push(Saved {
                name: name.into(),
                query: q.into(),
            });
        } else {
            return false;
        }
        self.name.clear();
        true
    }
    fn save_controls(&mut self, ui: &mut egui::Ui, current: &str) {
        ui.label(if current.trim().is_empty() {
            "Введите запрос на странице процессов, чтобы сохранить его."
        } else {
            current
        });
        ui.horizontal_wrapped(|ui| {
            tm_fluent::search_field(
                ui,
                Id::new("tm-query-name"),
                &mut self.name,
                "Название запроса",
                |ui, f| ui.add(f.char_limit(64).hint_text("Название запроса")),
            );
            let exists = self
                .saved
                .iter()
                .any(|s| same_name(&s.name, self.name.trim()));
            let enabled = valid(self.name.trim(), current) && (exists || self.saved.len() < 32);
            if ui
                .add_enabled(
                    enabled,
                    egui::Button::new(if exists {
                        "Обновить запрос"
                    } else {
                        "Сохранить запрос"
                    }),
                )
                .clicked()
            {
                self.save(current);
            }
        });
    }
    fn choices(&mut self, ui: &mut egui::Ui, q: &str, apply: &mut Option<String>) -> usize {
        let mut count = 0;
        match self.page {
            0 => {
                for &(group, label, expr) in RECIPES {
                    if self.group.is_some_and(|g| g != group)
                        || (!q.is_empty()
                            && !label.to_lowercase().contains(q)
                            && !expr.to_lowercase().contains(q))
                    {
                        continue;
                    }
                    count += 1;
                    if ui
                        .selectable_label(false, label)
                        .on_hover_text(expr)
                        .clicked()
                    {
                        *apply = Some(expr.into());
                    }
                    ui.small(expr);
                }
            }
            1 => {
                let mut remove = None;
                for (i, s) in self.saved.iter().enumerate() {
                    if !q.is_empty()
                        && !s.name.to_lowercase().contains(q)
                        && !s.query.to_lowercase().contains(q)
                    {
                        continue;
                    }
                    count += 1;
                    ui.push_id(i, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            if ui.button(&s.name).on_hover_text(&s.query).clicked() {
                                *apply = Some(s.query.clone());
                            }
                            if ui
                                .small_button("Удалить")
                                .on_hover_text(fmt_tr("Удалить запрос «{0}»", &[s.name.clone()]))
                                .clicked()
                            {
                                remove = Some(i);
                            }
                        })
                    });
                    ui.small(&s.query);
                }
                if let Some(i) = remove {
                    Arc::make_mut(&mut self.saved).remove(i);
                }
            }
            _ => {
                ui.label(tr("Числа: >, <, >=, <=, =, !=. Диапазон с обеими границами: threads:4..32. Альтернативы разделяйте |, фразы заключайте в кавычки."));
                ui.label(tr("Без суффикса: память — МиБ, поток — МиБ/с, время — секунды, размер операции — байты. Примеры: ram>=1GiB, diskread>2МБ/с, cputime>5min."));
                ui.label("Для текста: часть (:), точное значение (=), начало (^=) и окончание ($=). adapter: ищет модель ускорителя.");
                for &m in Metric::ALL {
                    if q.is_empty() || m.key().contains(q) || m.title().to_lowercase().contains(q) {
                        count += 1;
                        ui.label(format!(
                            "{} — {} ({})",
                            m.key(),
                            m.title(),
                            m.scale().unit()
                        ));
                    }
                }
                for &d in Dimension::ALL {
                    if q.is_empty() || d.key().contains(q) || d.title().to_lowercase().contains(q) {
                        count += 1;
                        ui.label(format!("{} — {}", d.key(), d.title()));
                    }
                }
                ui.weak(tr("has:поле — значение известно, missing:поле — значения нет. has:identity — известно время запуска; state:gpu-partial — частичный замер GPU."));
            }
        }
        count
    }
    pub fn show(&mut self, ctx: &Context, current: &str) -> Option<String> {
        if !self.open {
            return None;
        }
        let mut apply = None;
        let mut closed = false;
        let modal = egui::Modal::new(Id::new("tm-search-library")).show(ctx, |ui| {
            ui.set_width((ctx.screen_rect().width() - 54.).clamp(180., 640.));
            ui.horizontal_wrapped(|ui| {
                ui.heading(tr("Библиотека запросов"));
                closed = ui.button("Закрыть").clicked();
            });
            ui.horizontal_wrapped(|ui| {
                for (i, name) in ["Сценарии", "Мои запросы", "Поля и единицы"]
                    .into_iter()
                    .enumerate()
                {
                    tm_fluent::tab(ui, &mut self.page, i, name);
                }
            });
            let edit = tm_fluent::search_field(
                ui,
                Id::new("tm-library-search"),
                &mut self.search,
                "Найти в библиотеке",
                |ui, f| {
                    ui.add(
                        f.hint_text("Найти в библиотеке")
                            .desired_width(f32::INFINITY),
                    )
                },
            );
            if self.focus {
                edit.request_focus();
                self.focus = false;
            }
            if self.page == 0 {
                ui.horizontal_wrapped(|ui| {
                    ui.selectable_value(&mut self.group, None, tr("Все"));
                    for g in ["ЦП", "Память", "Графика", "Обмен", "Система"]
                    {
                        ui.selectable_value(&mut self.group, Some(g), g);
                    }
                });
            }
            if self.page == 1 {
                self.save_controls(ui, current);
            }
            ui.separator();
            let q = self.search.trim().to_lowercase();
            egui::ScrollArea::vertical()
                .id_salt(("tm-query-library-list", self.page))
                .max_height((ctx.screen_rect().height() - 245.).clamp(55., 480.))
                .show(ui, |ui| {
                    let count = self.choices(ui, &q, &mut apply);
                    if count == 0 {
                        ui.weak(tr("Ничего не найдено"));
                    } else {
                        ui.small(fmt_tr("Найдено: {0}", &[count.to_string()]));
                    }
                });
        });
        if closed || modal.should_close() || apply.is_some() {
            self.open = false;
            if let Some(id) = self.return_to.take() {
                ctx.memory_mut(|m| m.request_focus(id));
            }
        }
        apply
    }
}
fn same_name(a: &str, b: &str) -> bool {
    a.trim().to_lowercase() == b.trim().to_lowercase()
}
fn valid(name: &str, q: &str) -> bool {
    !name.trim().is_empty()
        && name.chars().count() <= 64
        && !q.trim().is_empty()
        && q.len() <= 2048
        && Query::new(q).invalid_field().is_none()
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn saved_queries_update_in_place_roundtrip_and_leave_room_for_valid_user_input() {
        let mut lib = Library {
            name: " Графика ".into(),
            ..Default::default()
        };
        assert!(lib.save("gpu>5"));
        lib.name = "графика".into();
        assert!(lib.save("gpu>15 vram>=32MiB"));
        assert_eq!(lib.saved.len(), 1);
        let fixed = lib.saved.clone();
        lib.name = "Bad".into();
        assert!(!lib.save("ram>oops"));
        assert_eq!(&*fixed, &*lib.saved);
        let saved: Vec<Saved> =
            serde_json::from_str(&serde_json::to_string(&lib.saved).unwrap()).unwrap();
        let mut other = Library::default();
        other.load(&saved);
        assert_eq!(other.saved[0].query, "gpu>15 vram>=32MiB");
        let mut labels = std::collections::HashSet::new();
        let mut exprs = std::collections::HashSet::new();
        for &(_, name, q) in RECIPES {
            assert!(labels.insert(name) && exprs.insert(q));
            assert_eq!(Query::new(q).invalid_field(), None, "{name}: {q}");
        }
    }
}
