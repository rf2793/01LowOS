use eframe::egui::{self, Color32, CornerRadius, Margin, RichText, Stroke, Vec2};

// Paleta refinada Obsidian / Slate com acento ciano limpo
pub const BG_BASE: Color32 = Color32::from_rgb(11, 15, 23);
pub const BG_SIDEBAR: Color32 = Color32::from_rgb(14, 20, 31);
pub const BG_SURFACE: Color32 = Color32::from_rgb(19, 27, 40);
pub const BG_SURFACE_ALT: Color32 = Color32::from_rgb(24, 34, 51);
pub const BG_SURFACE_DEEP: Color32 = Color32::from_rgb(12, 17, 26);

pub const BORDER_SUBTLE: Color32 = Color32::from_rgb(31, 43, 62);
pub const BORDER_STRONG: Color32 = Color32::from_rgb(48, 65, 92);

pub const TEXT_PRIMARY: Color32 = Color32::from_rgb(241, 245, 249);
pub const TEXT_SECONDARY: Color32 = Color32::from_rgb(148, 163, 184);
pub const TEXT_MUTED: Color32 = Color32::from_rgb(100, 116, 139);

pub const ACCENT_CYAN: Color32 = Color32::from_rgb(34, 211, 238);
pub const ACCENT_CYAN_BTN: Color32 = Color32::from_rgb(14, 116, 144);
pub const ACCENT_CYAN_SOFT_BG: Color32 = Color32::from_rgb(16, 48, 66);

pub const SUCCESS_FG: Color32 = Color32::from_rgb(52, 211, 153);
pub const SUCCESS_BG: Color32 = Color32::from_rgb(6, 59, 44);
pub const SUCCESS_BTN: Color32 = Color32::from_rgb(15, 81, 58);

pub const WARNING_FG: Color32 = Color32::from_rgb(251, 191, 36);
pub const WARNING_BG: Color32 = Color32::from_rgb(69, 36, 10);
pub const WARNING_BTN: Color32 = Color32::from_rgb(115, 58, 16);

pub const DANGER_FG: Color32 = Color32::from_rgb(251, 113, 133);
pub const DANGER_BG: Color32 = Color32::from_rgb(76, 17, 36);
pub const DANGER_BTN: Color32 = Color32::from_rgb(153, 27, 50);

pub const INFO_FG: Color32 = Color32::from_rgb(56, 189, 248);
pub const INFO_BG: Color32 = Color32::from_rgb(12, 51, 77);

pub const PURPLE_FG: Color32 = Color32::from_rgb(216, 180, 254);
pub const PURPLE_BG: Color32 = Color32::from_rgb(59, 25, 97);

pub const NEUTRAL_FG: Color32 = Color32::from_rgb(148, 163, 184);
pub const NEUTRAL_BG: Color32 = Color32::from_rgb(28, 38, 54);

pub fn configure_theme(ctx: &egui::Context) {
    let mut visuals = egui::Visuals::dark();
    visuals.window_fill = BG_BASE;
    visuals.panel_fill = BG_BASE;
    visuals.extreme_bg_color = BG_SURFACE_DEEP;
    visuals.faint_bg_color = BG_SURFACE;
    visuals.override_text_color = Some(TEXT_PRIMARY);

    visuals.widgets.noninteractive.bg_fill = BG_SURFACE;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, BORDER_SUBTLE);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, TEXT_PRIMARY);
    visuals.widgets.noninteractive.corner_radius = CornerRadius::same(6);

    visuals.widgets.inactive.bg_fill = BG_SURFACE_ALT;
    visuals.widgets.inactive.weak_bg_fill = BG_SURFACE_ALT;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, BORDER_SUBTLE);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, TEXT_PRIMARY);
    visuals.widgets.inactive.corner_radius = CornerRadius::same(6);

    visuals.widgets.hovered.bg_fill = Color32::from_rgb(35, 49, 71);
    visuals.widgets.hovered.weak_bg_fill = Color32::from_rgb(35, 49, 71);
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, BORDER_STRONG);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, Color32::WHITE);
    visuals.widgets.hovered.corner_radius = CornerRadius::same(6);

    visuals.widgets.active.bg_fill = ACCENT_CYAN_BTN;
    visuals.widgets.active.weak_bg_fill = ACCENT_CYAN_BTN;
    visuals.widgets.active.bg_stroke = Stroke::new(1.0_f32, ACCENT_CYAN);
    visuals.widgets.active.fg_stroke = Stroke::new(1.0_f32, Color32::WHITE);
    visuals.widgets.active.corner_radius = CornerRadius::same(6);

    visuals.selection.bg_fill = ACCENT_CYAN_SOFT_BG;
    visuals.selection.stroke = Stroke::new(1.0_f32, ACCENT_CYAN);

    visuals.window_corner_radius = CornerRadius::same(10);
    visuals.window_stroke = Stroke::new(1.0_f32, BORDER_STRONG);
    visuals.popup_shadow = egui::epaint::Shadow {
        offset: [0, 4],
        blur: 14,
        spread: 0,
        color: Color32::from_black_alpha(110),
    };

    ctx.set_visuals(visuals);

    let mut style = (*ctx.style()).clone();
    style.spacing.item_spacing = Vec2::new(8.0, 6.0);
    style.spacing.button_padding = Vec2::new(11.0, 5.5);
    style.spacing.indent = 16.0;
    style.spacing.scroll.bar_width = 7.0;
    style.spacing.scroll.floating = true;
    ctx.set_style(style);
}

pub fn card_frame() -> egui::Frame {
    egui::Frame::NONE
        .fill(BG_SURFACE)
        .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::same(14))
}

pub fn compact_card_frame() -> egui::Frame {
    egui::Frame::NONE
        .fill(BG_SURFACE)
        .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::symmetric(12, 10))
}

pub fn inset_frame() -> egui::Frame {
    egui::Frame::NONE
        .fill(BG_SURFACE_DEEP)
        .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::same(10))
}

pub fn pill_badge(ui: &mut egui::Ui, text: &str, foreground: Color32, background: Color32) {
    egui::Frame::NONE
        .fill(background)
        .stroke(Stroke::new(1.0_f32, foreground.linear_multiply(0.42)))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::symmetric(8, 2))
        .show(ui, |ui| {
            ui.label(RichText::new(text).color(foreground).size(11.0).strong());
        });
}

pub fn paint_left_accent_stripe(ui: &egui::Ui, rect: egui::Rect, color: Color32) {
    let stripe_rect = egui::Rect::from_min_max(
        egui::pos2(rect.min.x + 1.0, rect.min.y + 4.0),
        egui::pos2(rect.min.x + 4.0, rect.max.y - 4.0),
    );
    ui.painter()
        .rect_filled(stripe_rect, CornerRadius::same(2), color);
}

pub fn paint_status_dot(ui: &mut egui::Ui, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(8.0, 8.0), egui::Sense::hover());
    ui.painter().circle_filled(rect.center(), 3.6, color);
}

pub fn segmented_tab(ui: &mut egui::Ui, selected: bool, label: &str) -> egui::Response {
    let text_color = if selected {
        Color32::from_rgb(10, 15, 24)
    } else {
        TEXT_SECONDARY
    };
    let fill_color = if selected { ACCENT_CYAN } else { Color32::TRANSPARENT };
    let stroke = if selected {
        Stroke::NONE
    } else {
        Stroke::new(1.0_f32, BORDER_SUBTLE)
    };
    let button = egui::Button::new(RichText::new(label).size(12.5).strong().color(text_color))
        .fill(fill_color)
        .stroke(stroke)
        .corner_radius(CornerRadius::same(7));
    ui.add(button)
}

pub fn section_title(ui: &mut egui::Ui, title: &str, subtitle: &str) {
    ui.label(RichText::new(title).size(18.0).strong().color(TEXT_PRIMARY));
    if !subtitle.is_empty() {
        ui.label(RichText::new(subtitle).size(12.0).color(TEXT_SECONDARY));
    }
}

pub fn sidebar_group_label(ui: &mut egui::Ui, label: &str) {
    ui.label(
        RichText::new(label)
            .size(10.5)
            .strong()
            .color(TEXT_MUTED),
    );
}
