#![windows_subsystem = "windows"]
use tm_windows::i18n::fmt_tr;

mod appearance;
mod dialogs;
mod export;
mod hotspot_cli;
mod instance;
mod management;
mod measures;
mod performance;
mod settings;
mod shell;
mod snapshots;
mod tray;
mod updates;
mod worker;

use eframe::egui;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use settings::Settings;
use shell::{Action, Page, Shell};
use std::path::PathBuf;
use tm_windows::details::Record;

fn fonts(ctx: &egui::Context) {
    tm_fluent::fonts(ctx);
    tm_fluent::SystemLook::default().install(ctx);
}

struct Desktop {
    shell: Shell,
    settings: Settings,
    updates: updates::Updates,
    saved: Settings,
    path: Option<PathBuf>,
    worker: worker::Worker,
    management: management::Management,
    performance: performance::Performance,
    snapshots: snapshots::Workbench,

    dialogs: dialogs::Dialogs,
    tray: Option<tray::Tray>,
    system_look: tm_fluent::SystemLook,
    caption: appearance::NativeCaption,
    look_checked: std::time::Instant,
    window_size: Option<[f32; 2]>,
    maximized: bool,
    records: Vec<Record>,
    snapshot_generation: u64,
    totals: shell::Totals,
    error: Option<String>,
    waiting: bool,
}
impl Desktop {
    fn new(
        cc: &eframe::CreationContext<'_>,
        startup_notice: Option<String>,
    ) -> std::io::Result<Self> {
        let ctx = &cc.egui_ctx;
        let mut path = Settings::path().ok();
        let (settings, error) = match path.as_deref().map(Settings::load).transpose() {
            Ok(s) => (s.unwrap_or_default(), None),
            Err(e) => (
                Settings::default(),
                Some(fmt_tr(
                    "Не удалось прочитать настройки: {0}",
                    &[e.to_string()],
                )),
            ),
        };
        if error.is_some() {
            path = None;
        }
        fonts(ctx);
        let system_look = tm_fluent::SystemLook::read();
        system_look.install(ctx);
        settings.apply(ctx, None);
        let mut caption = appearance::NativeCaption::default();
        caption.sync(cc, ctx);
        let mut shell = Shell::default();
        shell.notice = startup_notice;
        shell.apply_preferences(&settings.shell);
        shell.page = settings.launch_page();
        let hwnd = cc.window_handle().ok().and_then(|w| match w.as_raw() {
            RawWindowHandle::Win32(h) => Some(h.hwnd.get() as windows_sys::Win32::Foundation::HWND),
            _ => None,
        });
        if let Some(hwnd) = hwnd {
            instance::Instance::mark(hwnd);
        }

        let mut management = management::Management::default();
        management.set_cadence(settings.interval());
        let mut performance = performance::Performance::default();
        performance.apply_preferences(settings.graphs);
        performance.apply_workspace(settings.performance.clone());
        performance.set_preferred_device_width(settings.performance_device_width);
        let worker = worker::Worker::new(
            ctx.clone(),
            settings.interval(),
            settings.hwinfo_fallback,
            management.history_feed(),
        )?;
        performance.recorder = worker.recorder.clone();
        let tray =
            hwnd.and_then(|hwnd| tray::Tray::new(hwnd, ctx.clone(), worker.recorder.clone()));
        if let Some(tray) = &tray {
            tray.hide_minimized(settings.hide_minimized);
        }
        performance.episode_hotkey = tray.as_ref().is_some_and(|t| t.has_hotkey());
        Ok(Self {
            shell,
            saved: settings.clone(),
            settings,
            updates: Default::default(),
            path,
            management,
            performance,
            snapshots: Default::default(),
            worker,
            dialogs: Default::default(),
            tray,
            system_look,
            caption,
            look_checked: std::time::Instant::now(),
            window_size: None,
            maximized: false,
            records: Vec::new(),
            snapshot_generation: 0,
            totals: Default::default(),
            error,
            waiting: true,
        })
    }
    fn synchronize_settings(&mut self, ctx: &egui::Context) {
        self.settings.graphs = self.performance.preferences();
        self.settings.performance = self.performance.workspace();
        if let Some(page) = self.shell.working_page() {
            self.settings.visited(page);
        }
        // Persist the final divider position once the user releases the pointer.
        if !ctx.input(|i| i.pointer.primary_down()) {
            self.settings.shell = self.shell.preferences();
            self.settings.performance_device_width = self.performance.preferred_device_width();
        }
        if self.settings == self.saved {
            return;
        }
        if self.settings.hwinfo_fallback != self.saved.hwinfo_fallback {
            self.worker.hwinfo_fallback(self.settings.hwinfo_fallback);
        }
        if self.settings.interval() != self.saved.interval() {
            self.worker.interval(self.settings.interval());
            self.management.set_cadence(self.settings.interval());
            if let Some(tray) = &self.tray {
                tray.update(
                    self.totals.cpu,
                    self.totals.memory,
                    self.settings.interval().is_none(),
                );
            }
        }
        self.settings.apply(ctx, Some(&self.saved));
        if let Some(tray) = &self.tray {
            tray.hide_minimized(self.settings.hide_minimized);
        }
        if let Some(path) = &self.path
            && let Err(e) = self.settings.save(path)
        {
            self.error = Some(fmt_tr(
                "Не удалось сохранить настройки: {0}",
                &[e.to_string()],
            ));
        }
        self.saved = self.settings.clone();
    }
}
impl eframe::App for Desktop {
    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        let notified = self
            .tray
            .as_ref()
            .is_some_and(tray::Tray::appearance_changed);
        if notified {
            self.caption.invalidate();
        }
        if notified || self.tray.is_none() && self.look_checked.elapsed().as_secs() >= 5 {
            self.look_checked = std::time::Instant::now();
            let look = tm_fluent::SystemLook::read();
            if look != self.system_look {
                look.install(ctx);
                self.system_look = look;
            }
        }
        if !ctx.memory(|m| m.top_modal_layer().is_some())
            && let Some(page) = self.tray.as_ref().and_then(tray::Tray::take_page)
        {
            self.shell.navigate(page);
        }
        self.settings.zoom_shortcuts(ctx);
        self.shell.pressure = self
            .performance
            .recorder
            .lock()
            .unwrap()
            .pressure(std::time::Instant::now());
        let zoom = ctx.zoom_factor();
        ctx.input(|i| {
            let viewport = i.viewport();
            if viewport.minimized != Some(true) {
                self.maximized = viewport.maximized.unwrap_or(self.maximized);
                if !self.maximized
                    && let Some(r) = viewport.inner_rect
                    && r.width() * zoom >= 600.
                    && r.height() * zoom >= 350.
                {
                    self.window_size = Some([r.width() * zoom, r.height() * zoom]);
                }
            }
        });
        if let Some(sample) = self.worker.take() {
            self.waiting = false;
            let sample_at = sample.hardware.at;
            self.totals = shell::Totals::from(&sample.hardware);
            self.shell.set_devices(&sample.hardware.resources);
            if let Some(tray) = &self.tray {
                tray.update(
                    self.totals.cpu,
                    self.totals.memory,
                    self.settings.interval().is_none(),
                );
            }
            self.performance.ingest(sample.hardware);
            self.snapshot_generation = self.snapshot_generation.wrapping_add(1);
            match sample.processes {
                Ok(rows) => {
                    self.shell.process_error = None;
                    self.records = rows;
                }
                Err(e) => {
                    self.records.clear();
                    self.shell.process_error = Some(fmt_tr(
                        "Не удалось получить процессы: {0}",
                        &[e.to_string()],
                    ));
                }
            }
            self.snapshots.receive(
                sample_at,
                sample.clock,
                self.shell
                    .process_error
                    .as_deref()
                    .map_or(Ok(self.records.as_slice()), Err),
            );
        }
        self.snapshots.schedule_timeout(ctx);
        if let Some(version) = self.updates.poll(ctx, &mut self.settings) {
            self.shell.ready_update = Some(version);
        }
        self.shell.install_update_on_close =
            self.updates.installs_on_close(self.settings.auto_update);
        self.dialogs.confirm_efficiency = self.settings.confirm_efficiency;
        self.dialogs.minimize_on_switch = self.settings.minimize_on_switch;
        let mut elevate = false;
        let mut snapshot_action = None;
        self.shell.waiting = self.waiting;
        self.shell.paused = self.settings.interval().is_none();
        if let Some(message) = self.error.take() {
            self.shell.notice = Some(message);
        }
        let actions = self.shell.show(
            ctx,
            &self.records,
            self.snapshot_generation,
            self.totals,
            |page, ui, query| match page {
                Page::Settings => match self.settings.show_filtered(ui, query, &mut self.updates) {
                    Ok(request) => elevate = request,
                    Err(e) => {
                        self.error = Some(fmt_tr(
                            "Не удалось сохранить настройку запуска: {0}",
                            &[e.to_string()],
                        ))
                    }
                },
                Page::Performance => self.performance.show_filtered(ui, query),
                Page::Snapshots => snapshot_action = self.snapshots.show(ui, query, &self.records),
                _ => self.management.show(page, ui, query, &self.records),
            },
        );
        self.performance
            .poll_tools(ctx, &self.worker, self.settings.interval().is_none());
        match snapshot_action {
            Some(snapshots::Intent::Capture) => {
                self.snapshots.capture(ctx, || self.worker.refresh())
            }
            Some(snapshots::Intent::Details(key)) if self.records.iter().any(|r| r.key == key) => {
                self.shell.select_process(key)
            }
            _ => {}
        }
        if elevate {
            match instance::request_elevation() {
                Ok(()) => {
                    self.updates.skip_exit_update();
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
                Err(e)
                    if e.raw_os_error()
                        == Some(windows_sys::Win32::Foundation::ERROR_CANCELLED as i32) => {}
                Err(e) => self.error = Some(e.to_string()),
            }
        }
        for action in actions {
            match action {
                Action::Copy(text) => ctx.copy_text(text),
                Action::ToggleUpdates => self.settings.toggle_updates(),
                Action::Snapshots => self.shell.navigate(Page::Snapshots),
                Action::Hardware(key, destination) => {
                    if self.performance.open_device(&key, destination) {
                        self.shell.navigate(Page::Performance);
                        self.shell.query.clear();
                    } else {
                        self.error =
                            Some("Устройство больше не присутствует в текущем снимке.".into());
                    }
                }
                Action::Refresh => {
                    if self.shell.page == Page::Snapshots {
                        self.snapshots.capture(ctx, || self.worker.refresh());
                    } else {
                        self.worker.refresh();
                        self.management.refresh_current(self.shell.page);
                    }
                }
                Action::GoServices(k) => {
                    self.shell.navigate(Page::Services);
                    self.shell.query.clear();
                    self.management.focus_services(k);
                }
                other => self.dialogs.dispatch(other, &self.records, ctx),
            }
        }
        if let Some(key) = self.management.take_process() {
            self.shell.select_process(key);
        }
        if self.management.take_clear_search() {
            self.shell.query.clear();
        }
        if let Some(key) = self.management.take_end() {
            self.dialogs.dispatch(Action::End(key), &self.records, ctx);
        }
        if let Some(file) = self.management.file_command.take() {
            self.dialogs.open_file(file, ctx);
        }
        let previous_confirmation = self.dialogs.confirm_efficiency;
        if self.dialogs.show(ctx) {
            self.worker.refresh();
        }
        if self.dialogs.confirm_efficiency != previous_confirmation {
            self.settings.confirm_efficiency = self.dialogs.confirm_efficiency;
        }
        self.synchronize_settings(ctx);
        self.updates.on_close(ctx, self.settings.auto_update);
        self.caption.sync(frame, ctx);
        if self.error.is_some() {
            ctx.request_repaint();
        }
    }
}
impl Drop for Desktop {
    fn drop(&mut self) {
        self.settings.shell = self.shell.preferences();
        self.settings.graphs = self.performance.preferences();
        self.settings.performance = self.performance.workspace();
        if let Some(page) = self.shell.working_page() {
            self.settings.visited(page);
        }
        self.settings.performance_device_width = self.performance.preferred_device_width();
        if self.window_size.is_some() {
            self.settings.window_size = self.window_size;
        }
        self.settings.maximized = self.maximized;
        if self.settings != self.saved
            && let Some(path) = &self.path
        {
            let _ = self.settings.save(path);
        }
    }
}
fn main() {
    if let Some(code) = hotspot_cli::run() {
        std::process::exit(code);
    }
    let admin = instance::elevated();
    let startup_notice = match instance::relaunch_on_start(
        admin,
        tm_windows::installation::always_run_as_admin,
        instance::request_elevation,
    ) {
        Ok(true) => return,
        Ok(false) => None,
        Err(e) => Some(fmt_tr(
            "TM открыт без повышения прав: {0}",
            &[e.to_string()],
        )),
    };
    let _instance = match instance::Instance::claim() {
        Ok(Some(instance)) => instance,
        Ok(None) => return,
        Err(e) => {
            report_failure(&e.to_string());
            return;
        }
    };
    let mut view = egui::ViewportBuilder::default()
        .with_title(if admin {
            "Диспетчер задач TM — Администратор"
        } else {
            "Диспетчер задач TM"
        })
        .with_decorations(true)
        .with_inner_size([1100., 720.])
        .with_min_inner_size([690., 450.]);
    if let Some(saved) = Settings::path().ok().and_then(|p| Settings::load(&p).ok()) {
        if let Some([w, h]) = saved.window_size
            && w.is_finite()
            && h.is_finite()
        {
            view = view.with_inner_size([w.clamp(690., 7680.), h.clamp(450., 4320.)]);
        }
        view = view.with_maximized(saved.maximized);
    }
    if let Ok(icon) = eframe::icon_data::from_png_bytes(include_bytes!("../app.png")) {
        view = view.with_icon(icon);
    }
    let options = eframe::NativeOptions {
        viewport: view,
        ..Default::default()
    };
    if let Err(e) = eframe::run_native(
        "Task Manager",
        options,
        Box::new(move |cc| Ok(Box::new(Desktop::new(cc, startup_notice)?))),
    ) {
        report_failure(&e.to_string());
    }
}
fn report_failure(e: &str) {
    use windows_sys::{Win32::UI::WindowsAndMessaging::*, core::w};
    let message: Vec<_> = fmt_tr(
        "Не удалось открыть диспетчер задач.\n\n{0}",
        &[e.to_string()],
    )
    .encode_utf16()
    .chain(Some(0))
    .collect();
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            message.as_ptr(),
            w!("Диспетчер задач"),
            MB_OK | MB_ICONERROR,
        );
    }
}
