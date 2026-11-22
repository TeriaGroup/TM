use super::*;
use eframe::egui::{
    self,
    accesskit::{Action, ActionData, ActionRequest, Node, NodeId, Toggled},
};
use tm_windows::details::affinity::{Core, Group, ThreadKey};

fn owner() -> ProcessKey {
    ProcessKey {
        pid: 98_721,
        created_at: Some(3),
    }
}
fn worker() -> ThreadKey {
    ThreadKey {
        owner: owner(),
        tid: 31_415,
        created_at: 56,
    }
}
fn model() -> Snapshot {
    Snapshot {
        target: Target::Thread(worker()),
        current: Binding { group: 0, mask: 1 },
        groups: vec![Group {
            id: 0,
            available: 0b1101,
            cores: vec![
                Core {
                    index: 0,
                    mask: 0b0101,
                },
                Core {
                    index: 1,
                    mask: 0b1010,
                },
            ],
        }],
        multiple_system_groups: false,
        read_only: None,
    }
}
struct Harness {
    ctx: egui::Context,
    view: View,
    nodes: Vec<(NodeId, Node)>,
}
impl Harness {
    fn new(update: Update) -> Self {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let mut view = View::new(owner(), "Тест".into(), false);
        view.accept(update);
        let mut h = Self {
            ctx,
            view,
            nodes: Vec::new(),
        };
        h.frame(vec![]);
        h
    }
    fn frame(&mut self, events: Vec<egui::Event>) -> Choice {
        self.ctx.begin_pass(egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(600., 520.),
            )),
            events,
            ..Default::default()
        });
        let c = egui::CentralPanel::default()
            .show(&self.ctx, |ui| self.view.show(ui, 460.))
            .inner;
        self.nodes = self
            .ctx
            .end_pass()
            .platform_output
            .accesskit_update
            .unwrap()
            .nodes;
        c
    }
    fn find(&self, label: &str) -> &(NodeId, Node) {
        self.nodes
            .iter()
            .find(|(_, n)| {
                n.label().is_some_and(|l| {
                    l == label || (label.starts_with("TID ") && l.starts_with(label))
                })
            })
            .unwrap_or_else(|| panic!("missing {label}"))
    }
    fn action(&mut self, label: &str, action: Action, data: Option<ActionData>) -> Choice {
        let target = self.find(label).0;
        let result = self.frame(vec![egui::Event::AccessKitActionRequest(ActionRequest {
            target,
            action,
            data,
        })]);
        self.frame(vec![]);
        result
    }
    fn click(&mut self, label: &str) -> Choice {
        self.action(label, Action::Click, None)
    }
}
#[test]
fn core_and_logical_checkboxes_only_produce_a_hard_change_on_apply() {
    let mut h = Harness::new(Update::Editor(model(), false));
    assert_eq!(h.find("Ядро 0").1.toggled(), Some(Toggled::Mixed));
    assert!(h.find("ЦП 1").1.is_disabled());
    assert!(h.find("Применить").1.is_disabled());
    assert!(matches!(h.click("Ядро 0"), Choice::Keep)); // picks logical 0 and 2 together
    let Choice::Placement(Request::Apply(original, desired)) = h.click("Применить") else {
        panic!("missing apply")
    };
    assert_eq!(original.target, Target::Thread(worker()));
    assert_eq!(original.current.mask, 1);
    assert_eq!(desired, Binding { group: 0, mask: 5 });
    assert!(matches!(h.click("ЦП 0"), Choice::Keep));
    assert_eq!(h.find("Ядро 0").1.toggled(), Some(Toggled::Mixed));
    assert!(matches!(h.click("Все доступные ЦП"), Choice::Keep));
    assert!(h.find("ЦП 1").1.is_disabled()); // stays excluded when selecting all
    assert!(matches!(
        h.click("Применить"),
        Choice::Placement(Request::Apply(_, Binding { mask: 13, .. }))
    ));
    h.click("Все доступные ЦП");
    assert!(h.find("Применить").1.is_disabled());
    assert!(matches!(h.click("Закрыть"), Choice::Close));
}
#[test]
fn thread_filter_navigation_and_refresh_keep_the_exact_live_owner_and_stamp() {
    let first = worker();
    let second = ThreadKey {
        tid: 31416,
        created_at: 99,
        ..first
    };
    let rows = || {
        [("Renderer", first), ("Audio", second)]
            .map(|(name, k)| ThreadRow {
                tid: k.tid,
                key: Some(k),
                name: name.into(),
                cpu_ticks: Some(50000),
                current: Some(Binding { group: 0, mask: 1 }),
                unavailable: None,
            })
            .into()
    };
    let mut h = Harness::new(Update::Threads(owner(), rows()));
    for filter in ["aUdIo", "31416"] {
        h.action(
            "Поиск потоков по TID или имени",
            Action::SetValue,
            Some(ActionData::Value(filter.into())),
        );
        assert!(
            !h.nodes
                .iter()
                .any(|(_, n)| n.label().is_some_and(|l| l.starts_with("TID 31415")))
        );
        assert!(
            matches!(h.click("TID 31416"),Choice::Placement(Request::Edit(Target::Thread(k))) if k==second)
        );
    }
    let mut s = model();
    s.target = Target::Thread(second);
    h.view.accept(Update::Editor(s, false));
    h.view
        .failed(io::Error::new(io::ErrorKind::NotFound, "Поток завершён"));
    h.frame(vec![]);
    assert!(
        matches!(h.click("Обновить"),Choice::Placement(Request::Edit(Target::Thread(k))) if k==second)
    );
    assert!(
        matches!(h.click("Потоки процесса"),Choice::Placement(Request::Threads(k)) if k==owner())
    );
    h.view.accept(Update::Threads(owner(), rows()));
    h.frame(vec![]);
    assert_eq!(h.view.filter, "31416");
    assert!(
        matches!(h.click("Весь процесс"),Choice::Placement(Request::Edit(Target::Process(p))) if p==owner())
    );
}

#[test]
fn switching_groups_does_not_copy_bit_numbers_and_read_only_targets_cannot_apply() {
    let mut s = model();
    s.multiple_system_groups = true;
    s.groups.push(Group {
        id: 2,
        available: 1,
        cores: vec![Core { index: 0, mask: 1 }],
    });
    let mut ed = Editor {
        draft: s.current,
        data: s,
        applied: false,
    };
    ed.select_group(2);
    assert_eq!(ed.draft, Binding { group: 2, mask: 0 });
    assert!(!ed.data.allows(ed.draft));
    ed.mask(1, true);
    assert!(ed.data.is_change(ed.draft));
    ed.select_group(0);
    assert_eq!(ed.draft, ed.data.current);
    ed.data.read_only = Some("Только просмотр");
    let h = Harness::new(Update::Editor(ed.data, false));
    assert!(h.find("Применить").1.is_disabled() && h.find("ЦП 0").1.is_disabled());
}
