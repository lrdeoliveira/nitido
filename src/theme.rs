//! Cores, fontes e pequenos componentes da interface.
use eframe::egui::{self, Color32, CornerRadius, FontFamily, FontId, Pos2, Rect, Response, RichText, Sense, Stroke, StrokeKind, Ui, Vec2, pos2, vec2};
use std::sync::Arc;

pub const BG: Color32 = Color32::from_rgb(0x0C, 0x0D, 0x0F);
pub const PANEL: Color32 = Color32::from_rgb(0x15, 0x16, 0x19);
pub const CARD: Color32 = Color32::from_rgb(0x1D, 0x1F, 0x23);
pub const FIELD: Color32 = Color32::from_rgb(0x28, 0x2A, 0x30);
pub const HOVER: Color32 = Color32::from_rgb(0x33, 0x36, 0x3D);
pub const LINE: Color32 = Color32::from_rgb(0x2B, 0x2E, 0x34);
pub const TEXT: Color32 = Color32::from_rgb(0xEC, 0xED, 0xEF);
pub const MUTED: Color32 = Color32::from_rgb(0xA0, 0xA4, 0xAD);
pub const ACCENT: Color32 = Color32::from_rgb(0xF3, 0xA7, 0x3B);
pub const ON_ACCENT: Color32 = Color32::from_rgb(0x1C, 0x12, 0x04);
pub const GOOD: Color32 = Color32::from_rgb(0x5C, 0xC9, 0x8B);
pub const BAD: Color32 = Color32::from_rgb(0xF0, 0x6C, 0x62);

pub fn bold() -> FontFamily {
    FontFamily::Name("bold".into())
}
pub fn heading(t: impl Into<String>) -> RichText {
    RichText::new(t).font(FontId::new(13.0, bold())).color(TEXT)
}
pub fn muted(t: impl Into<String>) -> RichText {
    RichText::new(t).size(12.0).color(MUTED)
}

/// Dica que aparece quando o ponteiro para sobre um controle.
///
/// Desenhada direto numa camada da frente, sem abrir uma janelinha do egui: a
/// janelinha de dica derrubava o programa no Mac quando a acessibilidade
/// estava ligada (por exemplo, com um leitor de tela ou outro programa lendo a
/// interface). O texto também vai para a descrição do controle, para quem usa
/// leitor de tela.
pub trait Dica {
    fn dica(self, text: impl Into<String>) -> Self;
}
impl Dica for Response {
    fn dica(self, text: impl Into<String>) -> Self {
        let text: String = text.into();
        if text.is_empty() {
            return self;
        }
        let ctx = self.ctx.clone();
        let _ = ctx.accesskit_node_builder(self.id, |n| n.set_description(text.clone()));
        if !self.hovered() || ctx.dragged_id().is_some() || ctx.input(|i| i.pointer.any_down()) {
            return self;
        }
        const WAIT: f32 = 0.5;
        let still = ctx.input(|i| i.pointer.time_since_last_movement());
        if still < WAIT {
            ctx.request_repaint_after(std::time::Duration::from_secs_f32(WAIT - still + 0.01));
            return self;
        }
        let Some(at) = ctx.pointer_hover_pos() else { return self };
        let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Tooltip, egui::Id::unique("nitido_dica")));
        let galley = painter.layout(text, FontId::proportional(12.5), TEXT, 300.0);
        let pad = vec2(8.0, 6.0);
        let size = galley.size() + pad * 2.0;
        let screen = ctx.content_rect().shrink(4.0);
        let mut min = at + vec2(12.0, 18.0);
        if min.x + size.x > screen.right() {
            min.x = (screen.right() - size.x).max(screen.left());
        }
        if min.y + size.y > screen.bottom() {
            min.y = (at.y - size.y - 8.0).max(screen.top());
        }
        let rect = Rect::from_min_size(min, size);
        painter.rect(rect, CornerRadius::same(6), FIELD, Stroke::new(1.0, LINE), StrokeKind::Inside);
        painter.galley(rect.min + pad, galley, TEXT);
        self
    }
}

pub fn install(ctx: &egui::Context) {
    let mut f = egui::FontDefinitions::default();
    f.font_data.insert("inter".into(), Arc::new(egui::FontData::from_static(include_bytes!("../fonts/Inter-Regular.ttf"))));
    f.font_data.insert("inter-bold".into(), Arc::new(egui::FontData::from_static(include_bytes!("../fonts/Inter-SemiBold.ttf"))));
    let rest = f.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
    let with = |first: &str| [vec![first.to_string()], rest.clone()].concat();
    f.families.insert(FontFamily::Proportional, with("inter"));
    f.families.insert(bold(), with("inter-bold"));
    ctx.set_fonts(f);
    ctx.set_theme(egui::Theme::Dark);
    ctx.all_styles_mut(|s| {
        use egui::TextStyle::*;
        s.text_styles = [(Small, 11.0), (Body, 13.0), (Button, 13.0), (Heading, 17.0)]
            .into_iter()
            .map(|(k, z)| (k, FontId::new(z, FontFamily::Proportional)))
            .chain([(Monospace, FontId::new(12.0, FontFamily::Monospace))])
            .collect();
        let v = &mut s.visuals;
        v.dark_mode = true;
        v.panel_fill = PANEL;
        v.window_fill = CARD;
        v.window_stroke = Stroke::new(1.0, LINE);
        v.extreme_bg_color = FIELD;
        v.faint_bg_color = CARD;
        v.override_text_color = None;
        v.hyperlink_color = ACCENT;
        v.selection.bg_fill = ACCENT.gamma_multiply(0.35);
        v.selection.stroke = Stroke::new(1.0, TEXT);
        v.window_corner_radius = CornerRadius::same(10);
        v.menu_corner_radius = CornerRadius::same(8);
        for (w, fill, text) in [
            (&mut v.widgets.noninteractive, CARD, TEXT),
            (&mut v.widgets.inactive, FIELD, TEXT),
            (&mut v.widgets.hovered, HOVER, TEXT),
            (&mut v.widgets.active, HOVER, TEXT),
            (&mut v.widgets.open, HOVER, TEXT),
        ] {
            w.bg_fill = fill;
            w.weak_bg_fill = fill;
            w.bg_stroke = Stroke::NONE;
            w.fg_stroke = Stroke::new(1.0, text);
            w.corner_radius = CornerRadius::same(6);
            w.expansion = 0.0;
        }
        v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, LINE);
        s.spacing.item_spacing = vec2(8.0, 7.0);
        s.spacing.button_padding = vec2(10.0, 5.0);
        s.spacing.interact_size = vec2(32.0, 26.0);
        s.spacing.combo_width = 60.0;
        s.interaction.selectable_labels = false;
    });
}

/// Moldura de foco para quem navega pelo teclado.
fn focus_ring(ui: &Ui, r: &Response, rect: Rect, radius: u8) {
    if r.has_focus() {
        ui.painter().rect_stroke(rect.expand(2.0), CornerRadius::same(radius + 2), Stroke::new(1.5, ACCENT), StrokeKind::Outside);
    }
}

pub fn switch(ui: &mut Ui, on: &mut bool, name: &str) -> Response {
    let (rect, mut r) = ui.allocate_exact_size(vec2(32.0, 18.0), Sense::click());
    if r.clicked() {
        *on = !*on;
        r.mark_changed();
    }
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, *on, name));
    let t = ui.ctx().animate_bool(r.id, *on);
    let off = if r.hovered() { HOVER.lerp_to_gamma(TEXT, 0.15) } else { HOVER };
    ui.painter().rect_filled(rect, CornerRadius::same(9), off.lerp_to_gamma(ACCENT, t));
    let x = egui::lerp(rect.left() + 9.0..=rect.right() - 9.0, t);
    ui.painter().circle_filled(pos2(x, rect.center().y), 6.5, Color32::WHITE);
    focus_ring(ui, &r, rect, 9);
    r
}

/// Botões lado a lado em que só um fica ativo.
pub fn segmented<T: PartialEq + Copy>(ui: &mut Ui, value: &mut T, options: &[(T, &str)], width: f32) -> bool {
    let (rect, _) = ui.allocate_exact_size(vec2(width, 28.0), Sense::hover());
    ui.painter().rect_filled(rect, CornerRadius::same(7), FIELD);
    let w = rect.width() / options.len() as f32;
    let mut changed = false;
    let base = ui.next_auto_id();
    for (i, (v, label)) in options.iter().enumerate() {
        let cell = Rect::from_min_size(rect.min + vec2(w * i as f32, 0.0), vec2(w, rect.height())).shrink(2.0);
        let r = ui.interact(cell, base.with(i), Sense::click());
        let on = *value == *v;
        r.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, on, *label));
        if on {
            ui.painter().rect_filled(cell, CornerRadius::same(5), ACCENT);
        } else if r.hovered() {
            ui.painter().rect_filled(cell, CornerRadius::same(5), HOVER);
        }
        let color = if on { ON_ACCENT } else { TEXT };
        ui.painter().text(cell.center(), egui::Align2::CENTER_CENTER, *label, FontId::proportional(12.5), color);
        focus_ring(ui, &r, cell, 5);
        if r.clicked() && !on {
            *value = *v;
            changed = true;
        }
    }
    changed
}

/// Linha com nome, valor e barra deslizante. Duplo clique volta ao valor padrão.
pub fn slider(ui: &mut Ui, name: &str, hint: &str, v: &mut f32, range: std::ops::RangeInclusive<f32>, default: f32, enabled: bool, show: impl Fn(f32) -> String) -> bool {
    let w = ui.available_width();
    let (rect, r) = ui.allocate_exact_size(vec2(w, 36.0), if enabled { Sense::click_and_drag() } else { Sense::hover() });
    let (lo, hi) = (*range.start(), *range.end());
    let before = *v;
    let rail = Rect::from_min_max(pos2(rect.left() + 6.0, rect.bottom() - 11.0), pos2(rect.right() - 6.0, rect.bottom() - 8.0));
    if enabled {
        if let Some(p) = r.interact_pointer_pos().filter(|_| r.is_pointer_button_down_on()) {
            *v = egui::remap_clamp(p.x, rail.left()..=rail.right(), lo..=hi);
            r.request_focus();
        }
        if r.double_clicked() {
            *v = default;
        }
        if r.has_focus() {
            let step = (hi - lo) / 100.0;
            ui.memory_mut(|m| m.set_focus_lock_filter(r.id, egui::EventFilter { horizontal_arrows: true, ..Default::default() }));
            ui.input(|i| {
                let d = i.num_presses(egui::Key::ArrowRight) as f32 - i.num_presses(egui::Key::ArrowLeft) as f32;
                *v = (*v + d * step).clamp(lo, hi);
            });
        }
    }
    r.widget_info(|| egui::WidgetInfo::slider(enabled, *v as f64, name));
    let p = ui.painter();
    let text = if enabled { TEXT } else { MUTED };
    p.text(rect.left_top() + vec2(0.0, 1.0), egui::Align2::LEFT_TOP, name, FontId::proportional(12.5), text);
    p.text(rect.right_top() + vec2(0.0, 1.0), egui::Align2::RIGHT_TOP, show(*v), FontId::proportional(12.5), MUTED);
    p.rect_filled(rail, CornerRadius::same(2), HOVER);
    let x = |v: f32| egui::remap_clamp(v, lo..=hi, rail.left()..=rail.right());
    let zero = x(0f32.clamp(lo, hi));
    let (a, b) = (zero.min(x(*v)), zero.max(x(*v)));
    let tone = if enabled { ACCENT } else { MUTED.gamma_multiply(0.6) };
    p.rect_filled(Rect::from_min_max(pos2(a, rail.top()), pos2(b, rail.bottom())), CornerRadius::same(2), tone);
    let c = pos2(x(*v), rail.center().y);
    p.circle_filled(c, if r.hovered() && enabled { 7.0 } else { 6.0 }, if enabled { Color32::WHITE } else { MUTED });
    if r.has_focus() {
        p.circle_stroke(c, 9.0, Stroke::new(1.5, ACCENT));
    }
    let _ = r.dica(hint);
    *v != before
}

/// Nome à esquerda e lista de opções à direita.
pub fn pick<T: PartialEq + Copy>(ui: &mut Ui, name: &str, v: &mut T, options: &[T], label: impl Fn(T) -> &'static str) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.label(RichText::new(name).size(12.5));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            egui::ComboBox::from_id_salt(name).width(168.0).selected_text(label(*v)).show_ui(ui, |ui| {
                for o in options {
                    if ui.selectable_label(*v == *o, label(*o)).clicked() && *v != *o {
                        *v = *o;
                        changed = true;
                    }
                }
            });
        });
    });
    changed
}

pub fn toggle_row(ui: &mut Ui, name: &str, hint: &str, v: &mut bool) -> bool {
    let mut c = false;
    ui.horizontal(|ui| {
        ui.label(RichText::new(name).size(12.5)).dica(hint);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| c = switch(ui, v, name).changed());
    });
    c
}

/// Botão principal, em destaque.
pub fn primary(ui: &mut Ui, text: &str, size: Vec2, enabled: bool) -> Response {
    let (rect, r) = ui.allocate_exact_size(size, if enabled { Sense::click() } else { Sense::hover() });
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, text));
    let (fill, color) = match (enabled, r.hovered()) {
        (false, _) => (FIELD, MUTED),
        (_, true) => (ACCENT.lerp_to_gamma(Color32::WHITE, 0.18), ON_ACCENT),
        _ => (ACCENT, ON_ACCENT),
    };
    ui.painter().rect_filled(rect, CornerRadius::same(8), fill);
    ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, text, FontId::new(13.5, bold()), color);
    focus_ring(ui, &r, rect, 8);
    r
}

#[derive(Clone, Copy, PartialEq)]
pub enum Icon {
    Play,
    Pause,
    Prev,
    Next,
    Start,
    Sound,
    Mute,
    Close,
}

pub fn draw_icon(p: &egui::Painter, c: Pos2, icon: Icon, color: Color32) {
    let s = Stroke::new(1.6, color);
    let tri = |a: Pos2, b: Pos2, d: Pos2| {
        p.add(egui::Shape::convex_polygon(vec![a, b, d], color, Stroke::NONE));
    };
    let bar = |x: f32, w: f32| {
        p.rect_filled(Rect::from_center_size(c + vec2(x, 0.0), vec2(w, 12.0)), CornerRadius::same(1), color);
    };
    match icon {
        Icon::Play => tri(c + vec2(-4.5, -6.5), c + vec2(7.0, 0.0), c + vec2(-4.5, 6.5)),
        Icon::Pause => {
            bar(-3.5, 3.5);
            bar(3.5, 3.5);
        }
        Icon::Prev => {
            p.line_segment([c + vec2(2.5, -5.0), c + vec2(-2.5, 0.0)], s);
            p.line_segment([c + vec2(-2.5, 0.0), c + vec2(2.5, 5.0)], s);
        }
        Icon::Next => {
            p.line_segment([c + vec2(-2.5, -5.0), c + vec2(2.5, 0.0)], s);
            p.line_segment([c + vec2(2.5, 0.0), c + vec2(-2.5, 5.0)], s);
        }
        Icon::Start => {
            bar(-5.0, 2.0);
            tri(c + vec2(5.5, -5.5), c + vec2(-3.0, 0.0), c + vec2(5.5, 5.5));
        }
        Icon::Sound | Icon::Mute => {
            p.rect_filled(Rect::from_min_max(c + vec2(-7.0, -2.5), c + vec2(-3.0, 2.5)), CornerRadius::ZERO, color);
            p.add(egui::Shape::convex_polygon(vec![c + vec2(-4.0, -2.5), c + vec2(0.0, -6.0), c + vec2(0.0, 6.0), c + vec2(-4.0, 2.5)], color, Stroke::NONE));
            if icon == Icon::Sound {
                for r in [4.0, 7.0] {
                    let pts = (-4..=4).map(|i| c + vec2(0.5, 0.0) + r * Vec2::angled(i as f32 * 0.2)).collect();
                    p.add(egui::Shape::line(pts, Stroke::new(1.4, color)));
                }
            } else {
                p.line_segment([c + vec2(3.0, -3.0), c + vec2(8.0, 3.0)], s);
                p.line_segment([c + vec2(8.0, -3.0), c + vec2(3.0, 3.0)], s);
            }
        }
        Icon::Close => {
            p.line_segment([c + vec2(-4.0, -4.0), c + vec2(4.0, 4.0)], s);
            p.line_segment([c + vec2(4.0, -4.0), c + vec2(-4.0, 4.0)], s);
        }
    }
}

pub fn icon_button(ui: &mut Ui, icon: Icon, name: &str, enabled: bool) -> Response {
    let (rect, r) = ui.allocate_exact_size(vec2(28.0, 28.0), if enabled { Sense::click() } else { Sense::hover() });
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, name));
    if enabled && r.hovered() {
        ui.painter().rect_filled(rect, CornerRadius::same(6), HOVER);
    }
    draw_icon(ui.painter(), rect.center(), icon, if enabled { TEXT } else { MUTED.gamma_multiply(0.5) });
    focus_ring(ui, &r, rect, 6);
    r.dica(name)
}

pub fn time(t: f64) -> String {
    let t = t.max(0.0);
    let (h, m) = ((t / 3600.0) as u32, (t / 60.0) as u32 % 60);
    let s = t % 60.0;
    if h > 0 { format!("{h}:{m:02}:{s:04.1}") } else { format!("{m:02}:{s:04.1}") }.replace('.', ",")
}

pub fn wait_text(secs: f32) -> String {
    let s = secs.max(0.0) as u32;
    match s {
        0..60 => format!("{s} s"),
        60..3600 => format!("{} min {:02} s", s / 60, s % 60),
        _ => format!("{} h {:02} min", s / 3600, s / 60 % 60),
    }
}

/// Número com vírgula, sem zeros sobrando.
pub fn num(v: f64) -> String {
    let t = format!("{v:.2}");
    t.trim_end_matches('0').trim_end_matches('.').replace('.', ",")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// O Craft Anything e os leitores de tela ligam a acessibilidade: a dica do controle não pode derrubar o programa.
    #[test]
    fn slider_hint_with_accessibility_on() {
        const HINT: &str = "Mais qualidade, arquivo maior.";
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let mut v = 70.0;
        let mut seen = false;
        for frame in 0..40 {
            let mut input = egui::RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(800.0, 600.0))), ..Default::default() };
            input.time = Some(frame as f64 * 0.1);
            // Passa por cima dos três controles e depois para no segundo.
            let y = if frame < 10 { 10.0 + frame as f32 * 12.0 } else { 70.0 };
            if frame <= 10 {
                input.events.push(egui::Event::PointerMoved(pos2(620.0, y)));
            }
            let out = ctx.run_ui(input, |ui| {
                egui::Panel::right("direita").exact_size(344.0).show(ui, |ui| {
                    egui::ScrollArea::vertical().show(ui, |ui| {
                        egui::Frame::new().show(ui, |ui| {
                            for i in 0..3 {
                                slider(ui, &format!("Qualidade {i}"), HINT, &mut v, 10.0..=100.0, 70.0, true, |v| format!("{v:.0}"));
                            }
                        });
                    });
                });
            });
            let shown = out.shapes.iter().any(|c| matches!(&c.shape, egui::Shape::Text(t) if t.galley.job.text == HINT));
            if frame < 14 {
                assert!(!shown, "a dica só aparece depois que o ponteiro para (quadro {frame})");
            }
            seen |= shown;
        }
        assert!(seen, "a dica não apareceu");
    }
}
