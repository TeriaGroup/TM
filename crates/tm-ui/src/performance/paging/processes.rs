use super::{Paging, Ui, bytes, egui, rate, status};
use crate::performance::workspace::ExperienceMode;
use eframe::egui::{
    Align, Align2, Color32, Layout, Margin, Rect, RichText, Stroke, StrokeKind, Vec2,
};
use std::{
    collections::{BTreeSet, HashMap},
    time::{Duration, Instant},
};
use tm_core::ProcessKey;
use tm_windows::i18n::{fmt_tr, tr};
use tm_windows::performance::{
    Snapshot,
    paging::{IoStatus, ProcessMemory, ProcessPageBreakdown},
};

const MIB: u64 = 1024 * 1024;
const MIN_SLIVER_BYTES: u64 = 64 * 1024;
const RECENT_WINDOW: Duration = Duration::from_secs(60);

const RAM_COLOR: Color32 = Color32::from_rgb(108, 162, 224);
const COMPRESSED_COLOR: Color32 = Color32::from_rgb(76, 178, 166);
const PAGEFILE_COLOR: Color32 = Color32::from_rgb(168, 128, 224);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct MemorySplit {
    pub ram: u64,
    pub standby_ram: u64,
    pub compressed: u64,
    pub pagefile: u64,
    pub reserve: u64,
    pub backed_out: u64,
    pub split_exact: bool,
    pub measured: bool,
}

pub(super) fn split_memory(
    commit: Option<u64>,
    private_ws: Option<u64>,
    breakdown: Option<ProcessPageBreakdown>,
    disk_used: Option<u64>,
    comp_orig: Option<u64>,
) -> MemorySplit {
    let Some(b) = breakdown else {
        let ram = private_ws.unwrap_or(0);
        let non_res = commit.unwrap_or(0).saturating_sub(ram);
        let both_zero = disk_used == Some(0) && comp_orig == Some(0);
        return MemorySplit {
            ram,
            standby_ram: 0,
            compressed: 0,
            pagefile: 0,
            reserve: non_res,
            backed_out: 0,
            split_exact: both_zero,
            measured: both_zero,
        };
    };

    let ram = private_ws.unwrap_or(b.active_ram);
    let standby_ram = b.standby_ram;
    let backed_out = b.backed_out;
    let (compressed, pagefile, split_exact) = if backed_out == 0 {
        (0, 0, true)
    } else if disk_used == Some(0) {
        (backed_out, 0, true)
    } else if comp_orig == Some(0) {
        (0, backed_out, true)
    } else {
        match (comp_orig, disk_used) {
            (Some(c_sys), Some(d_sys)) if c_sys > 0 || d_sys > 0 => {
                let total = (c_sys as u128).saturating_add(d_sys as u128);
                let mut pf = ((backed_out as u128) * (d_sys as u128) / total) as u64;
                if pf > d_sys {
                    pf = d_sys;
                }
                if pf > backed_out {
                    pf = backed_out;
                }
                let mut comp = backed_out.saturating_sub(pf);
                if comp > c_sys {
                    let excess = comp.saturating_sub(c_sys);
                    comp = c_sys;
                    pf = pf.saturating_add(excess).min(d_sys).min(backed_out);
                }
                (comp, pf, false)
            }
            (Some(c_sys), None) if c_sys > 0 => (backed_out.min(c_sys), 0, false),
            (None, Some(d_sys)) if d_sys > 0 => (0, backed_out.min(d_sys), false),
            _ => (0, 0, false),
        }
    };
    let reserve = match commit {
        Some(c) => c.saturating_sub(ram.saturating_add(standby_ram).saturating_add(backed_out)),
        None => b.reserve,
    };
    MemorySplit {
        ram,
        standby_ram,
        compressed,
        pagefile,
        reserve,
        backed_out,
        split_exact,
        measured: true,
    }
}

fn system_comp_orig(p: &Paging) -> Option<u64> {
    p.compression.map(|s| s.original_bytes).or(p.compressed_ram)
}

fn format_split_value(value: u64, exact: bool) -> String {
    if value == 0 {
        return bytes(Some(0));
    }
    if exact {
        bytes(Some(value))
    } else {
        format!("~{}", bytes(Some(value)))
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) struct RecentIo {
    pub last_seen: Instant,
    pub last_read: f64,
    pub last_write: f64,
    pub total_read: f64,
    pub total_write: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ProcessPagingStatus {
    SwappingBoth,
    WritingOut,
    ReadingIn,
    RecentBurst { age_s: u64, wrote: bool },
    InPagefile,
    CompressedInRam,
    EmptyReserve,
    ReserveOrCompressed,
    MostlyInRam,
}

impl ProcessPagingStatus {
    fn rank(self) -> u8 {
        match self {
            Self::SwappingBoth => 7,
            Self::WritingOut => 6,
            Self::ReadingIn => 5,
            Self::RecentBurst { .. } => 4,
            Self::InPagefile => 3,
            Self::CompressedInRam => 2,
            Self::EmptyReserve | Self::ReserveOrCompressed => 1,
            Self::MostlyInRam => 0,
        }
    }

    fn label(self) -> String {
        match self {
            Self::SwappingBoth => tr("⇅ Обмен с диском").to_owned(),
            Self::WritingOut => tr("↑ Выгружается в подкачку").to_owned(),
            Self::ReadingIn => tr("↓ Читает из подкачки").to_owned(),
            Self::RecentBurst { age_s, wrote: true } => {
                fmt_tr("Недавно выгружался ({0} с)", &[age_s.to_string()])
            }
            Self::RecentBurst {
                age_s,
                wrote: false,
            } => fmt_tr("Недавно читал ({0} с)", &[age_s.to_string()]),
            Self::InPagefile => tr("В подкачке").to_owned(),
            Self::CompressedInRam => tr("Сжато в ОЗУ").to_owned(),
            Self::EmptyReserve => tr("Пустой резерв").to_owned(),
            Self::ReserveOrCompressed => tr("Резерв / сжато").to_owned(),
            Self::MostlyInRam => tr("В ОЗУ").to_owned(),
        }
    }

    fn short_label(self) -> String {
        match self {
            Self::SwappingBoth => tr("⇅ Обмен").to_owned(),
            Self::WritingOut => tr("↑ Выгружается").to_owned(),
            Self::ReadingIn => tr("↓ Читает").to_owned(),
            Self::RecentBurst { wrote: true, .. } => tr("Недавно ↑").to_owned(),
            Self::RecentBurst { wrote: false, .. } => tr("Недавно ↓").to_owned(),
            Self::InPagefile => tr("В подкачке").to_owned(),
            Self::CompressedInRam => tr("Сжато в ОЗУ").to_owned(),
            Self::EmptyReserve => tr("Пустой резерв").to_owned(),
            Self::ReserveOrCompressed => tr("Резерв / сжато").to_owned(),
            Self::MostlyInRam => tr("В ОЗУ").to_owned(),
        }
    }

    fn color(self, ui: &Ui, palette: tm_fluent::Palette) -> Color32 {
        self.color_with(ui.visuals().warn_fg_color, palette)
    }

    fn color_with(self, warn: Color32, palette: tm_fluent::Palette) -> Color32 {
        if palette.contrast {
            return palette.ink;
        }
        match self {
            Self::SwappingBoth | Self::WritingOut => warn,
            Self::ReadingIn => palette.accent,
            Self::RecentBurst { .. } => warn.lerp_to_gamma(palette.muted, 0.3),
            Self::InPagefile => PAGEFILE_COLOR,
            Self::CompressedInRam => COMPRESSED_COLOR,
            Self::EmptyReserve | Self::ReserveOrCompressed | Self::MostlyInRam => palette.muted,
        }
    }
}

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
enum FilterMode {
    #[default]
    All,
    Compressed,
    InPagefile,
    DiskIo,
    LargeReserve,
    Large,
}

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
enum SortBy {
    #[default]
    Activity,
    Commit,
    ResidentRam,
    NonResident,
}

/// Virtual memory committed by a process minus its current resident private working set.
/// This sum combines untouched reserved commit, Windows Memory Compression in RAM, and
/// any pages written to pagefile.sys — it is NOT the byte count on disk.
pub(super) fn non_resident_commit(p: &ProcessMemory) -> Option<u64> {
    Some(p.commit?.saturating_sub(p.private_ws?))
}

fn is_memory_compression(name: &str) -> bool {
    name.eq_ignore_ascii_case("Memory Compression")
}

fn classify(
    commit: Option<u64>,
    split: MemorySplit,
    live_read: f64,
    live_write: f64,
    recent: Option<RecentIo>,
    at: Instant,
) -> ProcessPagingStatus {
    let r = live_read > 0.5;
    let w = live_write > 0.5;
    if r && w {
        return ProcessPagingStatus::SwappingBoth;
    }
    if w {
        return ProcessPagingStatus::WritingOut;
    }
    if r {
        return ProcessPagingStatus::ReadingIn;
    }
    if let Some(burst) = recent {
        let age_s = at.saturating_duration_since(burst.last_seen).as_secs();
        return ProcessPagingStatus::RecentBurst {
            age_s,
            wrote: burst.total_write > burst.total_read || burst.last_write > 0.5,
        };
    }
    if split.pagefile >= MIB && (split.pagefile >= split.compressed || split.pagefile >= 16 * MIB) {
        return ProcessPagingStatus::InPagefile;
    }
    if split.compressed >= MIB {
        return ProcessPagingStatus::CompressedInRam;
    }
    let c = commit.unwrap_or(0);
    if split.measured {
        let large_res =
            (split.reserve >= 64 * MIB && c > 0 && split.reserve as f64 / c as f64 >= 0.25)
                || split.reserve >= 256 * MIB;
        if large_res {
            return ProcessPagingStatus::EmptyReserve;
        }
    } else if let Some(c_val) = commit {
        let diff = c_val.saturating_sub(split.ram);
        if (diff >= 64 * MIB && c_val > 0 && diff as f64 / c_val as f64 >= 0.25)
            || diff >= 256 * MIB
        {
            return ProcessPagingStatus::ReserveOrCompressed;
        }
    }
    ProcessPagingStatus::MostlyInRam
}

struct AppGroup<'a> {
    key: String,
    name: String,
    members: Vec<&'a ProcessMemory>,
    total_commit: Option<u64>,
    total_private_ws: Option<u64>,
    total_non_resident: Option<u64>,
    split: MemorySplit,
    live_read: f64,
    live_write: f64,
    recent_read: f64,
    recent_write: f64,
    has_live_io: bool,
    status: ProcessPagingStatus,
}

#[derive(Default)]
pub(super) struct List {
    query: String,
    active_only: bool,
    filter: FilterMode,
    sort: SortBy,
    flat_pids: bool,
    expanded_apps: BTreeSet<String>,
    recent: HashMap<ProcessKey, RecentIo>,
}

impl List {
    pub(super) fn observe(&mut self, s: &Snapshot) {
        if s.paging.io == IoStatus::Live {
            let dt = s
                .paging
                .io_interval
                .unwrap_or(Duration::from_secs(1))
                .as_secs_f64()
                .max(0.05);
            for proc_mem in &s.paging.processes {
                if let Some(io) = proc_mem.page_io
                    && (io.read > 0.5 || io.write > 0.5)
                {
                    let entry = self.recent.entry(proc_mem.key).or_insert(RecentIo {
                        last_seen: s.at,
                        last_read: 0.0,
                        last_write: 0.0,
                        total_read: 0.0,
                        total_write: 0.0,
                    });
                    entry.last_seen = s.at;
                    entry.last_read = io.read;
                    entry.last_write = io.write;
                    entry.total_read += io.read * dt;
                    entry.total_write += io.write * dt;
                }
            }
        }
        self.recent
            .retain(|_, v| s.at.saturating_duration_since(v.last_seen) <= RECENT_WINDOW);
    }

    pub(super) fn distinct_app_count(&self, p: &Paging) -> usize {
        p.processes
            .iter()
            .filter(|r| !is_memory_compression(&r.name))
            .map(|r| r.name.to_lowercase())
            .collect::<BTreeSet<_>>()
            .len()
    }

    /// Preserves the legacy flat process matcher used by existing tests.
    #[cfg_attr(not(test), allow(dead_code))]
    fn matching<'a>(&self, p: &'a Paging) -> Vec<&'a ProcessMemory> {
        let query = self.query.trim().to_lowercase();
        p.processes
            .iter()
            .filter(|r| {
                (!self.active_only || r.page_io.is_some())
                    && (query.is_empty()
                        || r.name.to_lowercase().contains(&query)
                        || r.key.pid.to_string() == query)
            })
            .collect()
    }

    fn build_groups<'a>(&self, p: &'a Paging, at: Instant) -> Vec<AppGroup<'a>> {
        let query = self.query.trim().to_lowercase();
        let disk_used = p.totals().map(|(u, _)| u);
        let comp_orig = system_comp_orig(p);
        let mut map: HashMap<String, Vec<&'a ProcessMemory>> = HashMap::new();
        for r in &p.processes {
            // Memory Compression is shown in its own dedicated RAM KPI card.
            if is_memory_compression(&r.name) {
                continue;
            }
            if !query.is_empty()
                && !r.name.to_lowercase().contains(&query)
                && r.key.pid.to_string() != query
            {
                continue;
            }
            map.entry(r.name.to_lowercase()).or_default().push(r);
        }
        let mut groups = Vec::with_capacity(map.len());
        for (key, mut members) in map {
            let name = members[0].name.clone();
            let mut commit_sum = 0u64;
            let mut has_commit = false;
            let mut ws_sum = 0u64;
            let mut has_ws = false;
            let mut diff_sum = 0u64;
            let mut has_diff = false;
            let mut bd_sum = ProcessPageBreakdown::default();
            let mut has_bd = false;
            let mut live_read = 0.0;
            let mut live_write = 0.0;
            let mut has_live_io = false;
            let mut recent_read = 0.0;
            let mut recent_write = 0.0;
            let mut newest_burst: Option<RecentIo> = None;

            for m in &members {
                if let Some(c) = m.commit {
                    commit_sum = commit_sum.saturating_add(c);
                    has_commit = true;
                }
                if let Some(w) = m.private_ws {
                    ws_sum = ws_sum.saturating_add(w);
                    has_ws = true;
                }
                if let Some(d) = non_resident_commit(m) {
                    diff_sum = diff_sum.saturating_add(d);
                    has_diff = true;
                }
                if let Some(b) = m.breakdown {
                    bd_sum.active_ram = bd_sum.active_ram.saturating_add(b.active_ram);
                    bd_sum.standby_ram = bd_sum.standby_ram.saturating_add(b.standby_ram);
                    bd_sum.backed_out = bd_sum.backed_out.saturating_add(b.backed_out);
                    bd_sum.reserve = bd_sum.reserve.saturating_add(b.reserve);
                    has_bd = true;
                }
                if let Some(io) = m.page_io {
                    live_read += io.read;
                    live_write += io.write;
                    if io.read > 0.5 || io.write > 0.5 {
                        has_live_io = true;
                    }
                }
                if let Some(b) = self
                    .recent
                    .get(&m.key)
                    .copied()
                    .filter(|b| at.saturating_duration_since(b.last_seen) <= RECENT_WINDOW)
                {
                    recent_read += b.total_read;
                    recent_write += b.total_write;
                    if newest_burst.is_none_or(|prev| b.last_seen > prev.last_seen) {
                        newest_burst = Some(b);
                    }
                }
            }
            let total_commit = has_commit.then_some(commit_sum);
            let total_private_ws = has_ws.then_some(ws_sum);
            let total_non_resident = has_diff.then_some(diff_sum);
            let split = split_memory(
                total_commit,
                total_private_ws,
                has_bd.then_some(bd_sum),
                disk_used,
                comp_orig,
            );
            let status = classify(total_commit, split, live_read, live_write, newest_burst, at);

            members.sort_unstable_by(|a, b| {
                let io = |m: &ProcessMemory| m.page_io.map_or(0.0, |v| v.read + v.write);
                let bo = |m: &ProcessMemory| m.breakdown.map_or(0, |v| v.backed_out);
                io(b)
                    .total_cmp(&io(a))
                    .then(bo(b).cmp(&bo(a)))
                    .then(b.commit.cmp(&a.commit))
                    .then(non_resident_commit(b).cmp(&non_resident_commit(a)))
                    .then(a.key.pid.cmp(&b.key.pid))
            });

            groups.push(AppGroup {
                key,
                name,
                members,
                total_commit,
                total_private_ws,
                total_non_resident,
                split,
                live_read,
                live_write,
                recent_read,
                recent_write,
                has_live_io,
                status,
            });
        }
        groups
    }

    fn apply_filter_and_sort_groups<'a>(&self, groups: &mut Vec<AppGroup<'a>>) {
        groups.retain(|g| match self.filter {
            FilterMode::All => true,
            FilterMode::Compressed => g.split.compressed >= MIN_SLIVER_BYTES,
            FilterMode::InPagefile => g.split.pagefile >= MIN_SLIVER_BYTES || g.has_live_io,
            FilterMode::DiskIo => {
                g.has_live_io || matches!(g.status, ProcessPagingStatus::RecentBurst { .. })
            }
            FilterMode::LargeReserve => {
                matches!(
                    g.status,
                    ProcessPagingStatus::EmptyReserve | ProcessPagingStatus::ReserveOrCompressed
                ) || g.split.reserve >= 64 * MIB
            }
            FilterMode::Large => g.total_commit.is_some_and(|v| v >= 256 * MIB),
        });
        groups.sort_unstable_by(|a, b| match self.sort {
            SortBy::Activity => b
                .status
                .rank()
                .cmp(&a.status.rank())
                .then((b.live_read + b.live_write).total_cmp(&(a.live_read + a.live_write)))
                .then(b.split.backed_out.cmp(&a.split.backed_out))
                .then((b.recent_read + b.recent_write).total_cmp(&(a.recent_read + a.recent_write)))
                .then(b.total_non_resident.cmp(&a.total_non_resident))
                .then(b.total_commit.cmp(&a.total_commit)),
            SortBy::Commit => b
                .total_commit
                .cmp(&a.total_commit)
                .then(b.total_non_resident.cmp(&a.total_non_resident)),
            SortBy::ResidentRam => b
                .total_private_ws
                .cmp(&a.total_private_ws)
                .then(b.total_commit.cmp(&a.total_commit)),
            SortBy::NonResident => b
                .total_non_resident
                .cmp(&a.total_non_resident)
                .then(b.total_commit.cmp(&a.total_commit)),
        });
    }

    pub(super) fn show_top_preview(
        &mut self,
        ui: &mut Ui,
        p: &Paging,
        at: Instant,
        max_rows: usize,
        open_all: &mut bool,
    ) {
        let palette = tm_fluent::Palette::get(ui.ctx());
        let saved_query = std::mem::take(&mut self.query);
        let saved_filter = self.filter;
        let saved_sort = self.sort;
        self.filter = FilterMode::All;
        self.sort = SortBy::Activity;
        let mut groups = self.build_groups(p, at);
        self.apply_filter_and_sort_groups(&mut groups);
        let total_apps = groups.len();
        groups.truncate(max_rows);
        self.query = saved_query;
        self.filter = saved_filter;
        self.sort = saved_sort;
        let disk_used = p.totals().map(|(u, _)| u);

        egui::Frame::new()
            .fill(palette.surface)
            .stroke(Stroke::new(1.0_f32, palette.border))
            .corner_radius(6.0)
            .inner_margin(Margin::symmetric(12, 10))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui
                            .button(fmt_tr("Все приложения ({0}) →", &[total_apps.to_string()]))
                            .clicked()
                        {
                            *open_all = true;
                        }
                        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                            ui.strong(tr("Приложения: ОЗУ, выделенный резерв и подкачка"));
                        });
                    });
                });
                let reality = match (disk_used, p.compression, p.compressed_ram) {
                    (Some(u), Some(st), _) => fmt_tr(
                        "На диске в pagefile.sys: {0} · Сжато в ОЗУ: {1} (в {2} ОЗУ). Ниже — память в ОЗУ и выделенный резерв (Commit) каждого приложения.",
                        &[
                            bytes(Some(u)),
                            bytes(Some(st.original_bytes)),
                            bytes(Some(st.ram_used)),
                        ],
                    ),
                    (Some(u), None, Some(comp)) => fmt_tr(
                        "На диске в pagefile.sys занято {0}, сжато в ОЗУ — {1}. Ниже — память в ОЗУ и выделенный резерв (Commit), а не объём на диске.",
                        &[bytes(Some(u)), bytes(Some(comp))],
                    ),
                    (Some(u), None, None) => fmt_tr(
                        "На диске в pagefile.sys занято {0}. Ниже — память в ОЗУ и выделенный резерв (Commit), а не объём на диске.",
                        &[bytes(Some(u))],
                    ),
                    _ => tr(
                        "Ниже — память в ОЗУ и выделенный резерв (Commit), а не объём на диске.",
                    )
                    .to_owned(),
                };
                ui.label(RichText::new(reality).small().weak());
                ui.add_space(5.0);

                if groups.is_empty() {
                    ui.weak(tr("Windows не вернула список процессов."));
                    return;
                }

                paint_legend_inline(ui, palette);
                ui.add_space(3.0);

                let wide = ui.available_width() >= 620.0;
                if wide {
                    paint_group_header(ui, palette);
                }
                for (i, g) in groups.iter().enumerate() {
                    if i > 0 {
                        ui.painter().hline(
                            ui.available_rect_before_wrap().x_range(),
                            ui.cursor().top(),
                            Stroke::new(1.0_f32, palette.border.gamma_multiply(0.45)),
                        );
                    }
                    let count_suffix = if g.members.len() > 1 {
                        format!(" ({})", g.members.len())
                    } else {
                        String::new()
                    };
                    let title = format!("{}{}", g.name, count_suffix);
                    let row_h = if wide { 31.0 } else { 50.0 };
                    let (rect, resp) = ui.allocate_exact_size(
                        Vec2::new(ui.available_width(), row_h),
                        egui::Sense::hover(),
                    );
                    if resp.hovered() {
                        ui.painter().rect_filled(
                            rect,
                            4.0,
                            ui.visuals().widgets.hovered.weak_bg_fill,
                        );
                    }
                    paint_preview_row(ui, rect, &title, g, wide, palette, None);
                    resp.on_hover_ui(|ui| show_group_tooltip(ui, g, disk_used, p));
                }
            });
    }

    pub fn show(&mut self, ui: &mut Ui, p: &Paging, at: Instant, mode: ExperienceMode) {
        let expert = mode == ExperienceMode::Expert;
        let palette = tm_fluent::Palette::get(ui.ctx());
        let disk_used = p.totals().map(|(u, _)| u);

        egui::Frame::new()
            .fill(palette.surface)
            .stroke(Stroke::new(1.0_f32, palette.border))
            .corner_radius(6.0)
            .inner_margin(Margin::symmetric(12, 10))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.strong(tr("Приложения и процессы"));
                    if let Some((used, size)) = p.totals() {
                        ui.weak("·");
                        ui.label(
                            RichText::new(fmt_tr(
                                "pagefile.sys: {0} из {1}",
                                &[bytes(Some(used)), bytes(Some(size))],
                            ))
                            .small()
                            .weak(),
                        );
                    }
                    if let Some(st) = p.compression {
                        ui.weak("·");
                        ui.label(
                            RichText::new(fmt_tr(
                                "Сжато в ОЗУ: {0} → {1}",
                                &[bytes(Some(st.original_bytes)), bytes(Some(st.ram_used))],
                            ))
                            .small()
                            .weak(),
                        );
                    } else if let Some(comp) = p.compressed_ram {
                        ui.weak("·");
                        ui.label(
                            RichText::new(fmt_tr(
                                "Сжато в ОЗУ: {0}",
                                &[bytes(Some(comp))],
                            ))
                            .small()
                            .weak(),
                        );
                    }
                });
                ui.label(
                    RichText::new(tr(
                        "Разница «Выделено − В ОЗУ» объединяет пустой резерв (Commit), сжатые страницы в ОЗУ и возможную выгрузку в pagefile.sys — она НЕ равна объёму на диске. Точный обмен с диском фиксируется через ETW.",
                    ))
                    .small()
                    .weak(),
                );
                if p.io != IoStatus::Live {
                    ui.add_space(2.0);
                    ui.label(RichText::new(status(p)).small().weak());
                } else if let Some(total) = p.rates() {
                    ui.add_space(2.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            RichText::new(fmt_tr(
                                "↓ Чтение: {0}   ↑ Запись: {1}",
                                &[rate(Some(total.read)), rate(Some(total.write))],
                            ))
                            .small()
                            .strong(),
                        );
                        if expert && let Some(rest) = p.unattributed(total) {
                            ui.label(
                                RichText::new(fmt_tr(
                                    "· Без подтверждённого инициатора (вкл. System): ↓ {0}, ↑ {1}",
                                    &[rate(Some(rest.read)), rate(Some(rest.write))],
                                ))
                                .small()
                                .weak(),
                            );
                        }
                    });
                }

                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    let id = ui.make_persistent_id("paging-process-search");
                    tm_fluent::search_field(
                        ui,
                        id,
                        &mut self.query,
                        "Имя процесса или PID",
                        |ui, input| {
                            ui.add(
                                input
                                    .hint_text(tr("Имя процесса или PID"))
                                    .desired_width(210.0),
                            )
                        },
                    );
                    ui.selectable_value(&mut self.flat_pids, false, tr("По приложениям"));
                    ui.selectable_value(&mut self.flat_pids, true, tr("По PID"));
                    egui::ComboBox::from_id_salt("paging-sort")
                        .selected_text(match self.sort {
                            SortBy::Activity => tr("Сорт.: активность"),
                            SortBy::Commit => tr("Сорт.: выделено"),
                            SortBy::ResidentRam => tr("Сорт.: в ОЗУ"),
                            SortBy::NonResident => tr("Сорт.: резерв/сжато"),
                        })
                        .show_ui(ui, |ui| {
                            ui.selectable_value(
                                &mut self.sort,
                                SortBy::Activity,
                                tr("По активности подкачки"),
                            );
                            ui.selectable_value(
                                &mut self.sort,
                                SortBy::Commit,
                                tr("По выделенной памяти"),
                            );
                            ui.selectable_value(
                                &mut self.sort,
                                SortBy::ResidentRam,
                                tr("По памяти в ОЗУ"),
                            );
                            ui.selectable_value(
                                &mut self.sort,
                                SortBy::NonResident,
                                tr("По разнице (резерв/сжато)"),
                            );
                        });
                });
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    for (mode_val, label) in [
                        (FilterMode::All, "Все"),
                        (FilterMode::Compressed, "Сжато в ОЗУ"),
                        (FilterMode::InPagefile, "В подкачке"),
                        (FilterMode::DiskIo, "Обмен pagefile (ETW)"),
                        (FilterMode::LargeReserve, "Большой резерв"),
                        (FilterMode::Large, "Крупные (≥ 256 МиБ)"),
                    ] {
                        if ui
                            .selectable_label(self.filter == mode_val, tr(label))
                            .clicked()
                        {
                            self.filter = mode_val;
                        }
                    }
                });
                ui.add_space(4.0);
                paint_legend_inline(ui, palette);
            });

        ui.add_space(6.0);

        if self.flat_pids {
            self.show_flat_table(ui, p, at, palette);
        } else {
            self.show_grouped_list(ui, p, at, palette, disk_used);
        }

        ui.add_space(6.0);
        egui::CollapsingHeader::new(tr(
            "Почему разница «Выделено − В ОЗУ» больше, чем файл подкачки?",
        ))
        .id_salt("paging-proc-legend")
        .show(ui, |ui| {
            ui.label(tr(
                "Когда программа запрашивает память (Commit), Windows сначала просто обещает её — без записи на диск. Часть неактивных данных также сжимается прямо в оперативной памяти (Memory Compression) и тоже не попадает в pagefile.sys.",
            ));
            ui.label(tr(
                "У Windows нет открытого счётчика, который распределял бы каждый занятый байт pagefile.sys по PID. Поэтому TM отдельно показывает реальный объём файла на диске, объём сжатой ОЗУ и подтверждённые обращения к pagefile.sys (ETW).",
            ));
        });
    }

    fn show_grouped_list(
        &mut self,
        ui: &mut Ui,
        p: &Paging,
        at: Instant,
        palette: tm_fluent::Palette,
        disk_used: Option<u64>,
    ) {
        let mut groups = self.build_groups(p, at);
        self.apply_filter_and_sort_groups(&mut groups);
        let total_distinct = self.distinct_app_count(p);

        ui.weak(fmt_tr(
            "Показано приложений: {0} из {1}. Нажмите на группу, чтобы раскрыть её процессы (PID).",
            &[groups.len().to_string(), total_distinct.to_string()],
        ));
        ui.add_space(4.0);

        if groups.is_empty() {
            ui.label(if p.processes.is_empty() {
                tr("Windows не вернула список процессов.")
            } else if !self.query.trim().is_empty() {
                tr("По этому запросу процессов нет.")
            } else {
                tr("Нет приложений, подходящих под выбранный фильтр.")
            });
            return;
        }

        let wide = ui.available_width() >= 680.0;
        let mut toggle_key: Option<String> = None;

        egui::Frame::new()
            .fill(palette.surface)
            .stroke(Stroke::new(1.0_f32, palette.border))
            .corner_radius(6.0)
            .inner_margin(Margin::symmetric(10, 6))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                if wide {
                    paint_group_header(ui, palette);
                }

                for (idx, g) in groups.iter().enumerate() {
                    if idx > 0 {
                        ui.painter().hline(
                            ui.available_rect_before_wrap().x_range(),
                            ui.cursor().top(),
                            Stroke::new(1.0_f32, palette.border.gamma_multiply(0.4)),
                        );
                    }
                    let expandable = g.members.len() > 1;
                    let expanded = expandable && self.expanded_apps.contains(&g.key);
                    let title = if expandable {
                        format!("{} ({})", g.name, g.members.len())
                    } else {
                        format!("{} · PID {}", g.name, g.members[0].key.pid)
                    };
                    let row_h = if wide { 31.0 } else { 54.0 };
                    let (rect, resp) = ui.allocate_exact_size(
                        Vec2::new(ui.available_width(), row_h),
                        if expandable {
                            egui::Sense::click()
                        } else {
                            egui::Sense::hover()
                        },
                    );
                    if resp.hovered() {
                        ui.painter().rect_filled(
                            rect,
                            4.0,
                            ui.visuals().widgets.hovered.weak_bg_fill,
                        );
                    }
                    if expandable && resp.clicked() {
                        toggle_key = Some(g.key.clone());
                    }
                    let expand_icon = expandable.then_some(expanded);
                    paint_preview_row(ui, rect, &title, g, wide, palette, expand_icon);
                    resp.on_hover_ui(|ui| show_group_tooltip(ui, g, disk_used, p));

                    if expanded {
                        for m in &g.members {
                            let sub_h = if wide { 27.0 } else { 42.0 };
                            let (sub_rect, _) = ui.allocate_exact_size(
                                Vec2::new(ui.available_width(), sub_h),
                                egui::Sense::hover(),
                            );
                            if !palette.contrast {
                                ui.painter().rect_filled(
                                    sub_rect,
                                    3.0,
                                    palette.control.gamma_multiply(0.35),
                                );
                            }
                            let m_live_r = m.page_io.map_or(0.0, |v| v.read);
                            let m_live_w = m.page_io.map_or(0.0, |v| v.write);
                            let m_burst = self.recent.get(&m.key).copied().filter(|b| {
                                at.saturating_duration_since(b.last_seen) <= RECENT_WINDOW
                            });
                            let m_split = split_memory(
                                m.commit,
                                m.private_ws,
                                m.breakdown,
                                disk_used,
                                system_comp_orig(p),
                            );
                            let m_status =
                                classify(m.commit, m_split, m_live_r, m_live_w, m_burst, at);
                            let temp = AppGroup {
                                key: g.key.clone(),
                                name: format!("PID {}", m.key.pid),
                                members: vec![m],
                                total_commit: m.commit,
                                total_private_ws: m.private_ws,
                                total_non_resident: non_resident_commit(m),
                                split: m_split,
                                live_read: m_live_r,
                                live_write: m_live_w,
                                recent_read: m_burst.map_or(0.0, |b| b.total_read),
                                recent_write: m_burst.map_or(0.0, |b| b.total_write),
                                has_live_io: m_live_r > 0.5 || m_live_w > 0.5,
                                status: m_status,
                            };
                            let label = format!("PID {}", m.key.pid);
                            paint_preview_row(ui, sub_rect, &label, &temp, wide, palette, None);
                        }
                    }
                }
            });

        if let Some(key) = toggle_key
            && !self.expanded_apps.remove(&key)
        {
            self.expanded_apps.insert(key);
        }
    }

    fn show_flat_table(
        &mut self,
        ui: &mut Ui,
        p: &Paging,
        at: Instant,
        palette: tm_fluent::Palette,
    ) {
        let query = self.query.trim().to_lowercase();
        let disk_used = p.totals().map(|(u, _)| u);
        let comp_orig = system_comp_orig(p);
        let mut rows: Vec<_> = p
            .processes
            .iter()
            .filter_map(|r| {
                if !query.is_empty()
                    && !r.name.to_lowercase().contains(&query)
                    && r.key.pid.to_string() != query
                {
                    return None;
                }
                let live_r = r.page_io.map_or(0.0, |v| v.read);
                let live_w = r.page_io.map_or(0.0, |v| v.write);
                let burst = self
                    .recent
                    .get(&r.key)
                    .copied()
                    .filter(|b| at.saturating_duration_since(b.last_seen) <= RECENT_WINDOW);
                let sp = split_memory(r.commit, r.private_ws, r.breakdown, disk_used, comp_orig);
                let st = classify(r.commit, sp, live_r, live_w, burst, at);
                let keep = match self.filter {
                    FilterMode::All => true,
                    FilterMode::Compressed => sp.compressed >= MIN_SLIVER_BYTES,
                    FilterMode::InPagefile => {
                        sp.pagefile >= MIN_SLIVER_BYTES || live_r > 0.5 || live_w > 0.5
                    }
                    FilterMode::DiskIo => {
                        live_r > 0.5
                            || live_w > 0.5
                            || matches!(st, ProcessPagingStatus::RecentBurst { .. })
                    }
                    FilterMode::LargeReserve => {
                        matches!(
                            st,
                            ProcessPagingStatus::EmptyReserve
                                | ProcessPagingStatus::ReserveOrCompressed
                        ) || sp.reserve >= 64 * MIB
                    }
                    FilterMode::Large => r.commit.is_some_and(|v| v >= 256 * MIB),
                };
                keep.then_some((r, sp, st, live_r, live_w))
            })
            .collect();

        rows.sort_unstable_by(|a, b| match self.sort {
            SortBy::Activity => {
                b.2.rank()
                    .cmp(&a.2.rank())
                    .then((b.3 + b.4).total_cmp(&(a.3 + a.4)))
                    .then(b.1.backed_out.cmp(&a.1.backed_out))
                    .then(non_resident_commit(b.0).cmp(&non_resident_commit(a.0)))
                    .then(b.0.commit.cmp(&a.0.commit))
            }
            SortBy::Commit => b.0.commit.cmp(&a.0.commit),
            SortBy::ResidentRam => b.0.private_ws.cmp(&a.0.private_ws),
            SortBy::NonResident => non_resident_commit(b.0)
                .cmp(&non_resident_commit(a.0))
                .then(b.0.commit.cmp(&a.0.commit)),
        });

        ui.weak(fmt_tr(
            "Показано процессов: {0} из {1}.",
            &[rows.len().to_string(), p.processes.len().to_string()],
        ));
        ui.add_space(4.0);

        if rows.is_empty() {
            ui.label(if p.processes.is_empty() {
                tr("Windows не вернула список процессов.")
            } else {
                tr("По этому запросу процессов нет.")
            });
            return;
        }

        let wide = ui.available_width() >= 760.0;
        let line = ui.text_style_height(&egui::TextStyle::Body);
        let width = ui.available_width();
        let warn_fg = ui.visuals().warn_fg_color;
        let mut table = egui_extras::TableBuilder::new(ui)
            .id_salt("paging-process-table")
            .striped(true)
            .max_scroll_height(420.0)
            .min_scrolled_height(90.0)
            .column(egui_extras::Column::remainder().clip(true));
        if wide {
            for w in [0.14, 0.11, 0.11, 0.10, 0.10, 0.10, 0.10] {
                table = table.column(egui_extras::Column::exact((width * w).min(124.0)));
            }
        }
        table
            .header(line + 6.0, |mut h| {
                h.col(|ui| {
                    ui.strong(tr("Процесс · PID"));
                });
                if wide {
                    for title in [
                        "Статус",
                        "В ОЗУ",
                        "Выделено",
                        "Сжато",
                        "Подкачка",
                        "Чтение",
                        "Запись",
                    ] {
                        h.col(|ui| {
                            ui.strong(tr(title));
                        });
                    }
                }
            })
            .body(|b| {
                b.rows(
                    if wide { line + 8.0 } else { line * 3.0 + 16.0 },
                    rows.len(),
                    |mut row| {
                        let (r, sp, st, _, _) = rows[row.index()];
                        let color = st.color_with(warn_fg, palette);
                        let comp_txt = if sp.measured {
                            format_split_value(sp.compressed, sp.split_exact)
                        } else {
                            "—".into()
                        };
                        let pf_txt = if sp.measured {
                            format_split_value(sp.pagefile, sp.split_exact)
                        } else {
                            "—".into()
                        };
                        row.col(|ui| {
                            let title = format!("{} · {}", r.name, r.key.pid);
                            ui.add(egui::Label::new(&title).truncate())
                                .on_hover_text(&title);
                            if !wide {
                                ui.small(format!(
                                    "{} · {}: {} / {}",
                                    st.label(),
                                    tr("В ОЗУ / Выделено"),
                                    bytes(r.private_ws),
                                    bytes(r.commit)
                                ));
                                ui.small(format!(
                                    "{}: {} · {}: {} · {}: {} · {}: {}",
                                    tr("Сжато"),
                                    comp_txt,
                                    tr("Подкачка"),
                                    pf_txt,
                                    tr("Чтение"),
                                    rate(r.page_io.map(|v| v.read)),
                                    tr("Запись"),
                                    rate(r.page_io.map(|v| v.write))
                                ));
                            }
                        });
                        if wide {
                            row.col(|ui| {
                                ui.label(RichText::new(st.short_label()).small().color(color))
                                    .on_hover_text(st.label());
                            });
                            for v in [
                                bytes(r.private_ws),
                                bytes(r.commit),
                                comp_txt,
                                pf_txt,
                                rate(r.page_io.map(|v| v.read)),
                                rate(r.page_io.map(|v| v.write)),
                            ] {
                                row.col(|ui| {
                                    ui.label(v);
                                });
                            }
                        }
                    },
                )
            });
    }
}

fn show_group_tooltip(ui: &mut Ui, g: &AppGroup<'_>, disk_used: Option<u64>, p: &Paging) {
    let palette = tm_fluent::Palette::get(ui.ctx());
    let ram_col = if palette.contrast {
        palette.ink
    } else {
        RAM_COLOR
    };
    let comp_col = if palette.contrast {
        palette.ink
    } else {
        COMPRESSED_COLOR
    };
    let pf_col = if palette.contrast {
        palette.ink
    } else {
        PAGEFILE_COLOR
    };
    let res_col = palette.muted;

    ui.strong(&g.name);
    if g.members.len() > 1 {
        ui.weak(fmt_tr(
            "Процессов (PID): {0}",
            &[g.members.len().to_string()],
        ));
    }
    ui.separator();
    ui.horizontal(|ui| {
        ui.colored_label(ram_col, "●");
        ui.label(fmt_tr("В ОЗУ (активно): {0}", &[bytes(Some(g.split.ram))]));
    });
    if g.split.standby_ram >= MIN_SLIVER_BYTES {
        ui.horizontal(|ui| {
            ui.colored_label(ram_col.gamma_multiply(0.65), "●");
            ui.label(fmt_tr(
                "В ОЗУ (ожидание/измен.): {0}",
                &[bytes(Some(g.split.standby_ram))],
            ));
        });
    }
    if g.split.measured {
        ui.horizontal(|ui| {
            ui.colored_label(comp_col, "●");
            ui.label(fmt_tr(
                "Сжато в ОЗУ: {0}",
                &[format_split_value(g.split.compressed, g.split.split_exact)],
            ));
        });
        ui.horizontal(|ui| {
            ui.colored_label(pf_col, "●");
            ui.label(fmt_tr(
                "В файле подкачки: {0}",
                &[format_split_value(g.split.pagefile, g.split.split_exact)],
            ));
        });
        if !g.split.split_exact && g.split.backed_out > 0 {
            ui.weak(fmt_tr(
                "Всего выгружено (сжато + pagefile.sys): {0}",
                &[bytes(Some(g.split.backed_out))],
            ));
        }
        ui.horizontal(|ui| {
            ui.colored_label(res_col, "●");
            ui.label(fmt_tr(
                "Пустой резерв (Commit): {0}",
                &[bytes(Some(g.split.reserve))],
            ));
        });
    } else {
        ui.label(fmt_tr(
            "Разница (резерв + сжатая ОЗУ + подкачка): {0}",
            &[bytes(g.total_non_resident)],
        ));
        ui.weak(tr("Карта страниц недоступна для защищённого процесса."));
    }
    ui.separator();
    ui.label(fmt_tr("Выделено (Commit): {0}", &[bytes(g.total_commit)]));
    ui.label(fmt_tr(
        "Обмен с pagefile.sys (ETW): {0}",
        &[format_io_cell(g)],
    ));
    if let (Some(used), Some(st)) = (disk_used, p.compression) {
        ui.separator();
        ui.weak(fmt_tr(
            "По всей системе: в pagefile.sys {0}; сжато в ОЗУ {1} → {2}.",
            &[
                bytes(Some(used)),
                bytes(Some(st.original_bytes)),
                bytes(Some(st.ram_used)),
            ],
        ));
    } else if let Some(used) = disk_used {
        ui.separator();
        ui.weak(fmt_tr(
            "На диске в pagefile.sys у всех программ вместе занято не более {0}.",
            &[bytes(Some(used))],
        ));
    }
}

struct Cols {
    name: Rect,
    status: Rect,
    bar: Rect,
    ratio: Rect,
    io: Rect,
}

fn column_rects(rect: Rect) -> Cols {
    let w = rect.width().max(1.0);
    let x0 = rect.left();
    let name_w = w * 0.27;
    let status_w = w * 0.17;
    let bar_w = w * 0.21;
    let ratio_w = w * 0.20;
    let io_w = (w - name_w - status_w - bar_w - ratio_w).max(62.0);
    let col = |start: f32, width: f32| {
        Rect::from_min_size(
            egui::pos2(start, rect.top()),
            Vec2::new((width - 8.0).max(1.0), rect.height()),
        )
    };
    Cols {
        name: col(x0, name_w),
        status: col(x0 + name_w, status_w),
        bar: col(x0 + name_w + status_w, bar_w),
        ratio: col(x0 + name_w + status_w + bar_w, ratio_w),
        io: Rect::from_min_size(
            egui::pos2(x0 + name_w + status_w + bar_w + ratio_w, rect.top()),
            Vec2::new(io_w, rect.height()),
        ),
    }
}

fn paint_group_header(ui: &mut Ui, palette: tm_fluent::Palette) {
    let (hdr, _) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), 20.0), egui::Sense::hover());
    let font = egui::TextStyle::Small.resolve(ui.style());
    let cols = column_rects(hdr);
    ui.painter().text(
        egui::pos2(cols.name.left(), hdr.center().y),
        Align2::LEFT_CENTER,
        tr("Приложение"),
        font.clone(),
        palette.muted,
    );
    ui.painter().text(
        egui::pos2(cols.status.left(), hdr.center().y),
        Align2::LEFT_CENTER,
        tr("Статус"),
        font.clone(),
        palette.muted,
    );
    ui.painter().text(
        egui::pos2(cols.bar.left(), hdr.center().y),
        Align2::LEFT_CENTER,
        tr("Доля в ОЗУ"),
        font.clone(),
        palette.muted,
    );
    ui.painter().text(
        egui::pos2(cols.ratio.right(), hdr.center().y),
        Align2::RIGHT_CENTER,
        tr("В ОЗУ / Выделено"),
        font.clone(),
        palette.muted,
    );
    ui.painter().text(
        egui::pos2(cols.io.right(), hdr.center().y),
        Align2::RIGHT_CENTER,
        tr("Обмен pagefile"),
        font,
        palette.muted,
    );
    ui.painter().hline(
        hdr.x_range(),
        hdr.bottom(),
        Stroke::new(1.0_f32, palette.border),
    );
}

fn paint_legend_inline(ui: &mut Ui, palette: tm_fluent::Palette) {
    let ram_color = if palette.contrast {
        palette.ink
    } else {
        RAM_COLOR
    };
    let comp_color = if palette.contrast {
        palette.ink
    } else {
        COMPRESSED_COLOR
    };
    let pf_color = if palette.contrast {
        palette.ink
    } else {
        PAGEFILE_COLOR
    };
    let rest_color = if palette.contrast {
        palette.muted
    } else {
        palette.border.gamma_multiply(0.85)
    };
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        for (color, text) in [
            (ram_color, tr("В ОЗУ")),
            (comp_color, tr("Сжато в ОЗУ")),
            (pf_color, tr("В файле подкачки")),
            (rest_color, tr("Пустой резерв")),
        ] {
            let (sq, _) = ui.allocate_exact_size(Vec2::splat(9.0), egui::Sense::hover());
            ui.painter().rect_filled(sq, 2.0, color);
            ui.label(RichText::new(text).small().weak());
        }
    });
}

fn paint_memory_bar(
    ui: &Ui,
    rect: Rect,
    commit: Option<u64>,
    split: MemorySplit,
    palette: tm_fluent::Palette,
) {
    let bar = Rect::from_center_size(rect.center(), Vec2::new(rect.width(), 8.0));
    let track = if palette.contrast {
        palette.surface
    } else {
        palette.border.gamma_multiply(0.45)
    };
    ui.painter().rect(
        bar,
        4.0,
        track,
        if palette.contrast {
            Stroke::new(1.0_f32, palette.border)
        } else {
            Stroke::NONE
        },
        StrokeKind::Inside,
    );
    let Some(c) = commit.filter(|v| *v > 0) else {
        return;
    };
    let total_w = bar.width();
    let ram_bytes = split.ram.saturating_add(split.standby_ram);
    let comp_bytes = split.compressed;
    let pf_bytes = split.pagefile;
    let raw_w = |b: u64| total_w * (b as f64 / c as f64).clamp(0.0, 1.0) as f32;

    let mut ram_w = if ram_bytes > 0 {
        raw_w(ram_bytes).max(2.0)
    } else {
        0.0
    };
    let mut comp_w = if comp_bytes >= MIN_SLIVER_BYTES {
        raw_w(comp_bytes).max(3.0)
    } else {
        0.0
    };
    let mut pf_w = if pf_bytes >= MIN_SLIVER_BYTES {
        raw_w(pf_bytes).max(3.0)
    } else {
        0.0
    };
    let sum_w = ram_w + comp_w + pf_w;
    if sum_w > total_w && sum_w > 0.0 {
        let non_ram = comp_w + pf_w;
        if non_ram > 0.0 && total_w >= non_ram {
            ram_w = (total_w - non_ram).max(0.0);
        } else {
            let scale = total_w / sum_w;
            ram_w *= scale;
            comp_w *= scale;
            pf_w *= scale;
        }
    }

    let ram_color = if palette.contrast {
        palette.ink
    } else {
        RAM_COLOR
    };
    let comp_color = if palette.contrast {
        palette.ink.gamma_multiply(0.75)
    } else {
        COMPRESSED_COLOR
    };
    let pf_color = if palette.contrast {
        palette.muted
    } else {
        PAGEFILE_COLOR
    };

    let mut x = bar.left();
    for (seg_w, color) in [(ram_w, ram_color), (comp_w, comp_color), (pf_w, pf_color)] {
        if seg_w > 0.0 {
            let clip = Rect::from_min_size(
                egui::pos2(x, bar.top()),
                Vec2::new(seg_w.min(bar.right() - x), bar.height()),
            );
            if clip.width() > 0.0 {
                ui.painter()
                    .with_clip_rect(clip)
                    .rect_filled(bar, 4.0, color);
                x += seg_w;
            }
        }
    }
}

fn draw_clipped_text(
    ui: &Ui,
    text: &str,
    font: egui::FontId,
    color: Color32,
    rect: Rect,
    align: Align2,
) {
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_owned(), font, color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(rect.width().max(1.0));
    let galley = ui.fonts(|f| f.layout_job(job));
    let pos = match align {
        Align2::LEFT_CENTER => egui::pos2(rect.left(), rect.center().y - galley.size().y * 0.5),
        Align2::RIGHT_CENTER => egui::pos2(
            rect.right() - galley.size().x,
            rect.center().y - galley.size().y * 0.5,
        ),
        _ => egui::pos2(
            rect.center().x - galley.size().x * 0.5,
            rect.center().y - galley.size().y * 0.5,
        ),
    };
    ui.painter().galley(pos, galley, color);
}

fn format_io_cell(g: &AppGroup<'_>) -> String {
    if g.has_live_io {
        let mut parts = Vec::new();
        if g.live_read > 0.5 {
            parts.push(format!("↓ {}", rate(Some(g.live_read))));
        }
        if g.live_write > 0.5 {
            parts.push(format!("↑ {}", rate(Some(g.live_write))));
        }
        parts.join(" ")
    } else if g.recent_read > 0.5 || g.recent_write > 0.5 {
        if g.recent_write >= g.recent_read {
            format!("↑ {}", bytes(Some(g.recent_write.round() as u64)))
        } else {
            format!("↓ {}", bytes(Some(g.recent_read.round() as u64)))
        }
    } else {
        "—".to_owned()
    }
}

fn paint_chevron(ui: &Ui, center: egui::Pos2, expanded: bool, color: Color32) {
    let pts = if expanded {
        vec![
            egui::pos2(center.x - 4.0, center.y - 2.0),
            egui::pos2(center.x + 4.0, center.y - 2.0),
            egui::pos2(center.x, center.y + 3.0),
        ]
    } else {
        vec![
            egui::pos2(center.x - 2.0, center.y - 4.0),
            egui::pos2(center.x + 3.0, center.y),
            egui::pos2(center.x - 2.0, center.y + 4.0),
        ]
    };
    ui.painter()
        .add(egui::Shape::convex_polygon(pts, color, Stroke::NONE));
}

fn paint_preview_row(
    ui: &Ui,
    rect: Rect,
    title: &str,
    g: &AppGroup<'_>,
    wide: bool,
    palette: tm_fluent::Palette,
    expand_icon: Option<bool>,
) {
    let body = egui::TextStyle::Body.resolve(ui.style());
    let small = egui::TextStyle::Small.resolve(ui.style());
    let st_color = g.status.color(ui, palette);
    let st_text = g.status.short_label();
    let io_text = format_io_cell(g);
    let ratio_text = format!("{} / {}", bytes(g.total_private_ws), bytes(g.total_commit));
    let indented = expand_icon.is_some() || title.starts_with("PID ");

    if wide {
        let cols = column_rects(rect);
        let name_rect = if indented {
            if let Some(expanded) = expand_icon {
                paint_chevron(
                    ui,
                    egui::pos2(cols.name.left() + 6.0, cols.name.center().y),
                    expanded,
                    palette.muted,
                );
            }
            Rect::from_min_max(
                egui::pos2(cols.name.left() + 16.0, cols.name.top()),
                cols.name.max,
            )
        } else {
            cols.name
        };
        draw_clipped_text(
            ui,
            title,
            body.clone(),
            palette.ink,
            name_rect,
            Align2::LEFT_CENTER,
        );
        let badge_galley = ui.fonts(|f| f.layout_no_wrap(st_text.clone(), small.clone(), st_color));
        let badge_w = (badge_galley.size().x + 12.0).min(cols.status.width());
        let badge = Rect::from_min_size(
            egui::pos2(cols.status.left(), cols.status.center().y - 10.0),
            Vec2::new(badge_w, 20.0),
        );
        let badge_fill = if palette.contrast {
            palette.surface
        } else if matches!(
            g.status,
            ProcessPagingStatus::EmptyReserve
                | ProcessPagingStatus::ReserveOrCompressed
                | ProcessPagingStatus::MostlyInRam
        ) {
            palette.control
        } else {
            st_color.gamma_multiply(0.14)
        };
        ui.painter().rect_filled(badge, 10.0, badge_fill);
        draw_clipped_text(
            ui,
            &st_text,
            small.clone(),
            st_color,
            badge.shrink2(Vec2::new(5.0, 0.0)),
            Align2::CENTER_CENTER,
        );
        paint_memory_bar(ui, cols.bar, g.total_commit, g.split, palette);
        draw_clipped_text(
            ui,
            &ratio_text,
            small.clone(),
            palette.ink,
            cols.ratio,
            Align2::RIGHT_CENTER,
        );
        draw_clipped_text(
            ui,
            &io_text,
            small,
            if g.has_live_io {
                st_color
            } else {
                palette.muted
            },
            cols.io,
            Align2::RIGHT_CENTER,
        );
    } else {
        let top_rect = Rect::from_min_size(
            egui::pos2(rect.left(), rect.top() + 4.0),
            Vec2::new(rect.width() * 0.62, 18.0),
        );
        let right_rect = Rect::from_min_size(
            egui::pos2(rect.left() + rect.width() * 0.62, rect.top() + 4.0),
            Vec2::new(rect.width() * 0.38, 18.0),
        );
        draw_clipped_text(ui, title, body, palette.ink, top_rect, Align2::LEFT_CENTER);
        draw_clipped_text(
            ui,
            &st_text,
            small.clone(),
            st_color,
            right_rect,
            Align2::RIGHT_CENTER,
        );
        let bar_rect = Rect::from_min_size(
            egui::pos2(rect.left(), rect.top() + 26.0),
            Vec2::new(rect.width() * 0.42, 10.0),
        );
        paint_memory_bar(ui, bar_rect, g.total_commit, g.split, palette);
        let info_rect = Rect::from_min_size(
            egui::pos2(bar_rect.right() + 8.0, rect.top() + 23.0),
            Vec2::new((rect.right() - bar_rect.right() - 8.0).max(1.0), 16.0),
        );
        draw_clipped_text(
            ui,
            &format!("{ratio_text} · {io_text}"),
            small,
            palette.muted,
            info_rect,
            Align2::RIGHT_CENTER,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tm_windows::performance::paging::FileRate;

    fn proc_entry(
        pid: u32,
        name: &str,
        commit: Option<u64>,
        ws: Option<u64>,
        page_io: Option<FileRate>,
    ) -> ProcessMemory {
        ProcessMemory {
            key: ProcessKey {
                pid,
                created_at: Some(1),
            },
            name: name.into(),
            commit,
            private_ws: ws,
            page_io,
            breakdown: None,
        }
    }

    #[test]
    fn search_covers_all_processes_and_only_confirmed_events_count_as_activity() {
        let p = Paging {
            processes: (1..=16)
                .map(|pid| {
                    proc_entry(
                        pid,
                        &format!("Program{pid}.exe"),
                        Some(500),
                        Some(20),
                        (pid == 15).then_some(FileRate {
                            write: 4096.,
                            ..Default::default()
                        }),
                    )
                })
                .collect(),
            ..Default::default()
        };
        let mut list = List::default();
        assert_eq!(list.matching(&p).len(), 16);
        list.query = " PROGRAM1 ".into();
        assert_eq!(list.matching(&p).len(), 8);
        list.active_only = true;
        assert_eq!(list.matching(&p)[0].key.pid, 15);
        list.query = "16".into();
        assert!(list.matching(&p).is_empty());
        list.active_only = false;
        assert_eq!(list.matching(&p)[0].name, "Program16.exe");
    }

    #[test]
    fn non_resident_grouping_skips_memory_compression_and_classifies_honestly() {
        let at = Instant::now();
        let p = Paging {
            io: IoStatus::Live,
            compressed_ram: Some(1350 * MIB),
            processes: vec![
                proc_entry(1, "chrome.exe", Some(400 * MIB), Some(250 * MIB), None),
                proc_entry(
                    2,
                    "chrome.exe",
                    Some(200 * MIB),
                    Some(100 * MIB),
                    Some(FileRate {
                        write: 64.0 * 1024.0,
                        ..Default::default()
                    }),
                ),
                proc_entry(3, "idle.exe", Some(100 * MIB), Some(96 * MIB), None),
                proc_entry(4, "big.exe", Some(500 * MIB), Some(300 * MIB), None),
                proc_entry(
                    5,
                    "Memory Compression",
                    Some(3 * MIB),
                    Some(1350 * MIB),
                    None,
                ),
            ],
            ..Default::default()
        };
        assert_eq!(non_resident_commit(&p.processes[0]), Some(150 * MIB));
        let list = List::default();
        let mut groups = list.build_groups(&p, at);
        list.apply_filter_and_sort_groups(&mut groups);
        // Memory Compression is excluded from grouped apps (shown in its own KPI card).
        assert_eq!(groups.len(), 3);
        assert_eq!(groups[0].name, "chrome.exe");
        assert_eq!(groups[0].members.len(), 2);
        assert_eq!(groups[0].total_commit, Some(600 * MIB));
        assert_eq!(groups[0].total_private_ws, Some(350 * MIB));
        assert_eq!(groups[0].total_non_resident, Some(250 * MIB));
        assert_eq!(groups[0].status, ProcessPagingStatus::WritingOut);
        assert_eq!(groups[1].name, "big.exe");
        assert_eq!(groups[1].status, ProcessPagingStatus::ReserveOrCompressed);
        assert_eq!(groups[2].name, "idle.exe");
        assert_eq!(groups[2].status, ProcessPagingStatus::MostlyInRam);
    }

    #[test]
    fn split_memory_separates_compressed_pagefile_and_empty_reserve() {
        let bd = ProcessPageBreakdown {
            active_ram: 100 * MIB,
            standby_ram: 10 * MIB,
            backed_out: 40 * MIB,
            reserve: 150 * MIB,
        };
        // Exact case: pagefile.sys == 0 -> all backed_out is compressed in RAM.
        let s_comp = split_memory(
            Some(300 * MIB),
            Some(100 * MIB),
            Some(bd),
            Some(0),
            Some(60 * MIB),
        );
        assert!(s_comp.measured && s_comp.split_exact);
        assert_eq!(s_comp.compressed, 40 * MIB);
        assert_eq!(s_comp.pagefile, 0);
        assert_eq!(s_comp.reserve, 150 * MIB);
        assert_eq!(
            classify(Some(300 * MIB), s_comp, 0.0, 0.0, None, Instant::now()),
            ProcessPagingStatus::CompressedInRam
        );

        // Exact case: compression == 0 -> all backed_out is in pagefile.sys.
        let s_pf = split_memory(
            Some(300 * MIB),
            Some(100 * MIB),
            Some(bd),
            Some(80 * MIB),
            Some(0),
        );
        assert!(s_pf.measured && s_pf.split_exact);
        assert_eq!(s_pf.compressed, 0);
        assert_eq!(s_pf.pagefile, 40 * MIB);
        assert_eq!(
            classify(Some(300 * MIB), s_pf, 0.0, 0.0, None, Instant::now()),
            ProcessPagingStatus::InPagefile
        );

        // Both active: proportional capped split marked as approximate (!split_exact).
        let s_mix = split_memory(
            Some(300 * MIB),
            Some(100 * MIB),
            Some(bd),
            Some(10 * MIB),
            Some(30 * MIB),
        );
        assert!(s_mix.measured && !s_mix.split_exact);
        assert_eq!(s_mix.compressed, 30 * MIB);
        assert_eq!(s_mix.pagefile, 10 * MIB);

        // Measured zero backed_out with big reserve -> EmptyReserve.
        let s_res = split_memory(
            Some(500 * MIB),
            Some(100 * MIB),
            Some(ProcessPageBreakdown {
                active_ram: 100 * MIB,
                standby_ram: 0,
                backed_out: 0,
                reserve: 400 * MIB,
            }),
            Some(10 * MIB),
            Some(20 * MIB),
        );
        assert!(s_res.measured && s_res.split_exact);
        assert_eq!(
            classify(Some(500 * MIB), s_res, 0.0, 0.0, None, Instant::now()),
            ProcessPagingStatus::EmptyReserve
        );

        // Unmeasured protected process never fabricates compressed/pagefile segments.
        let s_unm = split_memory(
            Some(500 * MIB),
            Some(100 * MIB),
            None,
            Some(10 * MIB),
            Some(20 * MIB),
        );
        assert!(!s_unm.measured);
        assert_eq!(s_unm.compressed, 0);
        assert_eq!(s_unm.pagefile, 0);
        assert_eq!(
            classify(Some(500 * MIB), s_unm, 0.0, 0.0, None, Instant::now()),
            ProcessPagingStatus::ReserveOrCompressed
        );
    }

    #[test]
    fn recent_etw_burst_tracker_persists_for_60s_then_expires() {
        let base = Instant::now();
        let mut list = List::default();
        let snap = |secs: u64, write: f64| Snapshot {
            paging: Paging {
                io: IoStatus::Live,
                io_interval: Some(Duration::from_secs(2)),
                processes: vec![proc_entry(
                    42,
                    "app.exe",
                    Some(100 * MIB),
                    Some(95 * MIB),
                    (write > 0.0).then_some(FileRate {
                        write,
                        ..Default::default()
                    }),
                )],
                ..Default::default()
            },
            at: base + Duration::from_secs(secs),
            cpu_percent: None,
            memory_percent: None,
            disk_percent: None,
            network_percent: None,
            resources: vec![],
            accelerators: Default::default(),
        };

        let s0 = snap(0, 8192.0);
        list.observe(&s0);
        let s30 = snap(30, 0.0);
        list.observe(&s30);
        let groups30 = list.build_groups(&s30.paging, s30.at);
        assert!(matches!(
            groups30[0].status,
            ProcessPagingStatus::RecentBurst {
                age_s: 30,
                wrote: true
            }
        ));
        assert!((groups30[0].recent_write - 16384.0).abs() < 1.0);

        let s61 = snap(61, 0.0);
        list.observe(&s61);
        let groups61 = list.build_groups(&s61.paging, s61.at);
        assert_eq!(groups61[0].status, ProcessPagingStatus::MostlyInRam);
    }
}
