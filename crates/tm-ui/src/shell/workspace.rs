use super::rows::{Entry, Field, Listing, TableState, cell};
use eframe::egui::{self, Ui};
use serde::{Deserialize, Serialize};
use tm_windows::details::Record;
use tm_windows::i18n::{fmt_tr, tr};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Options {
    pub widths: Vec<(Field, f32)>,
    pub heat: bool,
    pub stripes: bool,
    pub boundaries: bool,
    pub follow: bool,
}
impl Default for Options {
    fn default() -> Self {
        Self {
            widths: vec![],
            heat: true,
            stripes: false,
            boundaries: true,
            follow: false,
        }
    }
}
impl Options {
    pub fn set_width(&mut self, f: Field, w: f32) {
        if !w.is_finite() {
            return;
        }
        self.widths.retain(|(k, _)| *k != f);
        self.widths.push((f, w.clamp(48., 2000.)));
    }
}
fn width(ui: &Ui, s: &str, style: egui::TextStyle) -> f32 {
    ui.painter()
        .layout_no_wrap(
            s.to_owned(),
            style.resolve(ui.style()),
            ui.visuals().text_color(),
        )
        .size()
        .x
        .ceil()
}
fn sample(f: Field) -> &'static str {
    use Field::*;
    match f {
        Cpu | Npu | Gpu => "100,0 %*",
        Memory | WorkingSet | GpuDedicated | GpuShared | GpuTotal | Commit => "1023,9 МиБ*",
        Disk | DiskRead | DiskWrite | IoRead | IoWrite => "1023,9 МиБ/с*",
        Network => "999,9 Мбит/с*",
        DiskIops => "10000,0*",
        Status => "Только чтение",
        Pid | Parent | Handles | Threads => "999999",
        CpuTime => "999:59:59",
        Extra(11 | 12) => "999:59:59,999",
        Session => "999",
        _ => "",
    }
}
pub fn layout(ui: &Ui, fields: &[Field], options: &Options, available: f32) -> (Vec<f32>, f32) {
    let rail = ui.spacing().scroll.allocated_width() + 1.;
    let budget = (available - rail).max(1.);
    let mut weights = Vec::with_capacity(fields.len());
    let mut widths: Vec<_> = fields
        .iter()
        .map(|&f| {
            if let Some(&(_, w)) = options
                .widths
                .iter()
                .find(|(k, w)| *k == f && w.is_finite())
            {
                weights.push(0.);
                return w.clamp(48., 2000.);
            }
            let narrow = budget < 700.;
            let weight = match f {
                Field::Name => 6.,
                Field::Path | Field::Description => 3.,
                Field::Publisher | Field::User | Field::GpuEngine => 1.7,
                _ => 0.25,
            };
            weights.push(weight);
            let preferred = match f {
                Field::Name if narrow => 135.,
                Field::Name => 235.,
                Field::Status if narrow => 65.,
                Field::Description | Field::Path if narrow => 130.,
                _ => f.width(),
            };
            let numeric = width(ui, sample(f), egui::TextStyle::Body) + 16.;
            let heading = width(ui, f.title(), egui::TextStyle::Small) + 19.;
            preferred.max(numeric).max(heading)
        })
        .collect();
    let mut total: f32 = widths.iter().sum();
    if total > budget {
        let mut deficit = total - budget;
        for (i, &f) in fields.iter().enumerate() {
            if weights[i] == 0. {
                continue;
            }
            let minimum = match f {
                Field::Name => 147.,
                Field::Path | Field::Description | Field::Publisher => 145.,
                Field::User => 132.,
                _ => continue,
            };
            let shrink = deficit.min((widths[i] - minimum).max(0.));
            widths[i] -= shrink;
            deficit -= shrink;
            total -= shrink;
        }
    }
    let extra = (budget - total).max(0.);
    let sum: f32 = weights.iter().sum();
    if sum > 0. {
        for (w, v) in widths.iter_mut().zip(weights) {
            *w += extra * v / sum;
        }
    }
    let canvas = (widths.iter().sum::<f32>() + rail).max(available);
    (widths, canvas)
}
fn fit(ui: &Ui, f: Field, listing: &Listing, records: &[Record], details: bool) -> f32 {
    let mut best = width(ui, f.title(), egui::TextStyle::Small) + 26.;
    for e in &listing.entries {
        match e {
            Entry::Section(g, n) if f == Field::Name => {
                best = best.max(
                    34. + width(
                        ui,
                        &format!("{} ({n})", super::rows::GROUP_NAMES[*g]),
                        egui::TextStyle::Button,
                    ),
                )
            }
            Entry::Process {
                index,
                count,
                child,
                usage,
            } => {
                let s = cell(f, &records[*index], usage, details);
                let mut padding = 16.;
                if f == Field::Name {
                    padding = if details {
                        36.
                    } else if *child {
                        81.
                    } else {
                        62.
                    };
                    if *count > 1 {
                        padding += width(ui, &format!(" ({count})"), egui::TextStyle::Small) + 8.;
                    }
                }
                best = best.max(width(ui, &s, egui::TextStyle::Body) + padding);
            }
            _ => {}
        }
    }
    best.clamp(52., 1400.)
}
pub fn fit_all(ui: &Ui, state: &mut TableState, l: &Listing, rs: &[Record], details: bool) {
    state.view.widths.clear();
    for &f in &state.columns {
        state.view.set_width(f, fit(ui, f, l, rs, details));
    }
}
pub fn tsv_row(columns: &[Field], r: &Record, usage: &super::rows::Usage, details: bool) -> String {
    columns
        .iter()
        .map(|&f| cell(f, r, usage, details).replace(['\t', '\r', '\n'], " "))
        .collect::<Vec<_>>()
        .join("\t")
}
pub fn tsv(columns: &[Field], listing: &Listing, records: &[Record], details: bool) -> String {
    delimited(columns, listing, records, details, false)
}
pub fn delimited(
    columns: &[Field],
    listing: &Listing,
    records: &[Record],
    details: bool,
    csv: bool,
) -> String {
    let mut out = String::new();
    if csv {
        crate::export::csv_line(&mut out, columns.iter().map(|f| f.title()));
    } else {
        crate::export::tsv_line(&mut out, columns.iter().map(|f| f.title()));
    }
    for e in &listing.entries {
        if let Entry::Process { index, usage, .. } = e {
            let cells = columns
                .iter()
                .map(|&f| cell(f, &records[*index], usage, details));
            if csv {
                crate::export::csv_line(&mut out, cells);
            } else {
                crate::export::tsv_line(&mut out, cells);
            }
        }
    }
    out.truncate(out.len().saturating_sub(2));
    out
}
pub fn json(columns: &[Field], l: &Listing, rs: &[Record], details: bool) -> String {
    #[derive(Serialize)]
    struct Item {
        pid: u32,
        created_at: Option<u64>,
        members: usize,
        cells: Vec<String>,
    }
    #[derive(Serialize)]
    struct Report {
        columns: Vec<&'static str>,
        rows: Vec<Item>,
    }
    let rows = l
        .entries
        .iter()
        .filter_map(|e| match e {
            Entry::Process { index, usage, .. } => {
                let r = &rs[*index];
                Some(Item {
                    pid: r.key.pid,
                    created_at: r.key.created_at,
                    members: usage.members,
                    cells: columns
                        .iter()
                        .map(|&f| cell(f, r, usage, details))
                        .collect(),
                })
            }
            _ => None,
        })
        .collect();
    serde_json::to_string(&Report {
        columns: columns.iter().map(|f| f.title()).collect(),
        rows,
    })
    .expect("display cells are strings")
}
pub fn hide(s: &mut TableState, f: Field) {
    if f != Field::Name {
        s.columns.retain(|&x| x != f);
        if s.sort == f {
            s.sort = Field::Name;
            s.descending = false;
        }
    }
}
pub(super) const PROFILES: &[(&str, &[Field], Field)] = {
    use Field::*;
    &[
        (
            "Память",
            &[Name, Pid, Memory, WorkingSet, Commit, Handles],
            Memory,
        ),
        (
            "Графика",
            &[Name, Gpu, GpuEngine, GpuDedicated, GpuShared, Npu],
            Gpu,
        ),
        (
            "Дисковые операции",
            &[Name, Pid, DiskRead, DiskWrite, DiskIops, IoRead, IoWrite],
            DiskRead,
        ),
        (
            "Идентификация",
            &[Name, Pid, Parent, User, Publisher, Path],
            Name,
        ),
        (
            "Планировщик ЦП",
            &[Name, Pid, Cpu, Threads, Priority, CpuTime],
            Cpu,
        ),
        (
            "Задачи сеанса",
            &[Name, Session, User, Parent, Pid, Status],
            Session,
        ),
        (
            "Пропускная способность",
            &[Name, Network, DiskRead, DiskWrite, IoRead, IoWrite],
            Network,
        ),
        (
            "Учёт памяти ускорителей",
            &[Name, GpuTotal, GpuDedicated, GpuShared, Memory, Commit],
            GpuTotal,
        ),
        (
            "Ускорители вычислений",
            &[Name, Npu, Gpu, GpuEngine, Cpu, Threads],
            Npu,
        ),
        (
            "Объекты интерфейса",
            &[Name, Extra(2), Extra(3), Handles, Threads],
            Extra(2),
        ),
        (
            "Пул ядра",
            &[Name, Extra(9), Extra(10), Handles, Commit],
            Extra(10),
        ),
        (
            "Пики памяти",
            &[Name, Memory, WorkingSet, Extra(4), Commit, Extra(7)],
            Extra(7),
        ),
        (
            "Время ядра и пользователя",
            &[Name, CpuTime, Extra(11), Extra(12), Cpu],
            CpuTime,
        ),
        (
            "Накопленные операции",
            &[Name, Extra(13), Extra(14), Extra(15), DiskIops],
            Extra(13),
        ),
        (
            "Накопленные байты I/O",
            &[Name, Extra(16), Extra(17), Extra(18), IoRead, IoWrite],
            Extra(17),
        ),
        (
            "Контекст запуска",
            &[Name, User, Extra(0), Extra(1), Extra(21), Path],
            User,
        ),
        (
            "Ошибки страниц",
            &[Name, Extra(8), WorkingSet, Extra(4), Memory, Commit],
            Extra(8),
        ),
    ]
};
pub fn profiles(ui: &mut Ui, s: &mut TableState, details: bool) {
    let default = (
        "Стандартный",
        TableState::standard_columns(details),
        if details { Field::Name } else { Field::Cpu },
    );
    for (name, cols, sort) in std::iter::once(default).chain(
        PROFILES
            .iter()
            .copied()
            .filter(|(_, cols, _)| details || !cols.iter().any(|x| matches!(x, Field::Extra(_)))),
    ) {
        if ui.selectable_label(s.columns == cols, name).clicked() {
            s.columns = cols.to_vec();
            s.sort = sort;
            s.descending = sort.metric() || matches!(sort, Field::Extra(2..=20) | Field::CpuTime);
            ui.close();
        }
    }
}
pub fn column_actions(
    ui: &mut Ui,
    s: &mut TableState,
    f: Field,
    l: &Listing,
    rs: &[Record],
    details: bool,
) {
    ui.strong(f.title());
    if ui.button(tr("По содержимому")).clicked() {
        s.view.set_width(f, fit(ui, f, l, rs, details));
        ui.close();
    }
    if ui.button(tr("Автоматическая ширина")).clicked() {
        s.view.widths.retain(|(k, _)| *k != f);
        ui.close();
    }
    if let Some(i) = s.columns.iter().position(|k| *k == f) {
        if ui
            .add_enabled(i > 1, egui::Button::new(tr("Сразу после имени")))
            .clicked()
        {
            s.columns.remove(i);
            s.columns.insert(1, f);
            ui.close();
        }
        if ui
            .add_enabled(
                i > 0 && i + 1 < s.columns.len(),
                egui::Button::new(tr("В конец таблицы")),
            )
            .clicked()
        {
            s.columns.remove(i);
            s.columns.push(f);
            ui.close();
        }
        if ui
            .add_enabled(
                i > 0 && s.columns.len() > 2,
                egui::Button::new(tr("Оставить только имя и этот столбец")),
            )
            .clicked()
        {
            s.columns = vec![Field::Name, f];
            s.sort = f;
            s.descending = f.numeric();
            ui.close();
        }
        if ui
            .add_enabled(i > 1, egui::Button::new(tr("Сдвинуть влево")))
            .clicked()
        {
            s.columns.swap(i, i - 1);
            ui.close();
        }
        if ui
            .add_enabled(
                i > 0 && i + 1 < s.columns.len(),
                egui::Button::new(tr("Сдвинуть вправо")),
            )
            .clicked()
        {
            s.columns.swap(i, i + 1);
            ui.close();
        }
    }
    if ui
        .add_enabled(f != Field::Name, egui::Button::new(tr("Скрыть столбец")))
        .clicked()
    {
        hide(s, f);
        ui.close();
    }
}
pub fn divider(
    ui: &mut Ui,
    rect: egui::Rect,
    state: &mut TableState,
    f: Field,
    details: bool,
    l: &Listing,
    rs: &[Record],
) {
    let actual = rect.width();
    let id = ui.make_persistent_id(("proc-resize", details, f));
    let grip = egui::Rect::from_center_size(rect.right_center(), egui::vec2(9., rect.height()));
    let response = ui
        .interact(grip, id, egui::Sense::click_and_drag())
        .on_hover_cursor(egui::CursorIcon::ResizeHorizontal);
    response.widget_info(|| {
        egui::WidgetInfo::slider(
            true,
            actual.into(),
            fmt_tr("Ширина: {0}", &[f.title().to_string()]),
        )
    });
    if response.is_pointer_button_down_on() && !response.has_focus() {
        response.request_focus();
    }
    if response.dragged() {
        state.view.set_width(f, actual + response.drag_delta().x);
    }
    if response.double_clicked() {
        state.view.set_width(f, fit(ui, f, l, rs, details));
    }
    if response.has_focus() {
        ui.memory_mut(|m| {
            m.set_focus_lock_filter(
                id,
                egui::EventFilter {
                    horizontal_arrows: true,
                    ..Default::default()
                },
            )
        });
        for (k, d) in [(egui::Key::ArrowLeft, -12.), (egui::Key::ArrowRight, 12.)] {
            if ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, k)) {
                state.view.set_width(f, actual + d);
            }
        }
    }
    if response.hovered() || response.dragged() || response.has_focus() {
        ui.painter().vline(
            rect.right() - 1.,
            rect.y_range(),
            egui::Stroke::new(2.0_f32, ui.visuals().selection.stroke.color),
        );
    }
    response.on_hover_text(
        "Перетащите границу или используйте ← / →. Двойной щелчок — по содержимому.",
    );
}
