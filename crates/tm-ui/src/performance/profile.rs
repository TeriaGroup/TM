use eframe::egui::{self, RichText, Ui};
use std::borrow::Cow;
use tm_windows::i18n::tr;
use tm_windows::performance::{Kind, Resource};

const GROUPS: &[&str] = &[
    "Процессор",
    "Адаптер",
    "Кристалл",
    "Топология",
    "Кэш",
    "Плата и BIOS",
    "Память",
    "Интерфейсы",
    "Технологии",
    "Штатные частоты",
    "Пропускная способность по паспорту",
    "Драйвер",
    "Текущие частоты",
    "Нет данных",
];
struct Field<'a> {
    group: &'static str,
    label: &'a str,
    value: Cow<'a, str>,
    source: &'static str,
}
fn fields(r: &Resource) -> Vec<Field<'_>> {
    let mut out: Vec<_> = r
        .diagnostics
        .profile
        .iter()
        .map(|f| Field {
            group: f.group,
            label: &f.label,
            value: (&f.value[..]).into(),
            source: f.source,
        })
        .collect();
    for (label, value) in &r.details {
        if value.is_empty() || value == "—" {
            continue;
        }
        let (group, source) = match (r.kind, label.as_str()) {
            (Kind::Gpu, "Подключение PCIe" | "Скорость на линию" | "Максимум устройства") => {
                ("Интерфейсы", "PCI / Windows")
            }
            (Kind::Gpu, "Расположение") => ("Интерфейсы", "WDDM"),
            (
                Kind::Gpu,
                "Драйвер NVIDIA"
                | "Драйвер AMD"
                | "Версия драйвера Windows"
                | "Дата драйвера"
                | "Поставщик драйвера"
                | "Модель драйвера"
                | "INF-файл"
                | "Редакция AMD"
                | "Сборка AMD",
            ) => ("Драйвер", "Windows / драйвер"),
            (Kind::Cpu, "Частота") => ("Текущие частоты", "Счётчики Windows"),
            _ => continue,
        };
        out.push(Field {
            group,
            label,
            value: value.as_str().into(),
            source,
        });
    }
    if r.kind == Kind::Gpu {
        for key in ["gpu-clock", "gpu-mem-clock"] {
            if let Some(s) = r.diagnostics.get(key)
                && s.series.value.is_some()
            {
                out.push(Field {
                    group: "Текущие частоты",
                    label: &s.series.label,
                    value: s.series.unit.format(s.series.value).into(),
                    source: s.source,
                });
            }
        }
        // Keep missing API support distinct from a driver's explicit "unsupported".
        for label in [
            "OpenCL",
            "CUDA",
            "DirectCompute",
            "DirectML",
            "Vulkan",
            "Ray Tracing (DXR)",
            "PhysX (GPU)",
            "OpenGL",
            "NVIDIA SLI",
            "DirectX",
            "Resizable BAR",
        ] {
            if !out.iter().any(|f| f.label == label) {
                out.push(Field {
                    group: if label == "Resizable BAR" {
                        "Интерфейсы"
                    } else {
                        "Технологии"
                    },
                    label,
                    value: "Не определено".into(),
                    source: "Нет подтверждения для этого GPU",
                });
            }
        }
        // Related Windows/driver fields can have different names but answer the same question.
        for (label, alternative) in [
            ("Default Clock", ""),
            ("Memory Clock", ""),
            ("Boost Clock", ""),
            ("Версия VBIOS", ""),
            ("UEFI (VBIOS)", ""),
            ("Производитель платы", ""),
            ("ID PCI (VEN:DEV)", "ID ACPI (VEN:DEV)"),
            ("Подключение PCIe", "Максимум устройства"),
            ("ROPs", "Активные ROPs"),
            ("TMUs", ""),
            ("Ядра GPU", ""),
            ("Pixel Fillrate", ""),
            ("Texture Fillrate", ""),
            ("Тип видеопамяти", ""),
            ("Производитель видеопамяти", ""),
            ("Объём видеопамяти", "Выделенная видеопамять"),
            ("Ширина шины памяти", ""),
            ("Пропускная способность VRAM", "Максимум памяти"),
            ("Площадь кристалла", ""),
            ("Транзисторы", ""),
        ] {
            if !out
                .iter()
                .any(|f| f.label == label || f.label == alternative)
            {
                out.push(Field {
                    group: "Нет данных",
                    label,
                    value: "Не определено".into(),
                    source: "Нет данных для этого GPU",
                });
            }
        }
    }
    out
}
pub(super) fn report(r: &Resource) -> String {
    let fields = fields(r);
    let mut lines = vec![format!("Характеристики · {} · {}", r.title, r.model)];
    for &group in GROUPS {
        let mut items = fields.iter().filter(|f| f.group == group).peekable();
        if items.peek().is_some() {
            lines.push(format!("\r\n{group}"));
            lines.extend(items.map(|f| {
                format!(
                    "{}\t{}\t{}",
                    tm_windows::i18n::translate(&f.label),
                    f.value,
                    f.source
                )
            }));
        }
    }
    if fields.is_empty() {
        lines.push("Нет данных от Windows или драйвера.".into());
    }
    lines.join("\r\n")
}
pub(super) fn show(ui: &mut Ui, r: &Resource) {
    let fields = fields(r);
    ui.horizontal_wrapped(|ui| {
        ui.heading(if r.kind == Kind::Cpu {
            "Характеристики процессора"
        } else {
            "Характеристики видеокарты"
        });
        crate::appearance::copy_button(
            ui,
            ("copy-device-profile", &r.key),
            "Копировать характеристики",
            || report(r),
        );
    });
    if fields.is_empty() {
        ui.label(tr(
            "Windows и драйвер не предоставили характеристики этого устройства.",
        ));
        return;
    }
    ui.weak(tr(
        "Показаны данные выбранного устройства. Источник указан рядом со значением.",
    ));
    for &group in GROUPS {
        let mut rows = fields.iter().filter(|f| f.group == group).peekable();
        if rows.peek().is_none() {
            continue;
        }
        ui.add_space(7.);
        ui.strong(tm_windows::i18n::translate(group).into_owned());
        ui.separator();
        if ui.available_width() < 430. {
            for f in rows {
                ui.weak(format!(
                    "{} · {}",
                    tm_windows::i18n::translate(&f.label),
                    f.source
                ));
                ui.label(f.value.as_ref());
            }
        } else {
            egui::Grid::new(("device-profile", &r.key, group))
                .striped(true)
                .num_columns(2)
                .max_col_width((ui.available_width() - 22.) * 0.5)
                .show(ui, |ui| {
                    for f in rows {
                        ui.label(tm_windows::i18n::translate(&f.label).into_owned());
                        ui.vertical(|ui| {
                            ui.label(f.value.as_ref());
                            ui.label(RichText::new(f.source).small().weak());
                        });
                        ui.end_row();
                    }
                });
        }
    }
    if r.kind == Kind::Gpu {
        ui.weak(tr("Штатные частоты и расчётная производительность отличаются от показаний датчиков. «Не определено» означает, что для этой видеокарты нет подтверждённых данных."));
    }
}
