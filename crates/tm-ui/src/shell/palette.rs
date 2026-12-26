use super::{Page, Shell};
use eframe::egui::{self, Context, Id, Key, Modifiers, RichText};
use tm_core::ProcessKey;
use tm_windows::details::Record;
use tm_windows::i18n::{fmt_tr, tr};
use tm_windows::performance::{Kind, Resource};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Destination {
    Overview,
    Sensors,
    Modules,
    Paging,
    Diagnosis,
    Smart,
    Profile,
    MemoryTest,
    ScalingTest,
    HashTest,
    GraphicsTest,
    Stress,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Command {
    Page(Page),
    Device(String, Destination),
    Process(ProcessKey),
    Refresh,
    Pause,
    Run,
    Help,
}
#[derive(Clone)]
struct Item {
    command: Command,
    label: String,
    group: &'static str,
    search: String,
    hint: &'static str,
}
impl Item {
    fn new(
        command: Command,
        label: impl Into<String>,
        group: &'static str,
        aliases: &str,
        hint: &'static str,
    ) -> Self {
        let label = label.into();
        Self {
            command,
            search: normalize(&format!("{label} {group} {aliases}")),
            label,
            group,
            hint,
        }
    }
}
fn normalize(text: &str) -> String {
    text.to_lowercase().replace('ё', "е")
}
#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Scope {
    #[default]
    All,
    Commands,
    Devices,
    Processes,
}
impl Scope {
    const ALL: [Self; 4] = [Self::All, Self::Commands, Self::Devices, Self::Processes];
    fn title(self) -> &'static str {
        match self {
            Self::All => "Все",
            Self::Commands => "Команды",
            Self::Devices => "Устройства",
            Self::Processes => "Процессы",
        }
    }
}
fn results(items: &[Item], query: &str, scope: Scope) -> Vec<usize> {
    let q = normalize(query.trim());
    let terms: Vec<_> = q.split_whitespace().collect();
    let mut out: Vec<_> = items
        .iter()
        .enumerate()
        .filter(|(_, item)| {
            let area=match item.command{Command::Device(..)=>Scope::Devices,Command::Process(_)=>Scope::Processes,_=>Scope::Commands};
            if scope!=Scope::All && scope!=area || scope==Scope::All && q.is_empty() && area==Scope::Processes{return false;}
            terms.iter().all(|&w|{
                if let Some(pid)=w.strip_prefix("pid:"){return matches!(item.command,Command::Process(key) if pid.parse::<u32>().ok()==Some(key.pid));}
                if let Command::Process(key)=item.command && w.bytes().all(|c|c.is_ascii_digit()){return w.parse::<u32>().ok()==Some(key.pid);}
                item.search.contains(w)
            })
        })
        .map(|(i, _)| i)
        .collect();
    if !q.is_empty() {
        out.sort_by_cached_key(|&i| {
            let label = normalize(&items[i].label);
            if matches!(items[i].command,Command::Process(k) if q.parse::<u32>().ok()==Some(k.pid))
                || label == q
            {
                0
            } else if label.starts_with(&q) {
                1
            } else if label.contains(&q) {
                2
            } else {
                3
            }
        });
    }
    out
}
struct Session {
    query: String,
    items: Vec<Item>,
    cursor: usize,
    focus: bool,
    return_to: Option<Id>,
    scope: Scope,
    found: Vec<usize>,
    omitted: usize,
}
#[derive(Default)]
pub(super) struct Commands {
    devices: Vec<Item>,
    inventory: Vec<(String, String, String, Kind)>,
    session: Option<Session>,
    recent: Vec<Command>,
}
impl Shell {
    pub fn set_devices(&mut self, rs: &[Resource]) {
        // The hardware list changes independently of the open palette. Each interaction
        // uses a frozen list of keys, never an index into the next sample.
        if self.palette.inventory.len() == rs.len()
            && self
                .palette
                .inventory
                .iter()
                .zip(rs)
                .all(|((key, title, model, kind), r)| {
                    *key == r.key && *title == r.title && *model == r.model && *kind == r.kind
                })
        {
            return;
        }
        self.palette.inventory = rs
            .iter()
            .map(|r| (r.key.clone(), r.title.clone(), r.model.clone(), r.kind))
            .collect();
        self.palette.devices.clear();
        for r in rs {
            let label = if r.model.is_empty() || r.model == r.title {
                r.title.clone()
            } else {
                format!("{} · {}", r.title, r.model)
            };
            let mut add = |d, title: String, aliases| {
                self.palette.devices.push(Item::new(
                    Command::Device(r.key.clone(), d),
                    title,
                    "Оборудование",
                    aliases,
                    "",
                ))
            };
            if matches!(r.kind, Kind::Cpu | Kind::Gpu) {
                add(
                    Destination::Profile,
                    fmt_tr("Характеристики: {0}", &[label.to_string()]),
                    if r.kind == Kind::Cpu {
                        "cpu-z cpuz cpuid кэш плата bios процессор инструкции"
                    } else {
                        "gpu-z gpuz vram vbios pcie видеокарта шина"
                    },
                );
            }
            match r.kind {
                Kind::Cpu => {
                    add(
                        Destination::Sensors,
                        fmt_tr("Датчики: {0}", &[label.to_string()]),
                        "cpu температура питание процессор цп",
                    );
                    add(
                        Destination::Stress,
                        "Стресс-тесты ПК".into(),
                        "нагрузка benchmark cpu gpu ram диск стабильность производительность",
                    );
                }
                Kind::Gpu => {
                    add(
                        Destination::Sensors,
                        fmt_tr("Датчики: {0}", &[label.to_string()]),
                        "gpu видеокарта температура hotspot напряжение vcore вентилятор",
                    );
                    add(
                        Destination::GraphicsTest,
                        fmt_tr("3D-тест: {0}", &[label.to_string()]),
                        "3d графика производительность fps gpu cpu цп видеопамять бенчмарк",
                    );
                }
                Kind::Memory => {
                    add(
                        Destination::Diagnosis,
                        "Диагностика памяти".into(),
                        "подкачка всплеск журнал рост нехватка эпизод тормозит",
                    );
                    add(
                        Destination::MemoryTest,
                        "Проверить скорость памяти".into(),
                        "тест памяти озу ram задержка бенчмарк пропускная способность",
                    );
                    add(
                        Destination::ScalingTest,
                        "Масштабирование памяти по потокам".into(),
                        "тест ram потоки пропускная способность задержка",
                    );
                    add(
                        Destination::HashTest,
                        "Тест ЦП: SHA-256".into(),
                        "тест процессора производительность хеширование cpu sha256",
                    );
                    add(
                        Destination::Modules,
                        "Модули и слоты памяти".into(),
                        "озу ram dimm spd ddr память планки пустые",
                    );
                    add(
                        Destination::Paging,
                        "Файл подкачки".into(),
                        "озу ram память paging pagefile",
                    );
                }
                Kind::Disk => add(
                    Destination::Smart,
                    format!("SMART: {label}"),
                    "накопитель диск ssd hdd состояние здоровье",
                ),
                _ => (),
            }
            add(
                Destination::Overview,
                label,
                "обзор показатели графики устройство",
            );
        }
    }
}
impl Commands {
    pub fn is_open(&self) -> bool {
        self.session.is_some()
    }
    pub fn device_key(&self, kind: Kind) -> Option<&str> {
        self.inventory
            .iter()
            .find(|(_, _, _, k)| *k == kind)
            .map(|(key, _, _, _)| key.as_str())
    }
    pub fn open(&mut self, ctx: &Context, records: &[Record]) {
        if self.is_open() {
            return;
        }
        let mut items: Vec<_> = Page::ALL
            .into_iter()
            .map(|p| {
                Item::new(
                    Command::Page(p),
                    p.title(),
                    "Разделы",
                    [
                        "программы процессы tasks processes",
                        "железо оборудование performance графики",
                        "история history",
                        "запуск startup",
                        "сеансы users",
                        "подробности details pid",
                        "services службы",
                        "настройки оформление settings",
                        "сравнить снимки сравнение изменения память before after snapshots",
                    ][p as usize],
                    [
                        "Alt+1", "Alt+2", "Alt+3", "Alt+4", "Alt+5", "Alt+6", "Alt+7", "Ctrl+,",
                        "Alt+9",
                    ][p as usize],
                )
            })
            .collect();
        items.extend([
            Item::new(
                Command::Run,
                "Запустить новую задачу",
                "Действия",
                "программа открыть run",
                "Alt+N",
            ),
            Item::new(
                Command::Refresh,
                "Обновить сейчас",
                "Действия",
                "снимок обновление refresh",
                "F5",
            ),
            Item::new(
                Command::Pause,
                "Автообновление",
                "Действия",
                "пауза приостановить возобновить продолжить pause resume",
                "",
            ),
            Item::new(
                Command::Help,
                "Справка по клавиатуре",
                "Действия",
                "помощь сочетания горячие клавиши shortcuts",
                "F1",
            ),
        ]);
        items.extend(self.devices.iter().cloned());
        let mut processes: Vec<_> = records
            .iter()
            .filter(|r| r.key.pid != 0 && r.key.created_at.is_some())
            .collect();
        let omitted = records
            .iter()
            .filter(|r| r.key.pid != 0 && r.key.created_at.is_none())
            .count();
        processes.sort_by_cached_key(|r| (r.name.to_lowercase(), r.key.pid));
        for r in processes {
            let name = if r.display_name.is_empty() || r.display_name.eq_ignore_ascii_case(&r.name)
            {
                r.name.clone()
            } else {
                format!("{} ({})", r.display_name, r.name)
            };
            items.push(Item::new(
                Command::Process(r.key),
                format!("{name} · PID {}", r.key.pid),
                "Процессы",
                "",
                "",
            ));
        }
        items.sort_by_key(|i| {
            self.recent
                .iter()
                .position(|c| c == &i.command)
                .unwrap_or(usize::MAX)
        });
        self.session = Some(Session {
            scope: Scope::All,
            found: results(&items, "", Scope::All),
            omitted,
            query: String::new(),
            cursor: 0,
            focus: true,
            return_to: ctx.memory(|m| m.focused()),
            items,
        });
        ctx.memory_mut(|m| m.request_focus(Id::new("tm-command-query")));
    }
    pub fn show(&mut self, ctx: &Context, paused: bool) -> Option<Command> {
        let s = self.session.as_mut()?;
        let mut choice = None;
        let mut dismiss = false;
        let input = Id::new("tm-command-query");
        let modal = egui::Modal::new(Id::new("tm-command-palette")).show(ctx, |ui| {
            ui.set_width((ctx.screen_rect().width() - 40.).clamp(1., 570.));
            let top = ui.next_widget_position().y;
            ui.horizontal(|ui| {
                ui.heading(tr("Команды"));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.small_button("Закрыть").clicked() {
                        dismiss = true;
                    }
                });
            });
            let keys = s.focus || ui.memory(|m| m.has_focus(input));
            let (up, down, enter, pg_up, pg_down) = if keys {
                ctx.input_mut(|i| {
                    (
                        i.consume_key(Modifiers::NONE, Key::ArrowUp),
                        i.consume_key(Modifiers::NONE, Key::ArrowDown),
                        i.consume_key(Modifiers::NONE, Key::Enter),
                        i.consume_key(Modifiers::NONE, Key::PageUp),
                        i.consume_key(Modifiers::NONE, Key::PageDown),
                    )
                })
            } else {
                (false, false, false, false, false)
            };
            let edit = tm_fluent::search_field(
                ui,
                input,
                &mut s.query,
                "Поиск в палитре команд",
                |ui, field| {
                    ui.add(
                        field
                            .hint_text("Команда, устройство, имя процесса или pid:123")
                            .desired_width(f32::INFINITY),
                    )
                },
            );
            if s.focus {
                edit.request_focus();
                s.focus = false;
            }
            let old_scope = s.scope;
            ui.horizontal_wrapped(|ui| {
                for scope in Scope::ALL {
                    if tm_fluent::tab(ui, &mut s.scope, scope, scope.title()).clicked() {
                        edit.request_focus();
                    }
                }
            });
            let changed = edit.changed() || s.scope != old_scope;
            if changed {
                s.cursor = 0;
                s.found = results(&s.items, &s.query, s.scope);
            }
            let found = &s.found;
            let list_height =
                (ctx.screen_rect().height() - (ui.next_widget_position().y - top) - 69.)
                    .clamp(32., 360.);
            let step = (list_height / 36.).floor().max(1.) as usize;
            if !found.is_empty() {
                let last = found.len() - 1;
                s.cursor = if up {
                    s.cursor.saturating_sub(1)
                } else if down {
                    s.cursor.saturating_add(1)
                } else if pg_up {
                    s.cursor.saturating_sub(step)
                } else if pg_down {
                    s.cursor.saturating_add(step)
                } else {
                    s.cursor
                }
                .min(last);
                if enter {
                    choice = Some(s.items[found[s.cursor]].command.clone());
                }
            }
            ui.separator();
            let mut clear = false;
            if found.is_empty() {
                ui.label(if s.scope == Scope::Processes && s.query.is_empty() {
                    "В снимке нет процессов с известным временем запуска."
                } else {
                    "Совпадений нет."
                });
                if !s.query.is_empty() && ui.button(tr("Очистить запрос")).clicked() {
                    clear = true;
                }
            }
            let mut scroll = egui::ScrollArea::vertical()
                .id_salt("command-results")
                .animated(false)
                .max_height(list_height)
                .auto_shrink([false, true]);
            if changed {
                scroll = scroll.vertical_scroll_offset(0.);
            }
            scroll.show_rows(ui, 34., found.len(), |ui, range| {
                if (up || down || pg_up || pg_down) && !found.is_empty() {
                    tm_fluent::reveal_row(ui, range.start, s.cursor, 34.);
                }
                let p = tm_fluent::Palette::get(ui.ctx());
                for n in range {
                    let idx = found[n];
                    let item = &s.items[idx];
                    let label = if item.command == Command::Pause {
                        if paused {
                            "Возобновить автообновление"
                        } else {
                            "Приостановить автообновление"
                        }
                    } else {
                        &item.label
                    };
                    let rect = ui.allocate_space(egui::vec2(ui.available_width(), 34.)).1;
                    let resp = ui.interact(
                        rect,
                        ui.make_persistent_id(("result", idx)),
                        egui::Sense::click(),
                    );
                    let color = if n == s.cursor {
                        p.on_selected
                    } else if resp.hovered() {
                        p.on_control
                    } else {
                        p.ink
                    };
                    resp.widget_info(|| {
                        egui::WidgetInfo::selected(
                            egui::WidgetType::SelectableLabel,
                            true,
                            n == s.cursor,
                            label,
                        )
                    });
                    if n == s.cursor || resp.hovered() {
                        ui.painter().rect_filled(
                            rect,
                            4,
                            if n == s.cursor { p.selected } else { p.hover },
                        );
                    }
                    if resp.has_focus() {
                        ui.painter().rect_stroke(
                            rect.shrink(1.),
                            4,
                            egui::Stroke::new(1.5_f32, color),
                            egui::StrokeKind::Inside,
                        );
                    }
                    let hint = if item.hint.is_empty() {
                        item.group
                    } else {
                        item.hint
                    };
                    let meta = ui.painter().layout_no_wrap(
                        hint.into(),
                        egui::TextStyle::Small.resolve(ui.style()),
                        if p.contrast { color } else { p.muted },
                    );
                    let reserve = if rect.width() > 265. {
                        let w = meta.size().x;
                        ui.painter().galley(
                            egui::pos2(rect.right() - 8. - w, rect.center().y - meta.size().y / 2.),
                            meta,
                            color,
                        );
                        w + 18.
                    } else {
                        6.
                    };
                    super::fitted_text(
                        ui,
                        label,
                        egui::TextStyle::Body.resolve(ui.style()),
                        color,
                        egui::Rect::from_min_max(
                            rect.min + egui::vec2(9., 0.),
                            rect.max - egui::vec2(reserve, 0.),
                        ),
                        egui::Align2::LEFT_CENTER,
                    );
                    if resp.clicked() {
                        choice = Some(item.command.clone());
                    }
                    resp.on_hover_text(label);
                }
            });
            ui.separator();
            ui.horizontal_wrapped(|ui| {
                tm_fluent::keycap(ui, "↑ ↓");
                ui.small("выбор");
                tm_fluent::keycap(ui, "Enter");
                ui.small("открыть");
                ui.label(
                    RichText::new(fmt_tr("Найдено: {0}", &[found.len().to_string()]))
                        .small()
                        .weak(),
                );
            });
            if s.scope == Scope::Processes && s.omitted > 0 {
                ui.small(fmt_tr(
                    "Без времени запуска не показано: {0}",
                    &[s.omitted.to_string()],
                ));
            }
            if clear {
                s.query.clear();
                s.found = results(&s.items, "", s.scope);
                s.cursor = 0;
                edit.request_focus();
            }
        });
        let cancelled = dismiss || modal.should_close();
        if cancelled {
            choice = None;
        }
        if cancelled || choice.is_some() {
            let s = self.session.take().unwrap();
            ctx.memory_mut(|m| {
                m.surrender_focus(input);
                if choice.is_none()
                    && let Some(id) = s.return_to
                {
                    m.request_focus(id);
                }
            });
            if let Some(c) = &choice {
                self.recent.retain(|old| old != c);
                self.recent.insert(0, c.clone());
                self.recent.truncate(6);
            }
        }
        choice
    }
}
