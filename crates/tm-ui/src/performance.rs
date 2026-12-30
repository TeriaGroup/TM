mod bench;
mod chart;
mod dashboard;
mod devices;
pub(crate) mod diagnosis;
mod disk_temperature;
mod graphics_test;
mod help;
mod hotspot;
#[cfg(test)]
mod interactions;
mod lab;
mod modules;
mod paging;
mod profile;
mod recorder;
#[cfg(test)]
mod regression;
mod sample_plot;
mod stress;
mod workspace;

pub use workspace::PerformanceWorkspace;

use chart::Chart;
use eframe::egui::{self, Align, Color32, Layout, Rect, RichText, Sense, Ui, Vec2};
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    time::Instant,
};
use tm_windows::i18n::{fmt_tr, tr};
use tm_windows::performance::{Kind, Resource, Series, Snapshot, Unit};

type History = VecDeque<(Instant, Option<f64>)>;
type Histories = BTreeMap<String, BTreeMap<String, History>>;
pub const DEFAULT_DEVICE_WIDTH: f32 = 268.0;

fn cpu_package_temp(cpu: &Resource) -> Option<f64> {
    cpu.diagnostics
        .sensors
        .iter()
        .filter(|m| {
            m.series.unit == Unit::Celsius
                && m.series.key.starts_with("cpu-")
                && (m.series.key.ends_with("-temp") || m.series.key.ends_with("-tdie"))
        })
        .filter_map(|m| m.series.value.filter(|v| v.is_finite()))
        .reduce(f64::max)
}

#[derive(Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct GraphPreferences {
    seconds: u32,
    grid: bool,
    mini_graphs: bool,
    summary: bool,
}
impl Default for GraphPreferences {
    fn default() -> Self {
        Self {
            seconds: 60,
            grid: true,
            mini_graphs: true,
            summary: false,
        }
    }
}

#[derive(Clone, Copy)]
struct Theme {
    base: Color32,
    fill: Color32,
    grid: Color32,
    border: Color32,
    line: Color32,
    secondary: Color32,
}
impl Theme {
    fn for_ui(kind: Kind, ui: &Ui) -> Self {
        let p = tm_fluent::Palette::get(ui.ctx());
        if p.contrast {
            Self {
                base: p.surface,
                fill: Color32::TRANSPARENT,
                line: p.ink,
                secondary: p.ink,
                grid: p.border,
                border: p.border,
            }
        } else {
            Self::for_resource(kind, ui.visuals().dark_mode)
        }
    }
    fn for_resource(kind: Kind, dark: bool) -> Self {
        let (r, g, b) = match kind {
            Kind::Cpu => (46, 139, 196),
            Kind::Memory => (138, 94, 190),
            Kind::Disk => (90, 154, 54),
            Kind::Network => (185, 104, 46),
            Kind::Gpu => (142, 102, 196),
            Kind::Npu => (54, 153, 142),
            Kind::Battery => (42, 139, 99),
        };
        let hue = Color32::from_rgb(r, g, b);
        let base = if dark {
            Color32::from_gray(33)
        } else {
            Color32::WHITE
        };
        let mix = |a: Color32, b: Color32, t: f32| {
            Color32::from_rgb(
                egui::lerp(a.r() as f32..=b.r() as f32, t) as u8,
                egui::lerp(a.g() as f32..=b.g() as f32, t) as u8,
                egui::lerp(a.b() as f32..=b.b() as f32, t) as u8,
            )
        };
        let line = if dark {
            mix(hue, Color32::WHITE, 0.3)
        } else {
            hue
        };
        Self {
            base,
            fill: mix(base, hue, 0.21),
            grid: mix(base, hue, 0.28),
            border: mix(base, hue, 0.7),
            line,
            secondary: mix(
                line,
                if dark { Color32::WHITE } else { Color32::BLACK },
                0.33,
            ),
        }
    }
}
pub struct Performance {
    pub(crate) recorder: diagnosis::Shared,
    diagnosis: diagnosis::View,
    pub(crate) episode_hotkey: bool,
    lab: lab::Views,
    bench: bench::Bench,
    graphics_test: graphics_test::Tool,
    stress: stress::Tool,
    modules: modules::Modules,
    help: help::Help,
    paging: paging::View,
    devices: devices::Pane,
    latest: Option<Snapshot>,
    frozen: Option<(Snapshot, Histories)>,
    history: Histories,
    sensor_sources: BTreeMap<String, BTreeMap<String, &'static str>>,
    selected: String,
    before_filter: Option<String>,
    missing_device: Option<(String, String)>,
    seconds: u32,
    cpu_mode: CpuView,
    kernel: bool,
    grid: bool,
    summary: bool,
    mini_graphs: bool,
    gpu_engines: BTreeMap<String, Vec<String>>,
    launch_error: Option<String>,
    workspace: PerformanceWorkspace,
    activity: workspace::DeviceActivityTracker,
    dashboard: dashboard::DashboardState,
    sensor_recorder: recorder::SensorRecorder,
    show_hidden_devices: bool,
    show_all_basic_details: BTreeSet<String>,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum CpuView {
    Overall,
    Logical,
    Numa,
}
impl Default for Performance {
    fn default() -> Self {
        Self {
            lab: Default::default(),
            recorder: Default::default(),
            diagnosis: Default::default(),
            episode_hotkey: false,
            bench: Default::default(),
            graphics_test: Default::default(),
            stress: Default::default(),
            modules: Default::default(),
            help: Default::default(),
            paging: Default::default(),
            devices: devices::Pane::default(),
            latest: None,
            frozen: None,
            history: BTreeMap::new(),
            sensor_sources: BTreeMap::new(),
            selected: "cpu".into(),
            before_filter: None,
            missing_device: None,
            seconds: 60,
            cpu_mode: CpuView::Overall,
            kernel: false,
            grid: true,
            summary: false,
            mini_graphs: true,
            gpu_engines: BTreeMap::new(),
            launch_error: None,
            workspace: PerformanceWorkspace::default(),
            activity: workspace::DeviceActivityTracker::default(),
            dashboard: dashboard::DashboardState::default(),
            sensor_recorder: recorder::SensorRecorder::default(),
            show_hidden_devices: false,
            show_all_basic_details: BTreeSet::new(),
        }
    }
}

impl Performance {
    pub fn poll_tools(
        &mut self,
        ctx: &egui::Context,
        worker: &crate::worker::Worker,
        paused: bool,
    ) {
        self.bench.poll();
        self.stress.poll();
        self.graphics_test.paused_samples(worker, paused);
        self.graphics_test.poll();
        self.lab.hotspot.poll(ctx, || worker.check_hotspot());
    }
    pub fn preferences(&self) -> GraphPreferences {
        GraphPreferences {
            seconds: self.seconds,
            grid: self.grid,
            mini_graphs: self.mini_graphs,
            summary: self.summary,
        }
    }
    pub fn apply_preferences(&mut self, p: GraphPreferences) {
        self.seconds = if matches!(p.seconds, 30 | 60 | 120) {
            p.seconds
        } else {
            60
        };
        self.grid = p.grid;
        self.mini_graphs = p.mini_graphs;
        self.summary = p.summary;
    }
    pub fn workspace(&self) -> PerformanceWorkspace {
        let mut ws = self.workspace.clone();
        ws.prefer_dashboard = self.selected == workspace::DASHBOARD_KEY;
        ws
    }
    pub fn apply_workspace(&mut self, ws: PerformanceWorkspace) {
        let prefer = ws.prefer_dashboard;
        self.workspace = ws;
        if prefer {
            self.selected = workspace::DASHBOARD_KEY.into();
        }
    }
    pub fn preferred_device_width(&self) -> f32 {
        self.devices.preferred
    }
    pub fn set_preferred_device_width(&mut self, width: f32) {
        self.devices.set_preferred(width);
    }
    pub fn ingest(&mut self, s: Snapshot) {
        self.graphics_test.observe(&s);
        if self.latest.as_ref().is_some_and(|last| last.at > s.at) {
            return;
        }
        self.activity.observe(&s);
        self.paging.observe(&s);
        if self
            .missing_device
            .as_ref()
            .is_some_and(|(key, _)| s.resources.iter().any(|r| &r.key == key))
        {
            self.missing_device = None;
        }
        if self.selected != workspace::DASHBOARD_KEY
            && !s.resources.iter().any(|r| r.key == self.selected)
            && let Some(previous) = self
                .latest
                .as_ref()
                .and_then(|last| last.resources.iter().find(|r| r.key == self.selected))
        {
            let label = if previous.model.is_empty() || previous.model == previous.title {
                previous.title.clone()
            } else {
                format!("{} · {}", previous.title, previous.model)
            };
            self.missing_device = Some((previous.key.clone(), label));
        }
        for r in &s.resources {
            let history = self.history.entry(r.key.clone()).or_default();
            let sources = self.sensor_sources.entry(r.key.clone()).or_default();
            for sensor in &r.diagnostics.sensors {
                let key = &sensor.series.key;
                if sources.get(key) != Some(&sensor.source) {
                    history.remove(key);
                    sources.insert(key.clone(), sensor.source);
                }
            }
            for series in r
                .series
                .iter()
                .chain(r.diagnostics.sensors.iter().map(|s| &s.series))
            {
                let points = history.entry(series.key.clone()).or_default();
                if points.back().is_some_and(|(at, _)| *at == s.at) {
                    points.pop_back();
                }
                points.push_back((s.at, series.value.filter(|v| v.is_finite())));
            }
            if r.kind == Kind::Disk
                && let Some(temp) = r.diagnostics.disk_temperatures.get(&0)
            {
                let points = history.entry(workspace::DISK_TEMP_KEY.into()).or_default();
                if points.back().is_some_and(|(at, _)| *at == s.at) {
                    points.pop_back();
                }
                points.push_back((s.at, Some(f64::from(temp.celsius))));
            }
            history.retain(|_, points| {
                let present = points.back().is_some_and(|(at, _)| *at == s.at);
                if !present {
                    points.push_back((s.at, None));
                }
                while points
                    .front()
                    .is_some_and(|(time, _)| s.at.saturating_duration_since(*time).as_secs() > 120)
                    || points.len() > 2048
                {
                    points.pop_front();
                }
                present || points.iter().rev().any(|(_, v)| v.is_some())
            });
            sources.retain(|k, _| history.contains_key(k));
        }
        self.history
            .retain(|key, _| s.resources.iter().any(|r| r.key == *key));
        self.sensor_sources
            .retain(|key, _| self.history.contains_key(key));
        self.sensor_recorder.ingest(&s);
        self.latest = Some(s);
    }

    pub fn open_device(&mut self, key: &str, target: crate::shell::Destination) -> bool {
        use crate::shell::Destination as D;
        let Some(r) = self
            .latest
            .as_ref()
            .and_then(|s| s.resources.iter().find(|r| r.key == key))
        else {
            return false;
        };
        match (target, r.kind) {
            (D::Stress, Kind::Cpu) => {
                self.workspace.mode = workspace::ExperienceMode::Expert;
                self.lab.set_tab(Kind::Cpu, lab::Tab::Stress);
            }
            (D::GraphicsTest, Kind::Gpu) => {
                self.workspace.mode = workspace::ExperienceMode::Expert;
                self.lab.set_tab(Kind::Gpu, lab::Tab::GraphicsTest);
            }
            (D::Sensors, Kind::Cpu | Kind::Gpu) | (D::Smart, Kind::Disk) => {
                self.lab.set_tab(r.kind, lab::Tab::Sensors)
            }
            (D::Profile, Kind::Cpu | Kind::Gpu) => {
                self.workspace.mode = workspace::ExperienceMode::Expert;
                self.lab.set_tab(r.kind, lab::Tab::Profile);
            }
            (D::MemoryTest | D::ScalingTest | D::HashTest, Kind::Memory) => {
                self.workspace.mode = workspace::ExperienceMode::Expert;
                self.paging.tab = paging::Tab::Test;
                self.bench.select(match target {
                    D::HashTest => bench::Test::Hash,
                    D::ScalingTest => bench::Test::Scaling,
                    _ => bench::Test::Standard,
                });
            }
            (D::Modules, Kind::Memory) => {
                self.workspace.mode = workspace::ExperienceMode::Expert;
                self.paging.tab = paging::Tab::Modules;
            }
            (D::Paging, Kind::Memory) => self.paging.tab = paging::Tab::Paging,
            (D::Diagnosis, Kind::Memory) => {
                self.paging.tab = paging::Tab::Diagnosis;
            }
            (D::Overview, Kind::Memory) => self.paging.tab = paging::Tab::Overview,
            (D::Overview, k) => self.lab.set_tab(k, lab::Tab::Overview),
            _ => return false,
        }
        self.summary = false;
        self.frozen = None;
        self.before_filter = None;
        self.missing_device = None;
        self.selected = key.into();
        true
    }
    #[cfg(test)]
    pub fn show(&mut self, ui: &mut Ui) {
        self.show_filtered(ui, &mut String::new());
    }
    pub fn show_filtered(&mut self, ui: &mut Ui, query: &mut String) {
        crate::appearance::short_page(ui, "performance-short", 300., |ui| self.page(ui, query));
    }
    fn page(&mut self, ui: &mut Ui, query: &mut String) {
        let Some(live) = &self.latest else {
            tm_fluent::busy(ui, true);
            ui.label("Получение показателей оборудования…");
            return;
        };
        let frozen = self.frozen.is_some();
        let mut freeze = frozen;
        let (s, history) = self
            .frozen
            .as_ref()
            .map(|(s, h)| (s, h))
            .unwrap_or((live, &self.history));
        if !frozen
            && let Some((_, label)) = &self.missing_device
            && tm_fluent::notice(
                ui,
                tm_fluent::Tone::Info,
                "Устройство недоступно",
                &format!("В текущем снимке больше нет «{label}»."),
                |ui| ui.small_button("Закрыть").clicked(),
            )
        {
            self.missing_device = None;
        }
        if s.resources.is_empty() {
            ui.label("Windows не вернула устройств для этого снимка.");
            return;
        }
        if self.stress.active()
            && (self.summary
                || self.lab.selected(Kind::Cpu) != lab::Tab::Stress
                || !s
                    .resources
                    .iter()
                    .any(|r| r.key == self.selected && r.kind == Kind::Cpu))
        {
            ui.horizontal_wrapped(|ui| {
                ui.label("Выполняется стресс-тест ПК.");
                if let Some(cpu) = s.resources.iter().find(|r| r.kind == Kind::Cpu)
                    && ui.button("Перейти к тесту").clicked()
                {
                    self.before_filter = None;
                    query.clear();
                    self.summary = false;
                    self.selected.clone_from(&cpu.key);
                    self.lab.set_tab(Kind::Cpu, lab::Tab::Stress);
                }
                if ui.button("Остановить тест").clicked() {
                    self.stress.cancel();
                }
            });
        }
        if let Some(phase) = self.bench.ongoing()
            && let Some(memory) = s.resources.iter().find(|r| r.kind == Kind::Memory)
            && (self.summary || self.selected != memory.key || self.paging.tab != paging::Tab::Test)
        {
            ui.horizontal_wrapped(|ui| {
                ui.label(format!("Тест производительности · {phase}"));
                if ui.button("Перейти к замеру").clicked() {
                    self.selected.clone_from(&memory.key);
                    self.before_filter = None;
                    query.clear();
                    self.summary = false;
                    self.paging.tab = paging::Tab::Test;
                }
            });
        }
        if let Some(key) = self.graphics_test.active().map(str::to_owned)
            && (self.summary
                || self.selected != key
                || self.lab.selected(Kind::Gpu) != lab::Tab::GraphicsTest
                || !s.resources.iter().any(|r| r.key == key))
        {
            ui.horizontal_wrapped(|ui| {
                ui.label("Выполняется 3D-тест системы.");
                if s.resources.iter().any(|r| r.key == key)
                    && ui.button("Перейти к 3D-тесту").clicked()
                {
                    self.selected = key;
                    self.before_filter = None;
                    query.clear();
                    self.summary = false;
                    self.lab.set_tab(Kind::Gpu, lab::Tab::GraphicsTest);
                }
                if ui.button("Остановить 3D-тест").clicked() {
                    self.graphics_test.cancel();
                }
            });
        }
        let q = query.trim().to_lowercase();
        if q.is_empty() {
            if let Some(original) = self.before_filter.take() {
                self.selected = original;
            }
        } else {
            self.before_filter
                .get_or_insert_with(|| self.selected.clone());
        }
        let visible: Vec<_> = s
            .resources
            .iter()
            .filter(|r| {
                if q.is_empty() {
                    return true;
                }
                let kind = match r.kind {
                    Kind::Cpu => "цп процессор cpu",
                    Kind::Memory => "озу память ram dimm",
                    Kind::Disk => "диск накопитель disk",
                    Kind::Gpu => "видеокарта графика gpu",
                    Kind::Network => "сеть адаптер network",
                    Kind::Npu => "нейропроцессор npu",
                    Kind::Battery => {
                        "батарея аккумулятор питание заряд напряжение мощность battery"
                    }
                };
                let text = format!("{} {} {kind}", r.title, r.model).to_lowercase();
                q.split_whitespace().all(|s| text.contains(s))
            })
            .collect();
        let show_dashboard = q.is_empty()
            || ["сводка", "dashboard", "главная", "датчики", "sensors"]
                .iter()
                .any(|kw| kw.contains(&q));
        if visible.is_empty() && !show_dashboard {
            tm_fluent::notice(
                ui,
                tm_fluent::Tone::Info,
                "Устройства не найдены",
                "Введите название устройства или модель.",
                |ui| {
                    if ui.button("Очистить поиск").clicked() {
                        query.clear();
                    }
                },
            );
            return;
        }
        if self.selected != workspace::DASHBOARD_KEY
            && !visible.iter().any(|r| r.key == self.selected)
        {
            if let Some(target) = visible
                .iter()
                .copied()
                .find(|r| r.kind == Kind::Cpu)
                .or_else(|| visible.first().copied())
            {
                self.selected.clone_from(&target.key);
            } else {
                self.selected = workspace::DASHBOARD_KEY.into();
            }
        } else if self.selected == workspace::DASHBOARD_KEY
            && !q.is_empty()
            && !show_dashboard
            && let Some(target) = visible
                .iter()
                .copied()
                .find(|r| r.kind == Kind::Cpu)
                .or_else(|| visible.first().copied())
        {
            self.selected.clone_from(&target.key);
        }
        let auto_selection = self.selected.clone();
        let pane = self
            .devices
            .separator(ui, ui.available_rect_before_wrap(), self.summary);
        if pane.is_none() {
            let title = if self.selected == workspace::DASHBOARD_KEY {
                tr("Сводка")
            } else {
                s.resources
                    .iter()
                    .find(|r| r.key == self.selected)
                    .map_or("Оборудование", |r| r.title.as_str())
            };
            egui::Frame::new()
                .inner_margin(egui::Margin {
                    left: 10,
                    right: 10,
                    top: 7,
                    bottom: 1,
                })
                .show(ui, |ui| {
                    egui::ComboBox::from_id_salt("perf_device")
                        .width(ui.available_width().min(320.0))
                        .truncate()
                        .selected_text(title)
                        .show_ui(ui, |ui| {
                            if show_dashboard {
                                ui.selectable_value(
                                    &mut self.selected,
                                    workspace::DASHBOARD_KEY.into(),
                                    tr("Сводка"),
                                );
                            }
                            for r in &visible {
                                let label = if r.model.is_empty() || r.title == r.model {
                                    r.title.clone()
                                } else {
                                    format!("{} · {}", r.title, r.model)
                                };
                                ui.selectable_value(&mut self.selected, r.key.clone(), label);
                            }
                        });
                });
        }
        ui.horizontal_top(|ui| {
            if let Some(width) = pane {
                let spacing = ui.spacing().item_spacing.x;
                ui.spacing_mut().item_spacing.x = 0.0;
                let mut sidebar = devices::SidebarConfig {
                    workspace: &mut self.workspace,
                    activity: &self.activity,
                    show_hidden: &mut self.show_hidden_devices,
                    show_dashboard,
                    search_active: !q.is_empty(),
                    recording: self.sensor_recorder.active(),
                    dashboard_summary: workspace::dashboard_summary(s),
                };
                devices::Cards {
                    resources: &visible,
                    history,
                    at: s.at,
                    seconds: self.seconds,
                    mini_graphs: self.mini_graphs,
                }
                .show(ui, width, &mut self.selected, spacing, Some(&mut sidebar));
                ui.add_space(devices::GAP);
                ui.spacing_mut().item_spacing.x = spacing;
            }
            if self.selected == workspace::DASHBOARD_KEY {
                ui.vertical(|ui| {
                    ui.set_width(ui.available_width());
                    let act = dashboard::show(
                        ui,
                        &mut self.dashboard,
                        &mut self.workspace,
                        &mut self.sensor_recorder,
                        s,
                        history,
                        &mut self.seconds,
                        &mut self.grid,
                        &mut self.mini_graphs,
                        &mut self.summary,
                        &mut freeze,
                        &mut self.launch_error,
                    );
                    if let Some(target) = act.navigate_to {
                        self.selected = target;
                    }
                });
                return;
            }
            let Some(r) = s.resources.iter().find(|r| r.key == self.selected) else {
                return;
            };
            if r.kind==Kind::Cpu && let Some(prefix)=match self.cpu_mode{CpuView::Logical=>Some("core-"),CpuView::Numa=>Some("node-"),CpuView::Overall=>None}
            && !r.series.iter().any(|s|s.key.starts_with(prefix)){self.cpu_mode=CpuView::Overall;}
            ui.vertical(|ui| {
                ui.set_width(ui.available_width());
                egui::Frame::new()
                    .inner_margin(egui::Margin {
                        left: 9,
                        right: 14,
                        top: 9,
                        bottom: 6,
                    })
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                         let wide_title = ui.available_width() >= 640.0;
                         ui.horizontal(|ui| {
                             ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                  ui.menu_button(tr("Вид"), |ui| {egui::ScrollArea::vertical().id_salt("performance-views").max_height((ui.ctx().screen_rect().height()-40.).max(50.)).show(ui,|ui|{
                                     ui.checkbox(&mut freeze,tr("Зафиксировать снимок")).on_hover_text(tr("Остановить на текущем снимке графики и значения. Новые замеры продолжат собираться в фоне."));
                                     let tab=self.paging.tab.visible(self.summary, self.workspace.mode);
                                     let graphics=r.kind==Kind::Gpu && !self.summary && self.lab.selected(Kind::Gpu)==lab::Tab::GraphicsTest;
                                     let stress=r.kind==Kind::Cpu && !self.summary && self.lab.selected(Kind::Cpu)==lab::Tab::Stress;
                                     let can_copy=if stress{self.stress.has_report()}else if graphics{self.graphics_test.has_report(&r.key)}else{r.kind!=Kind::Memory||tab!=paging::Tab::Test||self.bench.has_report()};
                                     if ui.add_enabled(can_copy && !(r.kind==Kind::Memory && tab==paging::Tab::Diagnosis),egui::Button::new(tr("Копировать показатели"))).clicked()
                                    {
                                         ui.ctx().copy_text(match (r.kind,tab){
                                             _ if stress=>self.stress.report(),
                                            _ if graphics=>self.graphics_test.report(&r.key).unwrap_or_default(),
                                            (Kind::Memory,paging::Tab::Paging)=>paging::report(s,r),
                                            (Kind::Memory,paging::Tab::Modules)=>self.modules.report(r),
                                             (Kind::Memory,paging::Tab::Test)=>self.bench.report(),
                                             (Kind::Cpu|Kind::Gpu,_) if !self.summary && self.lab.selected(r.kind)==lab::Tab::Profile =>profile::report(r),
                                            _=>copy_resource(r)
                                        });
                                        ui.close();
                                    }
                                    ui.checkbox(&mut self.grid, tr("Сетка графика")).on_hover_text(tr("Показывать координатную сетку на графиках производительности."));
                                    ui.checkbox(&mut self.mini_graphs, tr("Мини-графики устройств")).on_hover_text(tr("Показывать мини-графики устройств в списке слева."));
                                    ui.checkbox(&mut self.summary, tr("Только графики")).on_hover_text(tr("Скрыть карточки устройств и оставить только графики выбранного устройства."));
                                    ui.checkbox(&mut self.workspace.hide_inactive_devices, tr("Скрывать неактивные устройства")).on_hover_text(tr("Сворачивать отключённые сетевые адаптеры, пустые vSwitch и USB-слоты без диска."));
                                    if r.kind == Kind::Cpu {
                                        ui.radio_value(
                                            &mut self.cpu_mode,
                                            CpuView::Overall,
                                            tr("Общая загрузка ЦП"),
                                        ).on_hover_text(tr("Показывать суммарную загрузку всех логических процессоров"));
                                         let has_cores=r.series.iter().any(|s|s.key.starts_with("core-"));
                                         ui.add_enabled_ui(has_cores,|ui|ui.radio_value(
                                             &mut self.cpu_mode,
                                             CpuView::Logical,
                                             tr("Логические процессоры"),
                                         ).on_hover_text(tr("Показывать загрузку по каждому логическому процессору отдельно")));
                                        if r.series.iter().any(|s| s.key.starts_with("node-")) {
                                            ui.radio_value(
                                                &mut self.cpu_mode,
                                                CpuView::Numa,
                                                tr("Узлы NUMA"),
                                            ).on_hover_text(tr("Группировать логические процессоры по узлам NUMA"));
                                        }
                                         ui.add_enabled_ui(self.cpu_mode==CpuView::Overall && r.series.iter().any(|s|s.key=="kernel"),|ui|ui.checkbox(&mut self.kernel, tr("Показывать время ядра")).on_hover_text(tr("Время ядра в общей загрузке ЦП: работа ядра и драйверов.")));
                                    }
                                    ui.separator();
                                    for length in [30, 60, 120] {
                                        ui.radio_value(
                                            &mut self.seconds,
                                            length,
                                            format!("{length} секунд"),
                                        );
                                    }
                                    ui.separator();
                                    if ui.button("Открыть монитор ресурсов").clicked()
                                    {
                                        self.launch_error =
                                            tm_windows::performance::open_resource_monitor()
                                                .err()
                                                .map(|e| e.to_string());
                                         ui.close();
                                     }
                                     });
                                 })
                                .response
                                .on_hover_text("Параметры графиков");
                                dashboard::mode_switch(ui, &mut self.workspace.mode);
                                if wide_title && !r.model.is_empty() {
                                     ui.allocate_ui_with_layout(egui::vec2(ui.available_width()*0.42,24.),Layout::right_to_left(Align::Center),|ui|ui.add(
                                         egui::Label::new(RichText::new(&r.model).size(16.0))
                                             .truncate(),
                                     )
                                     .on_hover_text(&r.model));
                                 }
                                 ui.with_layout(Layout::left_to_right(Align::Center),|ui|ui.add(egui::Label::new(crate::appearance::section(ui,&r.title,26.)).truncate()).on_hover_text(&r.title));
                            });
                        });
                         if !wide_title && !r.model.is_empty() {
                             ui.add(egui::Label::new(RichText::new(&r.model).size(15.0)).truncate()).on_hover_text(&r.model);
                         }
                         if frozen{ui.horizontal_wrapped(|ui|{ui.strong("Снимок зафиксирован");if ui.button("Вернуться к текущим").clicked(){freeze=false;}});}
                        if r.kind==Kind::Gpu && !self.summary {
                            ui.horizontal_wrapped(|ui|{
                                if let Some((k,v))=r.details.iter().find(|(k,_)|matches!(k.as_str(),"Драйвер NVIDIA"|"Драйвер AMD")).or_else(||r.details.iter().find(|(k,_)|k=="Версия драйвера Windows")){
                                    ui.label(crate::appearance::section(ui,&format!("{k}: {v}"),15.));
                                    crate::appearance::copy_button(ui,("driver",&r.key),"Копировать драйвер",||driver_report(r));
                                }else {ui.weak("Версия драйвера недоступна.");}
                            });
                        }
                        if let Some(message) = &self.launch_error {
                            ui.colored_label(ui.visuals().error_fg_color, message);
                        }
                        ui.add_space(8.0);
                          let advanced=if self.summary {lab::Tab::Overview}else if r.kind==Kind::Memory {
                            self.paging.tabs(ui,&s.paging, self.workspace.mode);
                            if !self.summary && self.paging.tab==paging::Tab::Overview {ui.label(RichText::new("Задержите указатель на показателе. Щелчок или Enter закрепит пояснение.").small().weak());}
                             lab::Tab::Overview
                         }else{self.lab.tabs(ui,r.kind, self.workspace.mode)};
                         let view_tab=self.paging.tab.visible(self.summary, self.workspace.mode);
                         ui.spacing_mut().scroll=egui::style::ScrollStyle::solid();
                         egui::ScrollArea::vertical()
                            .scroll_bar_visibility(if r.kind==Kind::Memory && view_tab==paging::Tab::Modules {
                                egui::scroll_area::ScrollBarVisibility::AlwaysVisible
                            } else { egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded })
                            .id_salt(("perf_detail",&r.key,if r.kind==Kind::Memory{view_tab}else{paging::Tab::Overview},advanced))
                            .auto_shrink([false, false])
                            .show_viewport(ui, |ui, viewport| {
                                 if r.kind==Kind::Memory {match view_tab{
                                     paging::Tab::Diagnosis=>{self.diagnosis.show_with_mode(ui,&self.recorder,self.episode_hotkey,self.workspace.mode);return;}
                                     paging::Tab::Paging=>{self.paging.show(ui,s,r,history,self.seconds,self.grid,self.summary,&mut self.help,&mut self.selected,self.workspace.mode);return;}
                                    paging::Tab::Modules=>{self.modules.show(ui,r);return;}
                                     paging::Tab::Test=>{
                                         let busy=self.graphics_test.active().is_some() || self.stress.active();
                                         if busy{ui.weak("Дождитесь окончания другого теста или остановите его.");}
                                         ui.add_enabled_ui(!busy,|ui|self.bench.show(ui,r,frozen));return;
                                     }
                                    paging::Tab::Overview=>()
                                }}
                                 if advanced==lab::Tab::Stress {self.stress.show(ui,live,self.bench.ongoing().is_some() || self.graphics_test.active().is_some());return;}
                                 if advanced==lab::Tab::GraphicsTest {self.graphics_test.show(ui,&r.key,live,self.bench.ongoing().is_some() || self.stress.active());return;}
                                 if advanced==lab::Tab::Profile {profile::show(ui,r);return;}
                                 if advanced==lab::Tab::Sensors {
                                     if r.kind==Kind::Disk{lab::smart(ui,r,&mut self.help,s);}else{self.lab.sensors(ui,r,history,s.at,self.seconds,self.grid,&mut self.workspace,s);}
                                    return
                                }
                                 let theme = Theme::for_ui(r.kind,ui);
                                let span = self.seconds;
                                let chart = |ui: &mut Ui, series: &[&Series], height| {
                                    chart_for(
                                         history,
                                        r,
                                        series,
                                        s.at,
                                        span,
                                        theme,
                                        self.grid,
                                    )
                                    .show(ui, height)
                                };
                                // A vertical ScrollArea has unbounded content height. Allocate graph space from
                                // its visible viewport and reserve the actual device's rows below the charts.
                                let row_height = ui.text_style_height(&egui::TextStyle::Body) + 4.0;
                                let detail_height = if self.summary {
                                    0.0
                                } else {
                                    let temperature_rows = if r.kind == Kind::Disk {
                                        r.diagnostics.disk_temperatures.len() + 2
                                    } else {
                                        0
                                    };
                                    let pinned_count = self
                                        .workspace
                                        .pinned_overview
                                        .get(&r.key)
                                        .map_or(0, Vec::len);
                                    let pinned_height = if pinned_count > 0 {
                                        let cols = if ui.available_width() < 420.0 {
                                            1
                                        } else if ui.available_width() < 760.0 {
                                            2
                                        } else {
                                            3
                                        };
                                        28.0 + pinned_count.div_ceil(cols) as f32 * 98.0
                                    } else if self.workspace.mode
                                        == workspace::ExperienceMode::Expert
                                        && (!r.diagnostics.sensors.is_empty()
                                            || r.diagnostics.disk_temperatures.contains_key(&0))
                                    {
                                        28.0
                                    } else {
                                        0.0
                                    };
                                    let basic_collapsed = self.workspace.mode
                                        == workspace::ExperienceMode::Basic
                                        && !self.show_all_basic_details.contains(&r.key)
                                        && r.details.len() > 7;
                                    let detail_rows = if basic_collapsed {
                                        let count = r
                                            .details
                                            .iter()
                                            .filter(|(k, _)| primary_detail_label(r.kind, k))
                                            .count();
                                        (if count < 4 { 7 } else { count }) + 2
                                    } else {
                                        r.details.len()
                                    };
                                    78.0 + pinned_height
                                        + (detail_rows + temperature_rows) as f32 * row_height
                                };
                                let budget = (viewport.height() - detail_height - 28.0).max(132.0);
                                 let height = (budget - 21.0).max(108.0);
                                 let mut memory_plot = None;
                                 if r.series.is_empty(){ui.weak("Нет счётчиков для графика");}else{match r.kind {
                                    Kind::Cpu
                                        if self.cpu_mode != CpuView::Overall
                                            && r.series.iter().any(|m| {
                                                m.key.starts_with(
                                                    if self.cpu_mode == CpuView::Numa {
                                                        "node-"
                                                    } else {
                                                        "core-"
                                                    },
                                                )
                                            }) =>
                                    {
                                        let columns =
                                            ((ui.available_width() / 135.0) as usize).clamp(1, 6);
                                        let cores: Vec<_> = r
                                            .series
                                            .iter()
                                            .filter(|m| {
                                                m.key.starts_with(
                                                    if self.cpu_mode == CpuView::Numa {
                                                        "node-"
                                                    } else {
                                                        "core-"
                                                    },
                                                )
                                            })
                                            .collect();
                                        let per_core =
                                            (budget / cores.len().div_ceil(columns) as f32 - 24.0)
                                                .max(50.0);
                                        for group in cores.chunks(columns) {
                                            ui.columns(columns, |cols| {
                                                for (col, m) in cols.iter_mut().zip(group) {
                                                    chart(col, &[m], per_core);
                                                }
                                            });
                                        }
                                    }
                                    Kind::Cpu if self.kernel => {
                                        let mut metrics = vec![&r.series[0]];
                                        metrics
                                            .extend(r.series.iter().filter(|m| m.key == "kernel"));
                                        chart(ui, &metrics, height);
                                    }
                                     Kind::Memory => {
                                         // The legend, wrapped properties and font metrics all affect the footer.
                                         // Use its laid-out height instead of guessing how many text rows it needs.
                                         let id = ui.id().with(("memory-overview-footer", self.summary));
                                         let footer = ui.data(|d| d.get_temp::<f32>(id));
                                         let plot = footer.map_or(height - 55., |h| (viewport.height() - h - 1.).floor()).max(96.);
                                         chart(ui, &[&r.series[0]], plot);
                                         memory_plot = Some((id, footer, plot));
                                    }
                                     Kind::Network => {
                                         chart(ui, &r.series.iter().collect::<Vec<_>>(), height)
                                     }
                                     Kind::Battery => {
                                          if !self.summary {
                                              ui.heading("Состояние и ёмкость батареи");
                                              if r.key != "battery-system" {
                                                  ui.weak("Прочерк означает, что драйвер не передал показание. Износ рассчитан по ёмкости при полной зарядке.");
                                              }
                                              device_properties(ui, r, &mut self.help, s, self.workspace.mode, &mut self.show_all_basic_details);
                                              ui.add_space(8.);
                                          }
                                          // Separate axes for battery metrics with different units.
                                         let plots = battery_plots(r, history, self.summary);
                                         let per_plot = (budget / plots.len().max(1) as f32 - 21.).max(68.);
                                         for m in plots {
                                             chart(ui, &[m], per_plot);
                                         }
                                     }
                                    Kind::Disk => {
                                        chart(
                                            ui,
                                            &[&r.series[0]],
                                            ((budget - 44.0) * 0.62).max(72.0),
                                        );
                                         if r.series.len()>1{chart(
                                             ui,
                                             &r.series[1..].iter().collect::<Vec<_>>(),
                                             ((budget - 44.0) * 0.38).max(54.0),
                                         );}
                                    }
                                    Kind::Gpu | Kind::Npu => {
                                        let engines: Vec<_> = r
                                            .series
                                            .iter()
                                            .filter(|m| m.key.starts_with("engine-"))
                                            .collect();
                                        let choices =
                                            self.gpu_engines.entry(r.key.clone()).or_default();
                                        let count = engines.len().min(4);
                                        if count == 0 {
                                            chart(ui, &[&r.series[0]], height * 0.8);
                                        }
                                        let ranked = preferred_engines(&engines);
                                        choices.truncate(count);
                                        for idx in 0..count {
                                            if choices.get(idx).is_some_and(|key| {
                                                key == "busy"
                                                    || engines.iter().any(|m| m.key == *key)
                                            }) {
                                                continue;
                                            }
                                            let next = ranked
                                                .iter()
                                                .find(|m| !choices.contains(&m.key))
                                                .map_or("busy", |m| &m.key)
                                                .to_string();
                                            if idx == choices.len() {
                                                choices.push(next);
                                            } else {
                                                choices[idx] = next;
                                            }
                                        }
                                        let cols = if ui.available_width() >= 470.0 && count > 1 {
                                            2
                                        } else {
                                            1
                                        };
                                        let row_count = choices.len().div_ceil(cols).max(1);
                                        let gpu_budget =
                                            (budget - 38.0 * row_count as f32 - 40.0).max(160.0);
                                        let engine_height =
                                            (gpu_budget * 0.68 / row_count as f32).max(56.0);
                                        let memory_height = (gpu_budget * 0.16).max(42.0);
                                        for (group_idx, group) in
                                            choices.chunks_mut(cols).enumerate()
                                        {
                                            ui.columns(cols, |columns| {
                                                for (i, (column, selected)) in
                                                    columns.iter_mut().zip(group).enumerate()
                                                {
                                                    let current = r
                                                        .series
                                                        .iter()
                                                        .find(|m| m.key == *selected)
                                                        .unwrap_or(&r.series[0]);
                                                     chart::axis_header(column,"100 %",|ui| {
                                                         egui::ComboBox::from_id_salt((
                                                            "perf_engine",
                                                            &r.key,
                                                            group_idx * cols + i,
                                                        ))
                                                         .width(ui.available_width().clamp(1.,240.))
                                                         .truncate()
                                                         .selected_text(&current.label)
                                                        .show_ui(ui, |ui| {
                                                            ui.selectable_value(
                                                                selected,
                                                                "busy".into(),
                                                                "Общая загрузка",
                                                            );
                                                            for engine in &engines {
                                                                ui.selectable_value(
                                                                    selected,
                                                                    engine.key.clone(),
                                                                    &engine.label,
                                                                );
                                                            }
                                                        });
                                                    });
                                                    chart_for(
                                                         history,
                                                        r,
                                                        &[current],
                                                        s.at,
                                                        span,
                                                        theme,
                                                        self.grid,
                                                    )
                                                    .plot(column, engine_height);
                                                }
                                            });
                                        }
                                        for m in r
                                            .series
                                            .iter()
                                            .filter(|m| m.key == "vram" || m.key == "shared")
                                        {
                                            chart(ui, &[m], memory_height);
                                        }
                                    }
                                     _ => chart(ui, &[&r.series[0]], height),
                                 }}
                                 if !r.series.is_empty(){ui.horizontal(|ui| {
                                     ui.label(RichText::new(format!("{span} с назад")).small().weak());
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                         ui.label(RichText::new(if frozen||s.at.elapsed().as_secs()>7{"На момент снимка"}else{"Сейчас"}).small().weak());
                                     });
                                 });}
                                 if memory_plot.is_some() {
                                     composition(ui, &r.composition, theme, &mut self.help, s);
                                 }
                                if !self.summary {
                                    ui.add_space(8.0);
                                    ui.horizontal_wrapped(|ui| {
                                        for m in r.series.iter().filter(|m| {
                                            !m.key.starts_with("core-")
                                                && !m.key.starts_with("node-")
                                                && !m.key.starts_with("engine-")
                                                && !m.key.starts_with("pf-")
                                        }) {
                                            let value=m.unit.format(m.value);
                                            let block=ui.vertical(|ui| {
                                                ui.label(RichText::new(&m.label).small().weak());
                                                ui.label(
                                                    RichText::new(&value)
                                                        .size(21.0),
                                                );
                                            });
                                            self.help.attach(ui,block.response.rect,(&r.key,&m.key),r.kind,&m.label,&value,s);
                                            ui.add_space(12.0);
                                        }
                                    });
                                     ui.add_space(10.0);
                                     if r.kind == Kind::Disk {
                                         disk_temperature::show(ui, r, &mut self.help, s);
                                         ui.add_space(8.);
                                     }
                                      overview_pinned_sensors(ui, r, s, history, self.seconds, self.grid, &mut self.workspace);
                                      if r.kind != Kind::Battery {
                                          device_properties(ui, r, &mut self.help, s, self.workspace.mode, &mut self.show_all_basic_details);
                                      }
                                     if r.kind==Kind::Disk && r.details.iter().any(|(k,v)|k=="Файл подкачки" && v=="Да"){
                                         let target=s.resources.iter().find(|r|r.kind==Kind::Memory);
                                         if ui.add_enabled(target.is_some()&&r.disk_index.is_some(),egui::Button::new("Разобрать подкачку")).on_disabled_hover_text("Не удалось сопоставить накопитель с данными о памяти.").clicked() && let Some(ram)=target{
                                             self.paging.open_disk(r.disk_index);self.selected.clone_from(&ram.key);
                                      }
                                 }
                                 if let Some((id, previous, plot)) = memory_plot {
                                     let footer = ui.min_size().y - plot;
                                     if previous.is_none_or(|h| (h-footer).abs() > 0.5) {
                                         ui.data_mut(|d| d.insert_temp(id, footer));
                                         ui.ctx().request_repaint();
                                     }
                                 }
                                }
                            });
                    });
            });
        });
        self.help.window(ui);
        if auto_selection != self.selected {
            self.missing_device = None;
            if !q.is_empty() {
                if visible.iter().any(|r| r.key == self.selected) {
                    self.before_filter = Some(self.selected.clone());
                } else {
                    query.clear();
                    self.before_filter = None;
                }
            }
        }
        if freeze != frozen {
            self.frozen = freeze.then(|| (live.clone(), self.history.clone()));
        }
    }
}

fn chart_for<'a>(
    history: &'a Histories,
    r: &Resource,
    series: &[&'a Series],
    at: Instant,
    seconds: u32,
    theme: Theme,
    grid: bool,
) -> Chart<'a> {
    Chart {
        series: series
            .iter()
            .map(|m| (*m, history.get(&r.key).and_then(|h| h.get(&m.key))))
            .collect(),
        at,
        span: seconds as f32,
        theme,
        grid,
    }
}
fn battery_plots<'a>(r: &'a Resource, history: &Histories, summary: bool) -> Vec<&'a Series> {
    r.series
        .iter()
        .filter(|metric| {
            if metric.key == "charge" {
                return true;
            }
            if summary {
                return false;
            }
            metric.value.is_some()
                || history
                    .get(&r.key)
                    .and_then(|h| h.get(&metric.key))
                    .is_some_and(|points| points.iter().any(|(_, value)| value.is_some()))
        })
        .collect()
}
fn preferred_engines<'a>(engines: &[&'a Series]) -> Vec<&'a Series> {
    let preferences = ["3d", "copy", "videodecode", "videoencode", "compute"];
    let mut ranked: Vec<_> = engines
        .iter()
        .map(|&engine| {
            let label = engine
                .label
                .split('·')
                .next()
                .unwrap_or("")
                .trim()
                .replace(' ', "")
                .to_ascii_lowercase();
            let rank = preferences
                .iter()
                .position(|p| label == *p || (*p == "compute" && label.starts_with("compute")))
                .unwrap_or(preferences.len());
            let category = preferences
                .get(rank)
                .map_or(label.clone(), |name| name.to_string());
            (rank, category, engine)
        })
        .collect();
    ranked.sort_by_key(|(rank, _, _)| *rank);
    let mut seen = std::collections::HashSet::new();
    let (distinct, repeated): (Vec<_>, Vec<_>) = ranked
        .into_iter()
        .partition(|(_, category, _)| seen.insert(category.clone()));
    distinct
        .into_iter()
        .chain(repeated)
        .map(|(_, _, m)| m)
        .collect()
}

fn copy_resource(r: &Resource) -> String {
    let mut lines = vec![r.title.clone(), r.model.clone()];
    lines.extend(r.series.iter().map(|m| {
        format!(
            "{}\t{}",
            tm_windows::i18n::translate(&m.label),
            m.unit.format(m.value)
        )
    }));
    lines.extend(r.details.iter().map(|(k, v)| {
        format!(
            "{}\t{}",
            tm_windows::i18n::translate(k),
            tm_windows::i18n::translate(v)
        )
    }));
    lines.extend(r.diagnostics.sensors.iter().map(|s| {
        format!(
            "{}\t{}\t{}",
            s.series.label,
            s.series.unit.format(s.series.value),
            s.source
        )
    }));
    if let Some(s) = &r.diagnostics.smart {
        lines.push(lab::smart_report(s, &r.diagnostics.disk_temperatures));
    } else {
        lines.extend(disk_temperature::report(&r.diagnostics.disk_temperatures));
    }
    lines.join("\r\n")
}
fn driver_report(r: &Resource) -> String {
    std::iter::once(r.model.clone())
        .chain(
            r.details
                .iter()
                .filter(|(k, _)| {
                    matches!(
                        k.as_str(),
                        "Драйвер NVIDIA"
                            | "Драйвер AMD"
                            | "Сборка AMD"
                            | "Редакция AMD"
                            | "Поставщик драйвера"
                            | "Версия драйвера Windows"
                            | "Дата драйвера"
                            | "Модель драйвера"
                            | "INF-файл"
                    )
                })
                .map(|(k, v)| format!("{k}: {v}")),
        )
        .collect::<Vec<_>>()
        .join("\r\n")
}

fn primary_detail_label(kind: Kind, key: &str) -> bool {
    match kind {
        Kind::Cpu => matches!(
            key,
            "Частота"
                | "Базовая частота"
                | "Ядер"
                | "Логических процессоров"
                | "Время работы"
                | "Потребление процессора"
                | "Температура"
        ),
        Kind::Memory => matches!(
            key,
            "Скорость"
                | "Используемые гнёзда"
                | "Форм-фактор"
                | "Зарезервировано аппаратно"
                | "Доступно"
                | "Выделено"
        ),
        Kind::Disk => matches!(
            key,
            "Ёмкость"
                | "Тип"
                | "Системный диск"
                | "Среднее время ответа"
                | "Скорость чтения"
                | "Скорость записи"
        ),
        Kind::Network => matches!(
            key,
            "Состояние" | "Имя адаптера" | "Скорость канала" | "Адрес IPv4" | "Тип подключения"
        ),
        Kind::Gpu | Kind::Npu => matches!(
            key,
            "Температура"
                | "Hotspot GPU"
                | "Выделенная память GPU"
                | "Общая память GPU"
                | "Версия драйвера Windows"
                | "Драйвер NVIDIA"
                | "Драйвер AMD"
        ),
        Kind::Battery => matches!(
            key,
            "Состояние"
                | "Предупреждение"
                | "Износ"
                | "Циклы зарядки"
                | "Ёмкость полной зарядки"
                | "Проектная ёмкость"
        ),
    }
}

fn overview_pinned_sensors(
    ui: &mut Ui,
    r: &Resource,
    s: &Snapshot,
    history: &Histories,
    seconds: u32,
    grid: bool,
    workspace: &mut PerformanceWorkspace,
) {
    let expert = workspace.mode == workspace::ExperienceMode::Expert;
    let has_candidates =
        !r.diagnostics.sensors.is_empty() || r.diagnostics.disk_temperatures.contains_key(&0);
    let pinned_keys = workspace
        .pinned_overview
        .get(&r.key)
        .cloned()
        .unwrap_or_default();
    if pinned_keys.is_empty() && !(expert && has_candidates) {
        return;
    }
    ui.horizontal_wrapped(|ui| {
        if !pinned_keys.is_empty() {
            ui.strong(tr("Закреплённые датчики"));
        }
        if expert && has_candidates {
            ui.menu_button(tr("+ Закрепить датчик"), |ui| {
                egui::ScrollArea::vertical()
                    .id_salt(("overview-pin-picker", &r.key))
                    .max_height(260.0)
                    .show(ui, |ui| {
                        for sensor in &r.diagnostics.sensors {
                            let mut pinned = workspace.has_overview_pin(&r.key, &sensor.series.key);
                            let label = format!(
                                "{} · {}",
                                tm_windows::i18n::translate(&sensor.series.label),
                                sensor.series.unit.format(sensor.series.value)
                            );
                            if ui.checkbox(&mut pinned, label).clicked() {
                                workspace.toggle_overview_pin(&r.key, &sensor.series.key);
                            }
                        }
                        if r.kind == Kind::Disk && r.diagnostics.disk_temperatures.contains_key(&0)
                        {
                            let mut pinned =
                                workspace.has_overview_pin(&r.key, workspace::DISK_TEMP_KEY);
                            if ui.checkbox(&mut pinned, tr("Температура диска")).clicked()
                            {
                                workspace.toggle_overview_pin(&r.key, workspace::DISK_TEMP_KEY);
                            }
                        }
                    });
            });
        }
    });
    if !pinned_keys.is_empty() {
        let palette = tm_fluent::Palette::get(ui.ctx());
        let theme = Theme::for_ui(r.kind, ui);
        let cols = if ui.available_width() < 420.0 {
            1
        } else if ui.available_width() < 760.0 {
            2
        } else {
            3
        };
        let mut unpin = None;
        for row in pinned_keys.chunks(cols) {
            ui.columns(cols, |columns| {
                for (col_ui, key) in columns.iter_mut().zip(row) {
                    let metric_ref = workspace::MetricRef {
                        resource_key: r.key.clone(),
                        metric_key: key.clone(),
                        fallback_label: key.clone(),
                    };
                    let resolved = workspace::resolve_metric(s, &metric_ref);
                    egui::Frame::new()
                        .fill(palette.surface)
                        .stroke(egui::Stroke::new(1.0_f32, palette.border))
                        .corner_radius(5.0)
                        .inner_margin(egui::Margin::symmetric(8, 6))
                        .show(col_ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                if expert {
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        if ui
                                            .small_button("×")
                                            .on_hover_text(tr("Открепить датчик"))
                                            .clicked()
                                        {
                                            unpin = Some(key.clone());
                                        }
                                        ui.with_layout(
                                            Layout::left_to_right(Align::Center),
                                            |ui| {
                                                let label = resolved.as_ref().map_or_else(
                                                    || key.clone(),
                                                    |m| {
                                                        tm_windows::i18n::translate(&m.series.label)
                                                            .into_owned()
                                                    },
                                                );
                                                ui.add(
                                                    egui::Label::new(
                                                        RichText::new(label).small().weak(),
                                                    )
                                                    .truncate(),
                                                );
                                            },
                                        );
                                    });
                                } else {
                                    let label = resolved.as_ref().map_or_else(
                                        || key.clone(),
                                        |m| {
                                            tm_windows::i18n::translate(&m.series.label)
                                                .into_owned()
                                        },
                                    );
                                    ui.add(
                                        egui::Label::new(RichText::new(label).small().weak())
                                            .truncate(),
                                    );
                                }
                            });
                            if let Some(m) = resolved {
                                ui.label(
                                    RichText::new(m.series.unit.format(m.series.value))
                                        .size(18.0)
                                        .strong(),
                                );
                                chart_for(history, r, &[&m.series], s.at, seconds, theme, grid)
                                    .plot(ui, 38.0);
                            } else {
                                ui.label(RichText::new("—").size(18.0).strong());
                            }
                        });
                }
            });
            ui.add_space(4.0);
        }
        if let Some(key) = unpin {
            workspace.toggle_overview_pin(&r.key, &key);
        }
        ui.add_space(6.0);
    }
}

fn device_properties(
    ui: &mut Ui,
    r: &Resource,
    help: &mut help::Help,
    s: &Snapshot,
    mode: workspace::ExperienceMode,
    expanded: &mut BTreeSet<String>,
) {
    let basic_collapsed = mode == workspace::ExperienceMode::Basic && !expanded.contains(&r.key);
    let filtered_rows: Vec<(String, String)>;
    let rows: &[(String, String)] = if basic_collapsed && r.details.len() > 7 {
        let mut curated: Vec<_> = r
            .details
            .iter()
            .filter(|(k, _)| primary_detail_label(r.kind, k))
            .cloned()
            .collect();
        if curated.len() < 4 {
            curated = r.details.iter().take(7).cloned().collect();
        }
        filtered_rows = curated;
        &filtered_rows
    } else {
        &r.details
    };
    let hidden_count = r.details.len().saturating_sub(rows.len());
    let mut block = |ui: &mut Ui, start: usize, rows: &[(String, String)]| {
        egui::Grid::new(("device_properties", &r.key, start))
            .num_columns(2)
            .max_col_width((ui.available_width() * 0.5 - 12.).max(48.))
            .spacing([20., 4.])
            .show(ui, |ui| {
                for (offset, (key, value)) in rows.iter().enumerate() {
                    let name = ui
                        .label(RichText::new(tm_windows::i18n::translate(key).into_owned()).weak());
                    let cell = ui.label(tm_windows::i18n::translate(value).into_owned());
                    help.attach(
                        ui,
                        name.rect.union(cell.rect),
                        (&r.key, key, start + offset),
                        r.kind,
                        key,
                        value,
                        s,
                    );
                    ui.end_row();
                }
            });
    };
    if matches!(r.kind, Kind::Memory | Kind::Battery)
        && ui.available_width() >= 740.
        && rows.len() > 1
    {
        let (left, right) = rows.split_at(rows.len().div_ceil(2));
        ui.columns(2, |cols| {
            block(&mut cols[0], 0, left);
            block(&mut cols[1], left.len(), right);
        });
    } else {
        block(ui, 0, rows);
    }
    if mode == workspace::ExperienceMode::Basic && r.details.len() > 7 {
        let is_open = expanded.contains(&r.key);
        let label = if is_open {
            tr("Скрыть подробности").to_owned()
        } else {
            fmt_tr("Все характеристики ({0})", &[hidden_count.to_string()])
        };
        if ui
            .add(egui::Button::new(RichText::new(label).small()).frame(false))
            .clicked()
        {
            if is_open {
                expanded.remove(&r.key);
            } else {
                expanded.insert(r.key.clone());
            }
        }
    }
}

fn composition(
    ui: &mut Ui,
    segments: &[(&str, f64)],
    theme: Theme,
    help: &mut help::Help,
    s: &Snapshot,
) {
    let total = segments.iter().map(|(_, n)| n).sum::<f64>();
    if !total.is_finite() || total <= 0.0 || segments.iter().any(|(_, v)| *v < 0.) {
        return;
    }
    let title = ui.label(RichText::new("Структура памяти").small());
    help.attach(
        ui,
        title.rect,
        "composition-help",
        Kind::Memory,
        "Структура памяти",
        &Unit::Bytes.format(Some(total)),
        s,
    );
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 27.0), Sense::hover());
    let colors = [theme.fill, theme.line, theme.grid, theme.base];
    let palette = tm_fluent::Palette::get(ui.ctx());
    let mut left = rect.left();
    for (idx, (label, bytes)) in segments.iter().enumerate() {
        if *bytes == 0. {
            continue;
        }
        let right = (left + rect.width() * (*bytes / total) as f32).min(rect.right());
        let area = Rect::from_min_max(
            egui::pos2(left, rect.top()),
            egui::pos2(right, rect.bottom()),
        );
        if palette.contrast {
            let pen = ui.painter().with_clip_rect(area.intersect(ui.clip_rect()));
            pen.rect_filled(
                area,
                0,
                if idx == 0 {
                    palette.ink
                } else {
                    palette.surface
                },
            );
            let mut x = area.left();
            while idx == 1 && x < area.right() + area.height() {
                pen.line_segment(
                    [
                        egui::pos2(x, area.top()),
                        egui::pos2(x - area.height(), area.bottom()),
                    ],
                    egui::Stroke::new(1.0_f32, palette.ink),
                );
                x += 6.;
            }
            if idx == 2 {
                for dy in [-6., 0., 6.] {
                    pen.hline(
                        area.x_range(),
                        area.center().y + dy,
                        egui::Stroke::new(1.0_f32, palette.ink),
                    );
                }
            }
        } else {
            ui.painter()
                .rect_filled(area, 0.0, colors[idx.min(colors.len() - 1)]);
        }
        if area.width() > 1. {
            help.attach(
                ui,
                area,
                ("ram-segment", idx),
                Kind::Memory,
                label,
                &Unit::Bytes.format(Some(*bytes)),
                s,
            );
        }
        if left > rect.left() {
            ui.painter().vline(
                left,
                rect.y_range(),
                egui::Stroke::new(1.0_f32, theme.border),
            );
        }
        left = right;
    }
    ui.painter().rect_stroke(
        rect,
        0.0,
        egui::Stroke::new(1.0_f32, theme.border),
        egui::StrokeKind::Inside,
    );
    egui::CollapsingHeader::new("Объёмы по категориям")
        .default_open(palette.contrast)
        .id_salt("ram-composition-labels")
        .show(ui, |ui| {
            for (name, n) in segments {
                ui.label(format!(
                    "{name}: {} · {}",
                    Unit::Bytes.format(Some(*n)),
                    Unit::Percent.format(Some(100. * n / total))
                ));
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn gpu_defaults_use_distinct_engine_categories_before_repeated_instances() {
        let names = [
            "Copy · 2",
            "Copy · 3",
            "Video Decode · 4",
            "3D · 0",
            "Compute_0 · 5",
            "VideoEncode · 6",
        ];
        let engines: Vec<_> = names
            .iter()
            .enumerate()
            .map(|(i, &name)| Series {
                key: i.to_string(),
                label: name.into(),
                value: Some(0.0),
                limit: Some(100.0),
                unit: Unit::Percent,
            })
            .collect();
        let refs: Vec<_> = engines.iter().collect();
        let preferred = preferred_engines(&refs);
        assert_eq!(
            preferred[..4]
                .iter()
                .map(|s| s.label.as_str())
                .collect::<Vec<_>>(),
            ["3D · 0", "Copy · 2", "Video Decode · 4", "VideoEncode · 6"]
        );
        assert_eq!(preferred.len(), engines.len());
    }
}
