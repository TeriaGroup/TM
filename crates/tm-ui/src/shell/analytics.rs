use super::rows::Listing;
use crate::measures::{Dimension, Metric};
use eframe::egui::{self, Context, Id};
use std::{
    collections::BTreeMap,
    rc::{Rc, Weak},
};
use tm_windows::details::Record;
use tm_windows::i18n::{fmt_tr, tr};

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub(super) enum Stat {
    #[default]
    Sum,
    Min,
    Max,
    Mean,
    Median,
    P90,
    Spread,
    Count,
    Missing,
    Coverage,
    Share,
}
impl Stat {
    const ALL: &'static [Self] = &[
        Self::Sum,
        Self::Min,
        Self::Max,
        Self::Mean,
        Self::Median,
        Self::P90,
        Self::Spread,
        Self::Count,
        Self::Missing,
        Self::Coverage,
        Self::Share,
    ];
    fn label(self) -> &'static str {
        match self {
            Self::Sum => "Сумма показаний",
            Self::Min => "Минимум",
            Self::Max => "Максимум",
            Self::Mean => "Среднее",
            Self::Median => "Медиана",
            Self::P90 => "90-й процентиль",
            Self::Spread => "Размах",
            Self::Count => "Процессов",
            Self::Missing => "Без показаний",
            Self::Coverage => "Покрытие замерами",
            Self::Share => "Доля измеренной суммы",
        }
    }
}
pub(super) struct Bucket {
    pub name: Option<String>,
    search: String,
    pub count: usize,
    pub known: usize,
    sum: f64,
    lo: f64,
    hi: f64,
    median: f64,
    p90: f64,
}
impl Bucket {
    pub fn value(&self, stat: Stat, total: f64) -> Option<f64> {
        Some(match stat {
            Stat::Count => self.count as f64,
            Stat::Missing => (self.count - self.known) as f64,
            Stat::Coverage => 100. * self.known as f64 / self.count as f64,
            _ if self.known == 0 => return None,
            Stat::Sum => self.sum,
            Stat::Min => self.lo,
            Stat::Max => self.hi,
            Stat::Mean => self.sum / self.known as f64,
            Stat::Median => self.median,
            Stat::P90 => self.p90,
            Stat::Spread => self.hi - self.lo,
            Stat::Share if total > 0. => 100. * self.sum / total,
            Stat::Share => return None,
        })
    }
}
pub(super) fn buckets(
    records: &[Record],
    indices: &[usize],
    dim: Dimension,
    metric: Metric,
) -> (Vec<Bucket>, f64) {
    let mut groups = BTreeMap::new();
    for &i in indices {
        let r = &records[i];
        let name = dim.get(r);
        let key = name.as_ref().map(|x| x.to_lowercase());
        let (_, n, samples) = groups
            .entry(key)
            .or_insert_with(|| (name.map(|v| v.into_owned()), 0usize, Vec::new()));
        *n += 1;
        if let Some(v) = metric.read(r) {
            samples.push(v.value());
        }
    }
    let mut total = 0.;
    let rows = groups
        .into_iter()
        .map(|(search, (name, count, mut samples))| {
            samples.sort_unstable_by(f64::total_cmp);
            let n = samples.len();
            let sum = samples.iter().sum::<f64>();
            total += sum;
            let median = if n == 0 {
                0.
            } else {
                samples[(n - 1) / 2] * 0.5 + samples[n / 2] * 0.5
            };
            Bucket {
                name,
                search: search.unwrap_or_else(|| "нет данных".into()),
                count,
                known: n,
                sum,
                lo: samples.first().copied().unwrap_or_default(),
                hi: samples.last().copied().unwrap_or_default(),
                median,
                p90: if n == 0 {
                    0.
                } else {
                    samples[n.saturating_mul(9).div_ceil(10) - 1]
                },
            }
        })
        .collect();
    (rows, total)
}
pub(super) struct Panel {
    pub open: bool,
    dim: Dimension,
    metric: Metric,
    stat: Stat,
    ascending: bool,
    needle: String,
    measured_only: bool,
    basis: Weak<Listing>,
    built: Option<(Dimension, Metric)>,
    rows: Vec<Bucket>,
    total: f64,
    visible: Vec<usize>,
    order: Option<(Stat, bool, bool, String)>,
}
impl Default for Panel {
    fn default() -> Self {
        Self {
            open: false,
            dim: Dimension::Image,
            metric: Metric::Ram,
            stat: Stat::Sum,
            ascending: false,
            needle: String::new(),
            measured_only: false,
            basis: Weak::new(),
            built: None,
            rows: Vec::new(),
            total: 0.,
            visible: Vec::new(),
            order: None,
        }
    }
}
impl Panel {
    fn update(&mut self, l: &Rc<Listing>, rs: &[Record]) {
        if self.built != Some((self.dim, self.metric)) || !self.basis.ptr_eq(&Rc::downgrade(l)) {
            (self.rows, self.total) = buckets(rs, &l.source, self.dim, self.metric);
            self.basis = Rc::downgrade(l);
            self.built = Some((self.dim, self.metric));
            self.order = None;
        }
        if self.order.as_ref().is_some_and(|(s, a, m, q)| {
            (*s, *a, *m) == (self.stat, self.ascending, self.measured_only) && q == &self.needle
        }) {
            return;
        }
        let q = self.needle.trim().to_lowercase();
        self.visible = (0..self.rows.len())
            .filter(|&i| {
                let r = &self.rows[i];
                (!self.measured_only || r.known > 0) && r.search.contains(&q)
            })
            .collect();
        self.visible.sort_unstable_by(|&a, &b| {
            let (l, r) = (&self.rows[a], &self.rows[b]);
            match (
                l.value(self.stat, self.total),
                r.value(self.stat, self.total),
            ) {
                (Some(x), Some(y)) => (if self.ascending {
                    x.total_cmp(&y)
                } else {
                    y.total_cmp(&x)
                })
                .then_with(|| l.search.cmp(&r.search)),
                (None, None) => l.search.cmp(&r.search),
                (Some(_), None) => std::cmp::Ordering::Less,
                _ => std::cmp::Ordering::Greater,
            }
        });
        self.order = Some((
            self.stat,
            self.ascending,
            self.measured_only,
            self.needle.clone(),
        ));
    }
    fn value(&self, r: &Bucket) -> String {
        r.value(self.stat, self.total).map_or_else(
            || "—".into(),
            |n| match self.stat {
                Stat::Count | Stat::Missing => format!("{n:.0}"),
                Stat::Coverage | Stat::Share => format!("{n:.1} %").replace('.', ","),
                _ => self.metric.scale().format(n),
            },
        )
    }
    fn export(&self, csv: bool) -> String {
        let mut s = String::new();
        let mut write = |cells: [String; 4]| {
            if csv {
                crate::export::csv_line(&mut s, cells)
            } else {
                crate::export::tsv_line(&mut s, cells)
            }
        };
        write([
            self.dim.title().into(),
            format!("{} · {}", self.metric.title(), self.stat.label()),
            "С показаниями".into(),
            "Процессов".into(),
        ]);
        for &i in &self.visible {
            let r = &self.rows[i];
            write([
                r.name.clone().unwrap_or_else(|| "Нет данных".into()),
                self.value(r),
                r.known.to_string(),
                r.count.to_string(),
            ]);
        }
        s
    }
    pub fn show(&mut self, ctx: &Context, l: &Rc<Listing>, rs: &[Record]) -> Option<String> {
        if !self.open {
            return None;
        }
        let mut close = false;
        let mut drill = None;
        let modal=egui::Modal::new(Id::new("tm-selection-analytics")).show(ctx,|ui|{
            ui.set_width((ctx.screen_rect().width()-50.).clamp(200.,720.));
            ui.horizontal_wrapped(|ui|{ui.heading(tr("Сводка выборки"));close=ui.button("Закрыть").clicked();});
            ui.horizontal_wrapped(|ui|{
                egui::ComboBox::from_label("Группировка").selected_text(self.dim.title()).show_ui(ui,|ui|for &d in Dimension::ALL {ui.selectable_value(&mut self.dim,d,d.title());});
                egui::ComboBox::from_label("Показатель").selected_text(self.metric.title()).show_ui(ui,|ui|for &m in Metric::ALL{ui.selectable_value(&mut self.metric,m,m.title());});
                egui::ComboBox::from_label("Расчёт").selected_text(self.stat.label()).show_ui(ui,|ui|for &s in Stat::ALL{ui.selectable_value(&mut self.stat,s,s.label());});
            });
            ui.horizontal_wrapped(|ui|{
                tm_fluent::search_field(ui,Id::new("tm-analytics-search"),&mut self.needle,"Найти группу",|ui,f|ui.add(f.hint_text("Найти группу").desired_width(175.)));
                ui.checkbox(&mut self.ascending,tr("По возрастанию"));ui.checkbox(&mut self.measured_only,tr("Только с замерами"));
            });
            self.update(l,rs);
            ui.horizontal_wrapped(|ui|{
                ui.small(fmt_tr("Групп: {0} из {1} · процессов: {2}", &[self.visible.len().to_string(), self.rows.len().to_string(), l.matched.to_string()]));
                if ui.button(tr("Копировать TSV")).clicked(){ctx.copy_text(self.export(false));}
                if ui.button(tr("Копировать CSV")).clicked(){ctx.copy_text(self.export(true));}
            });
            ui.weak(tr("Каждый экземпляр учтён один раз. Сумма известных показаний строк не равна общесистемному счётчику при совместном использовании ресурсов."));
            ui.separator();
            if self.visible.is_empty(){ui.label(tr("Нет подходящих групп"));}
            egui::ScrollArea::vertical().id_salt("tm-summary-rows").max_height((ctx.screen_rect().height()-260.).clamp(45.,440.)).show_rows(ui,28.,self.visible.len(),|ui,range|{
                for n in range{let r=&self.rows[self.visible[n]];
                    ui.horizontal(|ui|{let value=self.value(r);
                        ui.label(value);ui.weak(format!("{}/{}",r.known,r.count)).on_hover_text("Известные замеры / процессы в группе");
                        let name=r.name.as_deref().unwrap_or("Нет данных");
                        if ui.selectable_label(false,name).on_hover_text("Заменить текст поиска фильтром этой группы").clicked(){
                            drill=Some(match &r.name{Some(name)=>format!("{}=\"{}\"",self.dim.key(),name.replace('"',"\"\"")),None=>format!("missing:{}",self.dim.key())});}
                    });}
            });
        });
        if close || modal.should_close() || drill.is_some() {
            self.open = false;
        }
        drill
    }
}
#[cfg(test)]
mod tests;
