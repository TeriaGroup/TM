use super::model::{Difference, Presence, Row};
use crate::measures::{Metric, Number};
use eframe::egui::{self, Context};
use std::cmp::Ordering;

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize)]
#[serde(untagged)]
pub(super) enum Delta {
    Exact(i128),
    Real(f64),
}
impl Delta {
    fn value(self) -> f64 {
        match self {
            Self::Exact(v) => v as f64,
            Self::Real(v) => v,
        }
    }
    fn raw(self) -> String {
        match self {
            Self::Exact(v) => v.to_string(),
            Self::Real(v) => v.to_string(),
        }
    }
    fn cmp(self, b: Self) -> Ordering {
        match (self, b) {
            (Self::Exact(x), Self::Exact(y)) => x.cmp(&y),
            _ => self.value().total_cmp(&b.value()),
        }
    }
    fn abs(self) -> Self {
        match self {
            Self::Exact(v) => Self::Exact(v.abs()),
            Self::Real(v) => Self::Real(v.abs()),
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use Number::{Integer as I, Real as F};
    #[test]
    fn gauges_counters_and_missing_observations_have_distinct_comparison_semantics() {
        let s = Sample::new(Some(I(u64::MAX - 2)), Some(I(u64::MAX)), Metric::ReadBytes);
        assert_eq!(s.delta, Some(Delta::Exact(2)));
        let loss = Sample::new(Some(I(u64::MAX)), Some(I(0)), Metric::Ram);
        assert_eq!(loss.delta, Some(Delta::Exact(-i128::from(u64::MAX))));
        assert!(Lens::Half.accepts(loss, true));
        let reset = Sample::new(Some(I(50)), Some(I(49)), Metric::Reads);
        assert!(Lens::Reset.accepts(reset, true));
        assert_eq!(reset.delta, None);
        assert!(!Lens::Down.accepts(reset, true));
        let gain = Sample::new(None, Some(I(0)), Metric::Gdi);
        assert!(Lens::Gained.accepts(gain, true));
        assert!(!Lens::Gained.accepts(gain, false));
        assert!(Lens::Lost.accepts(Sample::new(Some(I(1)), None, Metric::Handles), true));
        assert!(Lens::Neither.accepts(Sample::new(None, None, Metric::Vram), true));
        let doubled = Sample::new(Some(F(1.5)), Some(F(3.)), Metric::Gpu);
        assert!(Lens::Double.accepts(doubled, true));
        assert!(!Lens::Double.accepts(Sample::new(Some(I(0)), Some(I(1)), Metric::Threads), true));
        for &m in Metric::ALL {
            let up = Sample::new(Some(I(10)), Some(I(12)), m);
            assert_eq!(up.delta, Some(Delta::Exact(2)), "{}", m.key());
            let down = Sample::new(Some(I(12)), Some(I(10)), m);
            assert_eq!(down.reset, m.cumulative());
        }
    }
    #[test]
    fn selected_snapshot_metric_ranks_exact_deltas_and_exports_only_visible_lifetimes() {
        use crate::{shell::test_record, snapshots::model::Pair};
        let mut pair = Pair::default();
        let at = std::time::Instant::now();
        let mut a = [
            test_record(11, 1, 0),
            test_record(12, 2, 0),
            test_record(13, 3, 0),
            test_record(14, 4, 0),
        ];
        for (i, r) in a.iter_mut().enumerate() {
            r.handles = [Some(10), Some(80), None, Some(0)][i];
        }
        let mut b = a.clone();
        for (i, r) in b.iter_mut().enumerate() {
            r.handles = [Some(20), Some(10), Some(4), Some(0)][i];
        }
        for rs in [&a, &b] {
            assert!(pair.request(at));
            pair.accept(at, || "12:00".into(), Ok(rs));
        }
        let mut panel = Review {
            metric: Metric::Handles,
            ..Default::default()
        };
        let d = &pair.diff;
        let visible = [0, 1, 2, 3];
        for (rank, first) in [
            (Rank::Magnitude, 12),
            (Rank::Rise, 11),
            (Rank::Drop, 12),
            (Rank::AtA, 12),
            (Rank::AtB, 11),
            (Rank::Relative, 11),
            (Rank::Pid, 11),
        ] {
            panel.rank = rank;
            panel.rebuild(d, &visible);
            assert_eq!(d.rows[panel.visible[0].0].key.pid, first);
        }
        for (lens, pid) in [
            (Lens::Double, 11),
            (Lens::Half, 12),
            (Lens::Gained, 13),
            (Lens::Unchanged, 14),
        ] {
            panel.lens = lens;
            panel.rebuild(d, &visible);
            assert_eq!(panel.visible.len(), 1);
            let json: serde_json::Value = serde_json::from_str(&panel.report(d, "JSON")).unwrap();
            assert_eq!(json[0]["pid"], pid);
            assert_eq!(json[0]["metric"], "handles");
            assert_eq!(json.as_array().unwrap().len(), 1);
            for fmt in ["CSV", "TSV"] {
                let text = panel.report(d, fmt);
                assert_eq!(text.lines().count(), 2);
                assert!(text.contains("handles"));
            }
        }
    }
}
#[derive(Clone, Copy)]
pub(super) struct Sample {
    pub a: Option<Number>,
    pub b: Option<Number>,
    pub delta: Option<Delta>,
    pub reset: bool,
    pub relative: Option<f64>,
}
impl Sample {
    pub fn new(a: Option<Number>, b: Option<Number>, m: Metric) -> Self {
        let d = a.zip(b).map(|(a, b)| match (a, b) {
            (Number::Integer(x), Number::Integer(y)) => Delta::Exact(i128::from(y) - i128::from(x)),
            _ => Delta::Real(b.value() - a.value()),
        });
        let reset = m.cumulative() && d.is_some_and(|v| v.value() < 0.);
        let delta = d.filter(|_| !reset);
        Self {
            a,
            b,
            reset,
            delta,
            relative: delta
                .zip(a)
                .and_then(|(d, a)| (a.value() > 0.).then(|| 100. * d.value() / a.value()))
                .filter(|n| n.is_finite()),
        }
    }
    fn from(r: &Row, m: Metric) -> Self {
        let read = |n: usize| r.counters[n].as_ref().and_then(|c| c[m as usize]);
        Self::new(read(0), read(1), m)
    }
}
macro_rules! choices {
    ($kind:ident;$first:ident:$label:literal,$($v:ident:$t:literal),+)=> {
        #[derive(Clone,Copy,PartialEq,Eq,Default,Debug)]
        enum $kind {#[default] $first,$($v,)+}
        impl $kind{const ALL:&'static[Self]=&[Self::$first,$(Self::$v,)+]; fn label(self)->&'static str{match self{Self::$first=>$label,$(Self::$v=>$t,)+}}}
    };
}
choices!(Lens;All:"Все наблюдения",Up:"Показатель вырос",Down:"Показатель снизился",Unchanged:"Без изменения",Gained:"Замер появился",Lost:"Замер пропал",Neither:"Нет обоих показаний",Reset:"Счётчик сбросился",Double:"Увеличился минимум вдвое",Half:"Снизился минимум вдвое");
impl Lens {
    fn accepts(self, v: Sample, both: bool) -> bool {
        match self {
            Self::All => true,
            Self::Up => v.delta.is_some_and(|v| v.value() > 0.),
            Self::Down => v.delta.is_some_and(|v| v.value() < 0.),
            Self::Unchanged => v.delta.is_some_and(|v| v.value() == 0.),
            Self::Gained => both && v.a.is_none() && v.b.is_some(),
            Self::Lost => both && v.a.is_some() && v.b.is_none(),
            Self::Neither => v.a.is_none() && v.b.is_none(),
            Self::Reset => v.reset,
            Self::Double => v.relative.is_some_and(|v| v >= 100.),
            Self::Half => v.relative.is_some_and(|v| v <= -50.),
        }
    }
}
choices!(Rank;Magnitude:"Модуль изменения",Rise:"Наибольший прирост",Drop:"Наибольшая убыль",AtA:"Показание A",AtB:"Показание B",Relative:"Относительный прирост",Pid:"PID");
fn descending<T: Copy>(a: Option<T>, b: Option<T>, cmp: impl FnOnce(T, T) -> Ordering) -> Ordering {
    match (a, b) {
        (Some(x), Some(y)) => cmp(y, x),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        _ => Ordering::Equal,
    }
}
fn as_delta(n: Number) -> Delta {
    match n {
        Number::Integer(v) => Delta::Exact(v.into()),
        Number::Real(v) => Delta::Real(v),
    }
}

pub(super) struct Review {
    pub open: bool,
    metric: Metric,
    lens: Lens,
    rank: Rank,
    cache: Option<(Metric, Lens, Rank)>,
    visible: Vec<(usize, Sample)>,
}
impl Default for Review {
    fn default() -> Self {
        Self {
            open: false,
            metric: Metric::Threads,
            lens: Lens::All,
            rank: Rank::Magnitude,
            cache: None,
            visible: Vec::new(),
        }
    }
}
impl Review {
    pub fn invalidate(&mut self) {
        self.cache = None;
    }
    fn rebuild(&mut self, d: &Difference, indices: &[usize]) {
        let key = (self.metric, self.lens, self.rank);
        if self.cache == Some(key) {
            return;
        }
        self.visible = indices
            .iter()
            .filter_map(|&i| {
                let r = &d.rows[i];
                let v = Sample::from(r, self.metric);
                self.lens
                    .accepts(v, r.presence == Presence::Both)
                    .then_some((i, v))
            })
            .collect();
        self.visible.sort_unstable_by(|&(i, a), &(j, b)| {
            let ord = match self.rank {
                Rank::Magnitude => {
                    descending(a.delta.map(Delta::abs), b.delta.map(Delta::abs), Delta::cmp)
                }
                Rank::Rise => descending(a.delta, b.delta, Delta::cmp),
                Rank::Drop => descending(a.delta, b.delta, |x, y| y.cmp(x)),
                Rank::AtA => descending(a.a.map(as_delta), b.a.map(as_delta), Delta::cmp),
                Rank::AtB => descending(a.b.map(as_delta), b.b.map(as_delta), Delta::cmp),
                Rank::Relative => descending(a.relative, b.relative, |x, y| x.total_cmp(&y)),
                Rank::Pid => Ordering::Equal,
            };
            let k = |i: usize| (d.rows[i].key.pid, d.rows[i].key.created_at);
            ord.then_with(|| k(i).cmp(&k(j)))
        });
        self.cache = Some(key);
    }
    fn report(&self, d: &Difference, format: &str) -> String {
        #[derive(serde::Serialize)]
        struct Item<'a> {
            pid: u32,
            created_at: Option<u64>,
            name: &'a str,
            metric: &'a str,
            unit: &'a str,
            a: Option<Number>,
            b: Option<Number>,
            delta: Option<Delta>,
            percent: Option<f64>,
            reset: bool,
        }
        let lines = self.visible.iter().map(|&(i, v)| {
            let r = &d.rows[i];
            Item {
                pid: r.key.pid,
                created_at: r.key.created_at,
                name: &r.name,
                metric: self.metric.key(),
                unit: self.metric.scale().unit(),
                a: v.a,
                b: v.b,
                delta: v.delta,
                percent: v.relative,
                reset: v.reset,
            }
        });
        if format == "JSON" {
            return serde_json::to_string(&lines.collect::<Vec<_>>()).expect("finite observations");
        }
        let mut out = String::new();
        let mut write = |v: Vec<String>| {
            if format == "CSV" {
                crate::export::csv_line(&mut out, v)
            } else {
                crate::export::tsv_line(&mut out, v)
            }
        };
        write(
            [
                "PID",
                "FILETIME",
                "Имя",
                "Показатель",
                "Единица",
                "A",
                "B",
                "Изменение",
                "Изменение, %",
                "Сброс",
            ]
            .map(str::to_owned)
            .into(),
        );
        for v in lines {
            write(vec![
                v.pid.to_string(),
                v.created_at.map(|n| n.to_string()).unwrap_or_default(),
                v.name.into(),
                v.metric.into(),
                v.unit.into(),
                v.a.map(Number::raw).unwrap_or_default(),
                v.b.map(Number::raw).unwrap_or_default(),
                v.delta.map(Delta::raw).unwrap_or_default(),
                v.percent.map(|n| n.to_string()).unwrap_or_default(),
                if v.reset { "да" } else { "нет" }.into(),
            ]);
        }
        out
    }
    pub fn show(&mut self, ctx: &Context, d: &Difference, indices: &[usize]) {
        if !self.open {
            return;
        }
        let mut close = false;
        let modal=egui::Modal::new(egui::Id::new("snapshot-metric-review")).show(ctx,|ui|{
            ui.set_width((ctx.screen_rect().width()-52.).clamp(230.,760.));
            ui.horizontal_wrapped(|ui|{ui.heading("Показания между A и B");close=ui.button("Закрыть").clicked();});
            ui.horizontal_wrapped(|ui|{
                egui::ComboBox::from_label("Счётчик").selected_text(self.metric.title()).show_ui(ui,|ui|for &m in Metric::ALL{ui.selectable_value(&mut self.metric,m,m.title());});
                egui::ComboBox::from_label("Отбор").selected_text(self.lens.label()).show_ui(ui,|ui|for &x in Lens::ALL{ui.selectable_value(&mut self.lens,x,x.label());});
                egui::ComboBox::from_label("Порядок").selected_text(self.rank.label()).show_ui(ui,|ui|for &x in Rank::ALL{ui.selectable_value(&mut self.rank,x,x.label());});
            });
            self.rebuild(d,indices);
            ui.horizontal_wrapped(|ui|{ui.small(format!("Строк: {} из {}",self.visible.len(),indices.len()));
                for f in ["TSV","CSV","JSON"] {if ui.button(format!("Копировать {f}")).clicked(){ctx.copy_text(self.report(d,f));}}});
            ui.weak("Совпадение проверяется по PID и времени запуска. Прочерк — нет показания; снижение накопительного счётчика помечено как сброс.");
            ui.separator();
            if self.visible.is_empty(){ui.label("Нет наблюдений по этим условиям");}
            let h=ui.text_style_height(&egui::TextStyle::Body)*2.+8.;
            egui::ScrollArea::vertical().id_salt(("snapshot-metric-rows",self.metric as usize,self.lens as usize,self.rank as usize)).max_height((ctx.screen_rect().height()-230.).clamp(65.,440.)).show_rows(ui,h,self.visible.len(),|ui,range|{
                for n in range{let (i,v)=self.visible[n];let r=&d.rows[i];
                    let fmt=|n:Option<Number>|n.map_or_else(||"—".into(),|n|self.metric.scale().format(n.value()));
                    ui.add(egui::Label::new(format!("{} · PID {}",r.name,r.key.pid)).truncate());
                    let delta=if v.reset{"сброс".into()}else{v.delta.map_or_else(||"—".into(),|n|format!("{}{}",if n.value()>0.{"+"}else if n.value()<0.{"−"}else{""},self.metric.scale().format(n.value().abs())))};
                    let line=format!("A: {}   B: {}   Δ: {}{}",fmt(v.a),fmt(v.b),delta,v.relative.map(|v|format!(" ({v:+.1} %)")).unwrap_or_default());
                    ui.add(egui::Label::new(&line).truncate()).on_hover_text(&line);
                }
            });
        });
        if close || modal.should_close() {
            self.open = false;
        }
    }
}
