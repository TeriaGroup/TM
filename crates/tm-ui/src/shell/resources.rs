use tm_windows::i18n::{fmt_tr, tr};
mod cpu;
use super::rows::{Field, Listing, Usage, cell};
use crate::management::format_bytes;
pub(super) use cpu::CpuView;
use eframe::egui::{self, RichText, Ui};
use tm_core::ProcessKey;
use tm_windows::{
    details::Record,
    performance::{Kind, Snapshot, graphics::DeviceUsage},
};

/// Machine header values come from device counters. Adding PID memory charges
/// here would double-count surfaces shared by several applications.
#[derive(Clone, Copy, Default)]
pub struct Totals {
    pub cpu: Option<f32>,
    pub memory: Option<f32>,
    disk: Option<f32>,
    network: Option<f32>,
    gpu: Option<f64>,
    npu: Option<f64>,
    dedicated: Option<f64>,
    shared: Option<f64>,
}
impl From<&Snapshot> for Totals {
    fn from(s: &Snapshot) -> Self {
        let values = |kind, key: &str| {
            s.resources
                .iter()
                .filter(move |r| r.kind == kind)
                .map(move |r| r.series.iter().find(|v| v.key == key).and_then(|v| v.value))
                .collect::<Vec<_>>()
        };
        let busiest = |kind| values(kind, "busy").into_iter().flatten().reduce(f64::max);
        let sum = |key| {
            let v = values(Kind::Gpu, key);
            if v.is_empty() {
                None
            } else {
                v.into_iter().sum()
            }
        };
        Self {
            cpu: s.cpu_percent,
            memory: s.memory_percent,
            disk: s.disk_percent,
            network: s.network_percent,
            gpu: busiest(Kind::Gpu),
            npu: busiest(Kind::Npu),
            dedicated: sum("vram"),
            shared: sum("shared"),
        }
    }
}
impl Totals {
    pub(super) fn header(&self, f: Field) -> Option<String> {
        let unknown = || "—".into();
        let pct = match f {
            Field::Cpu => self.cpu.map(f64::from),
            Field::Memory => self.memory.map(f64::from),
            Field::Disk => self.disk.map(f64::from),
            Field::Network => self.network.map(f64::from),
            Field::Gpu => self.gpu,
            Field::Npu => self.npu,
            Field::GpuDedicated | Field::GpuShared | Field::GpuTotal => {
                let bytes = match f {
                    Field::GpuDedicated => self.dedicated,
                    Field::GpuShared => self.shared,
                    _ => self.dedicated.zip(self.shared).map(|(a, b)| a + b),
                };
                return Some(bytes.map_or_else(unknown, format_bytes));
            }
            _ => return None,
        };
        Some(pct.filter(|v| v.is_finite()).map_or_else(unknown, |v| {
            tm_windows::performance::Unit::Percent
                .format(Some(v))
                .replace(" %", "%")
        }))
    }
}

const METRICS: &[Field] = &[
    Field::Gpu,
    Field::GpuEngine,
    Field::GpuDedicated,
    Field::GpuShared,
    Field::GpuTotal,
    Field::Npu,
    Field::Cpu,
    Field::Memory,
    Field::WorkingSet,
    Field::Commit,
    Field::Disk,
    Field::Network,
    Field::Threads,
    Field::Handles,
];
const IO_METRICS: &[Field] = &[
    Field::DiskRead,
    Field::DiskWrite,
    Field::DiskIops,
    Field::IoRead,
    Field::IoWrite,
];
const NO_NETWORK: &str = "Windows не предоставила трассировку сети по процессам. В заголовке видна общая сеть, в строках — прочерк.";
const READ_ONLY: &str = "Только чтение: показаны доступные счётчики. Windows не предоставила данные, необходимые для управления этим процессом.";
fn metric_name(f: Field) -> &'static str {
    match f {
        Field::Memory => "Частная ОЗУ",
        Field::WorkingSet => "Рабочий набор (частный и общий)",
        _ => f.title(),
    }
}
const PARTIAL: &str =
    "* Для части процессов или адаптеров нет замера. Показаны доступные значения.";
const ACCOUNTING: &str = "Видеопамять — выделенная память GPU; общая память GPU берётся из ОЗУ. Одна поверхность может учитываться у нескольких процессов, поэтому сумма по приложению может превышать физически занятый объём.";
pub(super) fn gpu_pct(p: f64) -> String {
    if p > 0. && p < 0.1 {
        "< 0,1 %".into()
    } else {
        format!("{p:.1} %").replace('.', ",")
    }
}
fn coverage(u: &Usage) -> Option<String> {
    if u.members <= 1 {
        return None;
    }
    let [load, vram, shared] = u.graphics.gpu.reporting_processes;
    Some(fmt_tr(
        "Процессов в группе: {0}. Замер GPU есть у {1}, выделенной памяти — у {2}, общей — у {3}.",
        &[
            u.members.to_string(),
            load.to_string(),
            vram.to_string(),
            shared.to_string(),
        ],
    ))
}
fn charge(n: Option<u64>, capacity: Option<u64>) -> String {
    let Some(n) = n else { return "—".into() };
    let bytes = format_bytes(n as f64);
    let Some(cap) = capacity.filter(|&n| n > 0) else {
        return bytes;
    };
    let cap_text = format_bytes(cap as f64);
    if n > cap {
        return fmt_tr(
            "{0} по процессам · ёмкость {1}",
            &[bytes.clone(), cap_text.clone()],
        );
    }
    let pct = 100. * n as f64 / cap as f64;
    let pct = if n > 0 && pct < 0.1 {
        "< 0,1".into()
    } else {
        format!("{pct:.1}").replace('.', ",")
    };
    fmt_tr("{0} из {1} ({2} %)", &[bytes, cap_text, pct])
}
fn device_lines(d: &DeviceUsage) -> Vec<String> {
    let mut lines = vec![
        d.busiest().map_or_else(
            || tr("Загрузка: —").into(),
            |(_, e)| {
                if e.percent > 0. {
                    fmt_tr(
                        "Загрузка: {0} · {1}",
                        &[gpu_pct(e.percent.into()), e.name.to_string()],
                    )
                } else {
                    tr("Загрузка: 0 %").into()
                }
            },
        ),
        fmt_tr(
            "Выделенная память: {0}",
            &[charge(d.dedicated, d.info.dedicated_capacity)],
        ),
        fmt_tr(
            "Общая память: {0}",
            &[charge(d.shared, d.info.shared_capacity)],
        ),
    ];
    lines.push(fmt_tr(
        "Источник выделенной памяти: {0}",
        &[d.memory_source.label().to_string()],
    ));
    if (d.corrected || d.rejected)
        && let Some(raw) = d.pdh_dedicated
    {
        lines.push(fmt_tr(
            "Для сравнения: исходный счётчик Windows (PDH) сообщил {0}.",
            &[format_bytes(raw as f64)],
        ));
    }
    if d.rejected {
        lines.push(tr("Неподтверждённое значение выше объёма карты или общего занятого объёма не включено в итог.").into());
    }
    lines
}
fn engine_lines(d: &DeviceUsage) -> Vec<String> {
    let mut engines: Vec<_> = d.engines.iter().collect();
    engines.sort_by(|(a, x), (b, y)| y.percent.total_cmp(&x.percent).then(a.cmp(b)));
    engines
        .into_iter()
        .map(|((phys, i), e)| {
            fmt_tr(
                "{0} · узел {1}:{2}   {3}",
                &[
                    e.name.to_string(),
                    phys.to_string(),
                    i.to_string(),
                    gpu_pct(e.percent.into()),
                ],
            )
        })
        .collect()
}
fn report(r: &Record, u: &Usage) -> String {
    let mut lines = vec![
        r.display_name.clone(),
        fmt_tr(
            "PID {0} · процессов в выборке: {1}",
            &[r.key.pid.to_string(), u.members.to_string()],
        ),
    ];
    lines.extend(
        METRICS
            .iter()
            .chain(IO_METRICS)
            .map(|&f| format!("{}: {}", metric_name(f), cell(f, r, u, false))),
    );
    lines.extend(coverage(u));
    lines.push(u.disk_note().into());
    if r.observed_only {
        lines.push(READ_ONLY.into());
    }
    if !r.activity.network_trace && u.value(Field::Network).is_none() {
        lines.push(NO_NETWORK.into());
    }
    for d in u.graphics.devices.values() {
        lines.push(format!("{} · {}", d.info.slot, d.info.model));
        lines.extend(device_lines(d));
        lines.extend(engine_lines(d));
    }
    if METRICS
        .iter()
        .chain(IO_METRICS)
        .any(|&f| u.partial(f) && u.value(f).is_some())
    {
        lines.push(PARTIAL.into());
    }
    lines.push(ACCOUNTING.into());
    lines.join("\r\n")
}
pub(super) fn inspector(
    ui: &Ui,
    target: &mut Option<(ProcessKey, bool)>,
    cpu: &mut CpuView,
    listing: &Listing,
    records: &[Record],
    filtered: bool,
) {
    let Some((key, mut family)) = *target else {
        cpu.reset();
        return;
    };
    let found = records.iter().enumerate().find(|(_, r)| r.key == key);
    let mut close = false;
    let popup = egui::Modal::new(egui::Id::new("app-resources-inspector")).show(ui.ctx(), |ui| {
        ui.set_width((ui.ctx().screen_rect().width() - 68.).clamp(195., 565.));
        ui.heading(tr("Ресурсы приложения"));
        if let Some((index, r)) = found {
            ui.add(
                egui::Label::new(crate::appearance::section(ui, &r.display_name, 17.)).truncate(),
            )
            .on_hover_text(&r.display_name);
            let group = listing.families.get(&index);
            if let Some(g) = group {
                ui.horizontal_wrapped(|ui| {
                    ui.selectable_value(
                        &mut family,
                        true,
                        fmt_tr("Группа · {0}", &[g.members.to_string()]),
                    );
                    ui.selectable_value(
                        &mut family,
                        false,
                        fmt_tr("Только PID {0}", &[r.key.pid.to_string()]),
                    );
                });
            } else {
                ui.weak(format!("{} · PID {}", r.name, r.key.pid));
            }
            let individual = Usage::from_record(r);
            let u = if family {
                group.unwrap_or(&individual)
            } else {
                &individual
            };
            let single = [r.key];
            let keys = if family {
                listing
                    .family_keys
                    .get(&index)
                    .map(Vec::as_slice)
                    .unwrap_or(&single)
            } else {
                &single
            };
            cpu.select(keys);
            ui.separator();
            ui.horizontal_wrapped(|ui| {
                ui.selectable_value(&mut cpu.open, false, "Обзор");
                ui.selectable_value(&mut cpu.open, true, tr("Потоки ЦП"));
            });
            let height = (ui.ctx().screen_rect().height() - 248.).max(76.);
            if cpu.open {
                cpu.show(ui, height);
            } else {
                egui::ScrollArea::vertical()
                    .id_salt(("app-resource-scroll", key, family))
                    .max_height(height)
                    .show(ui, |ui| readings(ui, r, u, filtered));
            }
            ui.separator();
            ui.horizontal_wrapped(|ui| {
                crate::appearance::copy_button(
                    ui,
                    (key, family),
                    "Копировать показатели",
                    || {
                        let mut text = report(r, u);
                        cpu.append_report(&mut text);
                        text
                    },
                );
                close = ui.button("Закрыть").clicked();
            });
        } else {
            cpu.reset();
            ui.label(tr("Этого экземпляра процесса больше нет в списке."));
            close = ui.button("Закрыть").clicked();
        }
    });
    *target = if close || popup.should_close() {
        cpu.reset();
        None
    } else {
        Some((key, family))
    };
}
fn readings(ui: &mut Ui, r: &Record, u: &Usage, filtered: bool) {
    if r.observed_only {
        ui.label(READ_ONLY);
    }
    if r.key.pid == 0 {
        ui.label(tr("Бездействие системы — время, когда логические процессоры свободны. Это не нагрузка приложения."));
    }
    if filtered && u.members > 1 {
        ui.weak(tr(
            "В состав группы входят только процессы, прошедшие фильтры.",
        ));
    }
    egui::Grid::new(("app-resources", r.key))
        .num_columns(2)
        .spacing([18., 4.])
        .max_col_width((ui.available_width() / 2. - 12.).max(65.))
        .show(ui, |ui| {
            for &f in METRICS {
                ui.label(RichText::new(metric_name(f)).weak());
                ui.label(cell(f, r, u, false));
                ui.end_row();
            }
        });
    ui.label(RichText::new(u.disk_note()).small().weak());
    if !r.activity.network_trace && u.value(Field::Network).is_none() {
        ui.label(RichText::new(NO_NETWORK).small().weak());
    }
    egui::CollapsingHeader::new(tr("Чтение, запись и операции диска")).id_salt(("process-io",r.key)).show(ui,|ui|{
        egui::Grid::new(("process-io-grid",r.key)).num_columns(2).max_col_width((ui.available_width()*0.5-8.).max(40.)).show(ui,|ui|{
            for &f in IO_METRICS{ui.weak(f.title());ui.label(cell(f,r,u,false));ui.end_row();}
        });
        ui.weak(tr("I/O — обмен, запрошенный процессом. Он включает кэш, сеть и устройства; физические чтения и записи диска измеряются отдельно."));
    });
    if METRICS
        .iter()
        .chain(IO_METRICS)
        .any(|&f| u.partial(f) && u.value(f).is_some())
    {
        ui.label(PARTIAL);
    }
    if let Some(counts) = coverage(u) {
        ui.weak(counts);
    }
    ui.add_space(8.);
    ui.label(crate::appearance::section(
        ui,
        tr("Видеокарты и ускорители"),
        17.,
    ));
    if u.graphics.devices.is_empty() {
        ui.label(tr("Windows не вернула графические показатели для этой строки. Прочерк не означает нулевую нагрузку."));
    }
    for d in u.graphics.devices.values() {
        ui.separator();
        ui.strong(format!("{} · {}", d.info.slot, d.info.model));
        for line in device_lines(d) {
            ui.label(line);
        }
        if !d.engines.is_empty() {
            egui::CollapsingHeader::new(fmt_tr("Движки ({0})", &[d.engines.len().to_string()]))
                .id_salt((r.key, d.info.slot))
                .show(ui, |ui| {
                    for line in engine_lines(d) {
                        ui.label(line);
                    }
                });
        }
    }
    ui.add_space(6.);
    ui.label(RichText::new(ACCOUNTING).small().weak());
}
#[cfg(test)]
mod tests {
    use super::*;
    use tm_windows::performance::{Resource, Series, Unit};
    #[test]
    fn header_uses_adapter_totals_and_vram_shares_use_the_individual_card_capacity() {
        let device = |kind, busy, used| Resource {
            diagnostics: Default::default(),
            disk_index: None,
            key: String::new(),
            title: String::new(),
            model: String::new(),
            kind,
            details: vec![],
            composition: vec![],
            series: vec![
                Series {
                    key: "busy".into(),
                    label: String::new(),
                    unit: Unit::Percent,
                    value: Some(busy),
                    limit: Some(100.),
                },
                Series {
                    key: "vram".into(),
                    label: String::new(),
                    unit: Unit::Bytes,
                    value: used,
                    limit: None,
                },
            ],
        };
        let mut s = Snapshot {
            at: std::time::Instant::now(),
            paging: Default::default(),
            cpu_percent: None,
            memory_percent: None,
            disk_percent: None,
            network_percent: None,
            accelerators: Default::default(),
            resources: vec![
                device(Kind::Gpu, 32., Some(1_048_576.)),
                device(Kind::Gpu, 12., Some(2_097_152.)),
                device(Kind::Npu, 85., Some(345.)),
            ],
        };
        let t = Totals::from(&s);
        assert_eq!(t.header(Field::Gpu).unwrap(), "32%");
        assert_eq!(t.header(Field::GpuDedicated).unwrap(), "3,0 МиБ");
        s.resources[0].series[1].value = None;
        assert_eq!(Totals::from(&s).header(Field::GpuDedicated).unwrap(), "—");
        assert_eq!(
            charge(Some(1 << 30), Some(4 << 30)),
            "1,0 ГиБ из 4,0 ГиБ (25,0 %)"
        );
        assert!(!charge(Some(5 << 30), Some(4 << 30)).contains('%'));
        assert_eq!(charge(None, Some(4 << 30)), "—");
    }
}
