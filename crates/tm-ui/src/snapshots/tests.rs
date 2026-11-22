use super::*;
use crate::shell::{Page, Shell, test_record};
use eframe::egui::{
    self, Context, Event, Key, Modifiers,
    accesskit::{Action, ActionRequest, Node, Role},
};
use std::time::Duration;

fn sample(pid: u32, created: Option<u64>, memory: Option<u64>, ticks: Option<u64>) -> Record {
    let mut r = test_record(pid, created.unwrap_or(0), 0);
    r.key.created_at = created;
    r.memory = memory;
    r.cpu_ticks = ticks;
    r
}
fn take(p: &mut Pair, at: Instant, rows: &[Record]) {
    assert!(p.request(at));
    p.accept(at, || "12:01:02".into(), Ok(rows));
}
#[test]
fn only_fresh_successful_requested_samples_can_replace_the_pair() {
    let t = Instant::now();
    let step = Duration::from_secs(1);
    let mut p = Pair::default();
    let r = [sample(42, Some(1), Some(15), Some(0))];
    assert!(p.request(t + step));
    assert!(!p.request(t + step));
    p.accept(t, || panic!("not requested"), Ok(&r));
    assert!(p.a.is_none() && p.pending());
    p.accept(t + step, || "first".into(), Ok(&r));
    assert_eq!(p.a.as_ref().unwrap().clock, "first");
    p.accept(t + 2 * step, || panic!("not requested"), Ok(&[]));
    assert!(p.b.is_none());
    take(&mut p, t + 3 * step, &r);
    assert_eq!(p.diff.both, 1);
    p.request(t + 4 * step);
    p.accept(
        t + 4 * step,
        || panic!("unavailable"),
        Err("доступ запрещён"),
    );
    assert_eq!(p.b.as_ref().unwrap().at, t + 3 * step);
    assert_eq!(p.error.as_deref(), Some("доступ запрещён"));
    p.request(t + 5 * step);
    p.cancel();
    p.accept(t + 6 * step, || panic!("cancelled"), Ok(&[]));
    assert_eq!(p.diff.both, 1);
    p.promote();
    assert_eq!(p.a.as_ref().unwrap().at, t + 3 * step);
    assert!(p.b.is_none() && p.diff.rows.is_empty());
    p.request(t + 7 * step);
    p.clear();
    p.accept(t + 8 * step, || panic!("cleared"), Ok(&[]));
    assert!(p.a.is_none() && !p.pending());
}
#[test]
fn disconnected_or_timed_out_captures_keep_the_last_result_and_can_be_retried() {
    let mut w = Workbench::default();
    let ctx = Context::default();
    let t = Instant::now();
    let rs = [sample(25, Some(7), Some(1024), Some(100))];
    take(&mut w.pair, t, &rs);
    take(&mut w.pair, t, &rs);
    w.capture(&ctx, || false);
    assert!(w.pair.error.is_some() && !w.pair.pending() && w.pair.diff.both == 1);
    let now = t + Duration::from_secs(1);
    assert!(w.pair.request(now));
    assert_eq!(w.pair.time_left(now), Some(Pair::TIMEOUT));
    assert_eq!(w.pair.time_left(now + Pair::TIMEOUT), None);
    w.pair
        .accept(now + Pair::TIMEOUT, || panic!("late reply"), Ok(&[]));
    assert_eq!(w.pair.diff.both, 1);
    take(
        &mut w.pair,
        now + Pair::TIMEOUT + Duration::from_secs(1),
        &[],
    );
    assert!(w.pair.error.is_none() && w.pair.diff.only_a == 1);
}
#[test]
fn recycled_pids_and_partial_identities_do_not_create_cross_process_deltas() {
    let t = Instant::now();
    let mut p = Pair::default();
    let a = [
        sample(7, Some(1), Some(1000), Some(11)),
        sample(8, None, Some(600), None),
        sample(9, Some(3), None, Some(11)),
        sample(10, Some(1), Some(0), Some(20)),
        sample(0, None, None, None),
    ];
    let b = [
        sample(7, Some(2), Some(7), Some(80)),
        sample(8, Some(4), Some(0), Some(16)),
        sample(9, Some(3), Some(90), Some(9)),
        sample(10, Some(1), Some(600), Some(125)),
        sample(11, None, None, None),
    ];
    take(&mut p, t, &a);
    take(&mut p, t + Duration::from_secs(1), &b);
    let d = &p.diff;
    assert_eq!((d.both, d.only_a, d.only_b, d.uncertain), (2, 1, 1, 2));
    let seven = d.visible("pid:7", Filter::All, Sort::Pid);
    assert_eq!(seven.len(), 2);
    for i in seven {
        assert_eq!((d.rows[i].delta(), d.rows[i].ticks), (None, None));
    }
    let nine = &d.rows[d.visible("pid:9", Filter::Both, Sort::Growth)[0]];
    assert_eq!((nine.delta(), nine.ticks), (None, None));
    let grow = d.visible("", Filter::Growing, Sort::Growth);
    assert_eq!(grow.len(), 1);
    assert_eq!(
        (
            d.rows[grow[0]].key.pid,
            d.rows[grow[0]].delta(),
            d.rows[grow[0]].ticks
        ),
        (10, Some(600), Some(105))
    );
    assert_eq!(d.tsv(&grow).lines().count(), 2);
    assert!(d.tsv(&grow).ends_with("\tВ обоих\t0\t600\t600\t105"));
}
#[test]
fn exact_integer_deltas_sort_both_directions_and_export_plain_rectangular_rows() {
    let t = Instant::now();
    let mut p = Pair::default();
    let a = [
        sample(1, Some(1), Some(u64::MAX), Some(5)),
        sample(2, Some(2), Some(0), None),
        sample(3, Some(3), Some(52), Some(0)),
    ];
    let mut b = a.clone();
    b[0].memory = Some(0);
    b[1].memory = Some(u64::MAX);
    b[2].memory = None;
    b[0].display_name = "Окно\tA\nB".into();
    take(&mut p, t, &a);
    take(&mut p, t + Duration::from_secs(1), &b);
    let order = |sort| {
        p.diff
            .visible("", Filter::Both, sort)
            .iter()
            .map(|&i| p.diff.rows[i].key.pid)
            .collect::<Vec<_>>()
    };
    assert_eq!(order(Sort::Release), [1, 2, 3]);
    assert_eq!(order(Sort::Growth), [2, 1, 3]);
    let v = p.diff.visible("ОКНО browser", Filter::All, Sort::Cpu);
    let tsv = p.diff.tsv(&v);
    assert_eq!(tsv.lines().count(), 2);
    assert_eq!(tsv.lines().last().unwrap().split('\t').count(), 9);
    assert!(tsv.contains("-18446744073709551615"));
}
fn press(k: Key) -> Event {
    Event::Key {
        key: k,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers::NONE,
    }
}
#[test]
fn compare_window_exports_the_filtered_metric_via_accessibility_without_opening_a_process() {
    let ctx = Context::default();
    crate::fonts(&ctx);
    ctx.enable_accesskit();
    let mut w = Workbench::default();
    let t = Instant::now();
    let a = [
        sample(151, Some(5), Some(10), Some(2)),
        sample(152, Some(5), Some(10), Some(2)),
    ];
    let mut b = a.clone();
    b[0].threads = 9;
    b[1].threads = 12;
    take(&mut w.pair, t, &a);
    take(&mut w.pair, t + Duration::from_secs(1), &b);
    let mut query = "pid:151".to_owned();
    let mut draw = |events| {
        ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1080., 730.),
                )),
                events,
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    assert!(w.show(ui, &mut query, &b).is_none());
                });
            },
        )
    };
    let click = |out: &egui::FullOutput, label: &str| {
        let target = out
            .platform_output
            .accesskit_update
            .as_ref()
            .unwrap()
            .nodes
            .iter()
            .rev()
            .find(|(_, n)| n.role() == Role::Button && n.label() == Some(label))
            .unwrap()
            .0;
        Event::AccessKitActionRequest(ActionRequest {
            action: Action::Click,
            target,
            data: None,
        })
    };
    let out = draw(vec![]);
    draw(vec![click(&out, "Анализ показаний A/B…")]);
    let out = draw(vec![]);
    let out = draw(vec![click(&out, "Копировать JSON")]);
    let text = out
        .platform_output
        .commands
        .iter()
        .find_map(|c| match c {
            egui::OutputCommand::CopyText(s) => Some(s),
            _ => None,
        })
        .unwrap();
    let j: serde_json::Value = serde_json::from_str(text).unwrap();
    assert_eq!(j.as_array().unwrap().len(), 1);
    assert_eq!(j[0]["pid"], 151);
    assert_eq!(j[0]["metric"], "threads");
    assert_eq!(j[0]["delta"], 8);
}
#[test]
fn selection_does_not_shift_the_table_and_reused_live_pid_cannot_open_details() {
    let ctx = Context::default();
    crate::fonts(&ctx);
    ctx.enable_accesskit();
    let mut w = Workbench::default();
    let t = Instant::now();
    let rs: Vec<_> = (1..=250)
        .map(|p| sample(p, Some(2), Some(100), Some(0)))
        .collect();
    take(&mut w.pair, t, &rs);
    take(&mut w.pair, t + Duration::from_secs(1), &rs);
    let mut shell = Shell::default();
    shell.navigate(Page::Snapshots);
    let mut draw = |bench: &mut Workbench, live: &[Record], events| {
        let mut intent = None;
        let out = ctx.run(
            egui::RawInput {
                events,
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1080., 730.),
                )),
                ..Default::default()
            },
            |ctx| {
                shell.show(ctx, live, 1, Default::default(), |_, ui, q| {
                    if let Some(i) = bench.show(ui, q, live) {
                        intent = Some(i);
                    }
                });
            },
        );
        (out.platform_output.accesskit_update.unwrap().nodes, intent)
    };
    let row = |nodes: &[(egui::accesskit::NodeId, Node)], pid: u32| {
        nodes
            .iter()
            .find(|(_, n)| {
                n.label()
                    .is_some_and(|s| s.contains(&format!("PID {pid}. В обоих.")))
            })
            .map(|(id, n)| (*id, n.bounds().unwrap().y0))
            .unwrap()
    };
    draw(&mut w, &rs, vec![]);
    let (nodes, _) = draw(&mut w, &rs, vec![]);
    let (id, y) = row(&nodes, 1);
    draw(
        &mut w,
        &rs,
        vec![Event::AccessKitActionRequest(ActionRequest {
            action: Action::Click,
            target: id,
            data: None,
        })],
    );
    let (nodes, _) = draw(&mut w, &rs, vec![]);
    assert_eq!(row(&nodes, 1).1, y);
    assert_eq!(w.selected, Some(rs[0].key));
    assert!(
        nodes
            .iter()
            .filter(|(_, n)| n.label().is_some_and(|s| s.contains(". В обоих.")))
            .count()
            < 40
    );
    draw(&mut w, &rs, vec![press(Key::End)]);
    assert_eq!(w.selected, Some(rs[249].key));
    let (nodes, _) = draw(&mut w, &rs, vec![]);
    row(&nodes, 250);
    let stale = [sample(250, Some(3), Some(15), Some(10))];
    let (nodes, action) = draw(&mut w, &stale, vec![press(Key::Enter)]);
    assert!(action.is_none());
    assert!(nodes.iter().any(|(_, n)| n.role() == Role::Button
        && n.label() == Some("В сведения")
        && n.is_disabled()));
    let (_, action) = draw(&mut w, &rs, vec![press(Key::Enter)]);
    assert!(matches!(action,Some(Intent::Details(k)) if k==rs[249].key));
}

#[test]
fn paused_comparison_keeps_capture_and_inspection_reachable_at_max_zoom() {
    let ctx = Context::default();
    crate::fonts(&ctx);
    let mut w = Workbench::default();
    let at = Instant::now();
    let rs: Vec<_> = (1..=40)
        .map(|pid| sample(pid, Some(2), Some(30), Some(1000)))
        .collect();
    take(&mut w.pair, at, &rs);
    take(&mut w.pair, at + Duration::from_secs(1), &rs);
    w.selected = Some(rs[0].key);
    let mut shell = Shell::default();
    shell.navigate(Page::Snapshots);
    shell.paused = true;
    let size = egui::vec2(690. / 1.75, 450. / 1.75);
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
    let mut draw = |events| {
        ctx.run(
            egui::RawInput {
                screen_rect: Some(screen),
                events,
                ..Default::default()
            },
            |ctx| {
                shell.show(ctx, &rs, 1, Default::default(), |_, ui, q| {
                    w.show(ui, q, &rs);
                });
            },
        )
    };
    let visible = |out: &egui::FullOutput, label: &str| {
        out.shapes.iter().any(|s| {
            if let egui::Shape::Text(t) = &s.shape
                && t.galley.job.text == label
            {
                let r = t.galley.rect.translate(t.pos.to_vec2());
                !t.galley.elided
                    && screen.contains_rect(r)
                    && s.clip_rect.expand(1.).contains_rect(r)
            } else {
                false
            }
        })
    };
    draw(vec![]);
    assert!(visible(&draw(vec![]), "Обновить B"));
    let mut footer = false;
    for _ in 0..14 {
        let out = draw(vec![
            Event::PointerMoved(egui::pos2(180., 140.)),
            Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0., -220.),
                modifiers: Modifiers::NONE,
            },
        ]);
        footer |= visible(&out, "В сведения");
        if footer {
            break;
        }
    }
    assert!(footer, "подробности должны оставаться достижимы прокруткой");
}
