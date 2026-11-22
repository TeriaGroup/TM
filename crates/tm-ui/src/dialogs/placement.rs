use super::Choice;
use eframe::egui::{self, Ui};
use std::io;
use tm_core::ProcessKey;
use tm_windows::details::affinity::{self, Binding, Snapshot, Target, ThreadRow};

pub(super) enum Request {
    Threads(ProcessKey),
    Edit(Target),
    Apply(Box<Snapshot>, Binding),
}
pub(super) enum Update {
    Threads(ProcessKey, Vec<ThreadRow>),
    Editor(Snapshot, bool),
}
impl Request {
    pub(super) fn run(self) -> io::Result<Update> {
        match self {
            Self::Threads(k) => Ok(Update::Threads(k, affinity::list_threads(k)?)),
            Self::Edit(target) => Ok(Update::Editor(affinity::inspect(target)?, false)),
            Self::Apply(before, draft) => {
                Ok(Update::Editor(affinity::apply(&before, draft)?, true))
            }
        }
    }
}
struct Editor {
    data: Snapshot,
    draft: Binding,
    applied: bool,
}
impl Editor {
    fn mask(&mut self, bits: usize, on: bool) {
        let allowed = self.data.group(self.draft.group).map_or(0, |g| g.available);
        let bits = bits & allowed;
        if on {
            self.draft.mask |= bits
        } else {
            self.draft.mask &= !bits
        }
        self.applied = false;
    }
    fn select_group(&mut self, id: u16) {
        if self.draft.group != id && self.data.group(id).is_some() {
            self.draft = Binding {
                group: id,
                mask: if id == self.data.current.group {
                    self.data.current.mask
                } else {
                    0
                },
            };
            self.applied = false;
        }
    }
}
mod editor;
#[cfg(test)]
mod tests;
mod thread_table;
use thread_table::ThreadTable;

enum Page {
    Threads(ThreadTable),
    Edit(Target, Option<Editor>),
}
pub(super) struct View {
    owner: ProcessKey,
    name: String,
    page: Page,
    filter: String,
    error: Option<String>,
}
impl View {
    pub(super) fn new(owner: ProcessKey, name: String, threads: bool) -> Self {
        Self {
            owner,
            name,
            page: if threads {
                Page::Threads(ThreadTable::new(Vec::new(), ""))
            } else {
                Page::Edit(Target::Process(owner), None)
            },
            filter: String::new(),
            error: None,
        }
    }
    pub(super) fn reload(&self) -> Request {
        match self.page {
            Page::Threads(_) => Request::Threads(self.owner),
            Page::Edit(t, _) => Request::Edit(t),
        }
    }
    pub(super) fn accept(&mut self, update: Update) -> bool {
        let mut changed = false;
        self.page = match update {
            Update::Threads(owner, rows) if owner == self.owner => {
                Page::Threads(ThreadTable::new(rows, &self.filter))
            }
            Update::Editor(data, applied) if data.target.owner() == self.owner => {
                changed = applied;
                Page::Edit(
                    data.target,
                    Some(Editor {
                        draft: data.current,
                        data,
                        applied,
                    }),
                )
            }
            _ => return false,
        };
        self.error = None;
        changed
    }
    pub(super) fn failed(&mut self, e: io::Error) {
        self.error = Some(e.to_string());
        if let Page::Edit(_, Some(ed)) = &mut self.page {
            ed.applied = false;
        }
    }
    pub(super) fn show(&mut self, ui: &mut Ui, height: f32) -> Choice {
        let start = ui.cursor().top();
        let mut choice = Choice::Keep;
        let owner = self.owner;
        let (title, tid) = match self.page {
            Page::Threads(_) => ("Потоки процесса", None),
            Page::Edit(Target::Process(_), _) => ("Привязка процесса к ядрам", None),
            Page::Edit(Target::Thread(t), _) => ("Привязка потока к ядрам", Some(t.tid)),
        };
        ui.heading(title);
        let mut identity = format!("{} · PID {}", self.name, owner.pid);
        if let Some(t) = tid {
            identity.push_str(&format!(" · TID {t}"));
        }
        ui.add(egui::Label::new(&identity).truncate())
            .on_hover_text(&identity);
        ui.horizontal_wrapped(|ui| {
            if ui
                .button("Обновить")
                .on_hover_text("Перечитать состояние Windows и сбросить неприменённый выбор")
                .clicked()
            {
                choice = Choice::Placement(self.reload());
            }
            if !matches!(self.page, Page::Threads(_)) && ui.button("Потоки процесса").clicked()
            {
                choice = Choice::Placement(Request::Threads(owner));
            }
            if !matches!(self.page, Page::Edit(Target::Process(_), _))
                && ui.button("Весь процесс").clicked()
            {
                choice = Choice::Placement(Request::Edit(Target::Process(owner)));
            }
        });
        if let Some(error) = &self.error {
            ui.colored_label(ui.visuals().error_fg_color, error);
        }
        match &mut self.page {
            Page::Threads(table) => {
                if let Some(thread) = table.show(ui, owner, &mut self.filter, start, height) {
                    choice = Choice::Placement(Request::Edit(Target::Thread(thread)));
                }
            }
            Page::Edit(_, Some(ed)) => {
                ed.show(ui, start, height, &mut choice);
                return choice;
            }
            Page::Edit(_, None) => (),
        }
        if ui.button("Закрыть").clicked() {
            choice = Choice::Close;
        }
        choice
    }
}
fn list_height(ui: &Ui, start: f32, height: f32) -> f32 {
    (height
        - (ui.cursor().top() - start)
        - ui.spacing().interact_size.y.max(30.) // accent button's minimum height
        - 2. * ui.spacing().item_spacing.y
        - 4.)
        .clamp(20., 330.)
}
fn describe(b: Binding) -> String {
    let mut ranges = Vec::new();
    let mut bit = 0;
    while bit < usize::BITS {
        if b.mask & (1usize << bit) == 0 {
            bit += 1;
            continue;
        }
        let start = bit;
        bit += 1;
        while bit < usize::BITS && b.mask & (1usize << bit) != 0 {
            bit += 1;
        }
        ranges.push(if bit == start + 1 {
            start.to_string()
        } else {
            format!("{start}–{}", bit - 1)
        });
    }
    format!("Группа {} · ЦП {}", b.group, ranges.join(", "))
}
