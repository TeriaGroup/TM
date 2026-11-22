use eframe::egui::{self, Ui};

/// Each column has a minimum and a share of the remaining width. A drag trades
/// space between adjacent columns; the same proportions survive a window resize.
pub(super) struct Widths {
    min: Vec<f32>,
    shares: Vec<f32>,
    extra: f32,
    pub canvas: f32,
    id: egui::Id,
}

impl Widths {
    pub fn load(ui: &Ui, id: egui::Id, headers: &[(&str, f32)]) -> Self {
        let preferred: f32 = headers.iter().map(|(_, w)| w).sum();
        let min: Vec<_> = headers
            .iter()
            .map(|(_, w)| (w * 0.48).clamp(54.0, 112.0).min(w * 0.85))
            .collect();
        let sum_min: f32 = min.iter().sum();
        let padding =
            ui.spacing().scroll.allocated_width() + headers.len().saturating_sub(1) as f32 + 1.0;
        let canvas = ui
            .available_width()
            .max(sum_min + headers.len() as f32 * 16.0 + padding);
        let extra = (canvas - padding - sum_min).max(1.0);
        let shares = ui
            .data(|data| data.get_temp::<Vec<f32>>(id))
            .filter(|s| s.len() == headers.len())
            .unwrap_or_else(|| {
                headers
                    .iter()
                    .zip(&min)
                    .map(|((_, base), min)| (base - min) / (preferred - sum_min))
                    .collect()
            });
        Self {
            min,
            shares,
            extra,
            canvas,
            id,
        }
    }
    pub fn get(&self, index: usize) -> f32 {
        self.min[index] + self.shares[index] * self.extra
    }
    pub fn divider(
        &mut self,
        ui: &mut Ui,
        grip: egui::Rect,
        id: egui::Id,
        index: usize,
        label: &str,
    ) {
        let handle = ui
            .interact(grip, id, egui::Sense::click_and_drag())
            .on_hover_cursor(egui::CursorIcon::ResizeHorizontal);
        handle.widget_info(|| {
            egui::WidgetInfo::slider(
                ui.is_enabled(),
                f64::from(self.get(index)),
                format!("Ширина столбца «{label}»"),
            )
        });
        if handle.is_pointer_button_down_on() && !handle.has_focus() {
            handle.request_focus();
        }
        if handle.gained_focus() {
            ui.ctx().request_repaint();
        }
        if handle.has_focus() {
            ui.memory_mut(|m| {
                m.set_focus_lock_filter(
                    id,
                    egui::EventFilter {
                        horizontal_arrows: true,
                        ..Default::default()
                    },
                )
            });
            for (key, step) in [(egui::Key::ArrowLeft, -12.0), (egui::Key::ArrowRight, 12.0)] {
                if ui.input_mut(|input| input.consume_key(egui::Modifiers::NONE, key)) {
                    self.drag(ui, index, step);
                }
            }
        }
        if handle.hovered() || handle.dragged() || handle.has_focus() {
            ui.painter().vline(
                grip.right() - 1.0,
                grip.y_range(),
                egui::Stroke::new(2.0_f32, ui.visuals().selection.stroke.color),
            );
        }
        if handle.dragged() {
            self.drag(ui, index, handle.drag_delta().x);
        }
        handle.on_hover_ui(|ui| {
            ui.label(format!(
                "Ширина столбца «{label}». Перетащите границу или нажмите стрелку влево или вправо."
            ));
        });
    }
    pub fn drag(&mut self, ui: &Ui, index: usize, delta: f32) {
        let adj = (delta / self.extra).clamp(-self.shares[index], self.shares[index + 1]);
        self.shares[index] += adj;
        self.shares[index + 1] -= adj;
        ui.data_mut(|data| data.insert_temp(self.id, self.shares.clone()));
        ui.ctx().request_repaint();
    }
}
