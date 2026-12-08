use std::collections::HashMap;

use eframe::egui::{
    self, Align, Align2, Atom, Button, Color32, ColorImage, CornerRadius, Frame, Layout, Margin,
    Rect, Response, RichText, Sense, Stroke, TextEdit, TextureHandle, TextureOptions, Ui,
    load::SizedTexture, pos2, vec2,
};

use super::icons::{self, Icon};
use super::theme::{self, ACCENT, RADIUS, bold, font, on_color, palette};
use crate::games::{GAMES, Game};

pub const CONTROL_H: f32 = 44.0;
const ICON: f32 = 18.0;
const ICON_GAP: f32 = 10.0;
const PAD_X: f32 = 18.0;

fn hand(r: Response) -> Response {
    r.on_hover_cursor(egui::CursorIcon::PointingHand)
}

#[derive(Clone, Copy)]
pub enum Tone {
    Primary(Color32),
    Secondary,
    Danger,
}

/// Icon and text are centered as one group, the text by its glyph box and the
/// icon by its own box, so labels sit in the middle regardless of font or script.
pub fn button(
    ui: &mut Ui,
    icon: Option<Icon>,
    text: &str,
    tone: Tone,
    width: f32,
    height: f32,
) -> Response {
    let p = palette();
    let (fg, font_id) = match tone {
        Tone::Primary(c) => (on_color(c), bold(15.5)),
        Tone::Secondary => (p.text, font(15.0)),
        Tone::Danger => (theme::ERROR, bold(15.0)),
    };
    let font_size = font_id.size;
    let galley =
        (!text.is_empty()).then(|| ui.painter().layout_no_wrap(text.to_owned(), font_id, fg));
    let text_w = galley.as_ref().map_or(0.0, |g| g.size().x);
    let icon_w = if icon.is_some() { ICON } else { 0.0 };
    let gap = if icon.is_some() && galley.is_some() {
        ICON_GAP
    } else {
        0.0
    };
    let content_w = icon_w + gap + text_w;
    let pad = if galley.is_some() {
        PAD_X
    } else {
        (height - ICON) / 2.0
    };
    let size = vec2(width.max(content_w + 2.0 * pad), height);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    if ui.is_rect_visible(rect) {
        let hovered = resp.hovered();
        let pressed = resp.is_pointer_button_down_on();
        let (fill, stroke) = match tone {
            Tone::Primary(c) => {
                let c = if pressed {
                    c.gamma_multiply(0.85)
                } else if hovered {
                    c.lerp_to_gamma(Color32::WHITE, 0.1)
                } else {
                    c
                };
                (c, Stroke::NONE)
            }
            Tone::Secondary => {
                let fill = if hovered || pressed {
                    p.surface_hover
                } else {
                    p.surface_hi
                };
                (
                    fill,
                    Stroke::new(1.0, if hovered { p.border_strong } else { p.border }),
                )
            }
            Tone::Danger => {
                let tint = if hovered || pressed { 0.22 } else { 0.12 };
                (
                    theme::ERROR.gamma_multiply(tint),
                    Stroke::new(1.0, theme::ERROR.gamma_multiply(0.7)),
                )
            }
        };
        let painter = ui.painter();
        painter.rect(
            rect,
            CornerRadius::same(RADIUS),
            fill,
            stroke,
            egui::StrokeKind::Inside,
        );
        let mut x = rect.center().x - content_w / 2.0;
        if let Some(icon) = icon {
            let r = Rect::from_center_size(pos2(x + ICON / 2.0, rect.center().y), vec2(ICON, ICON));
            icons::paint(painter, icon, r, fg);
            x += ICON + gap;
        }
        if let Some(g) = galley {
            let y = rect.center().y - optical_center(&g, font_size);
            painter.galley(pos2(x, y.round()), g, fg);
        }
    }
    hand(resp)
}

pub fn primary_button(
    ui: &mut Ui,
    text: &str,
    color: Color32,
    width: f32,
    height: f32,
) -> Response {
    button(ui, None, text, Tone::Primary(color), width, height)
}

pub fn secondary_button(ui: &mut Ui, text: &str, width: f32, height: f32) -> Response {
    button(ui, None, text, Tone::Secondary, width, height)
}

pub fn icon_button(ui: &mut Ui, icon: Icon, tooltip: &str) -> Response {
    button(ui, Some(icon), "", Tone::Secondary, CONTROL_H, CONTROL_H).on_hover_text(tooltip)
}

pub fn link(ui: &mut Ui, icon: Option<Icon>, text: &str, color: Color32) -> Response {
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_owned(), font(14.0), color);
    let icon_w = if icon.is_some() { 15.0 + 8.0 } else { 0.0 };
    let size = vec2(icon_w + galley.size().x, galley.size().y.max(20.0));
    let (rect, r) = ui.allocate_exact_size(size, Sense::click());
    let painter = ui.painter();
    if let Some(icon) = icon {
        let ir = Rect::from_center_size(pos2(rect.left() + 7.5, rect.center().y), vec2(15.0, 15.0));
        icons::paint(painter, icon, ir, color);
    }
    let text_left = rect.left() + icon_w;
    let y = rect.center().y - optical_center(&galley, 14.0);
    let width = galley.size().x;
    painter.galley(pos2(text_left, y), galley, color);
    if r.hovered() {
        painter.hline(
            text_left..=text_left + width,
            rect.bottom(),
            Stroke::new(1.0, color),
        );
    }
    hand(r)
}

/// Vertical offset inside `galley` of the text's visual middle: halfway between
/// the baseline and the cap height, which is where the eye centers a label
/// (the line box adds descender space below and so sits too high).
fn optical_center(galley: &egui::Galley, font_size: f32) -> f32 {
    let baseline = galley
        .rows
        .first()
        .and_then(|r| r.row.glyphs.first().map(|g| r.pos.y + g.pos.y))
        .unwrap_or(galley.size().y * 0.78);
    baseline - 0.36 * font_size
}

pub fn chip(ui: &mut Ui, text: &str, selected: bool, color: Color32) -> Response {
    let (fill, fg, stroke) = if selected {
        (color, on_color(color), Stroke::NONE)
    } else {
        (
            palette().surface_hi,
            palette().muted,
            Stroke::new(1.0, palette().border),
        )
    };
    let button = Button::new(
        RichText::new(text)
            .font(if selected { bold(13.5) } else { font(13.5) })
            .color(fg),
    )
    .fill(fill)
    .stroke(stroke)
    .corner_radius(CornerRadius::same(255))
    .min_size(vec2(0.0, 32.0));
    hand(ui.add(button))
}

pub fn field_label(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).font(font(13.0)).color(palette().muted));
}

fn field<'a>(
    value: &'a mut String,
    hint: &str,
    password: bool,
    width: f32,
    left_pad: i8,
    right_pad: i8,
) -> TextEdit<'a> {
    TextEdit::singleline(value)
        .hint_text(RichText::new(hint).color(palette().muted.gamma_multiply(0.7)))
        .password(password)
        .font(font(15.5))
        .background_color(palette().field)
        .margin(Margin {
            left: left_pad,
            right: right_pad,
            top: 12,
            bottom: 12,
        })
        .desired_width(width)
}

/// `masked` renders bullets (streamer mode for usernames).
pub fn text_field(
    ui: &mut Ui,
    value: &mut String,
    hint: &str,
    width: f32,
    masked: bool,
) -> Response {
    ui.add(field(value, hint, masked, width, 14, 14))
}

/// `Radiance` -> `Ra****ce`: keeps both ends readable enough to tell accounts
/// apart without showing the whole name. Spaces stay as they are.
pub fn mask_middle(name: &str) -> String {
    let chars: Vec<char> = name.chars().collect();
    let keep = if chars.len() >= 7 { 2 } else { 1 };
    let tail = if chars.len() <= 3 { 0 } else { keep };
    chars
        .iter()
        .enumerate()
        .map(|(i, &c)| {
            if i < keep || i >= chars.len() - tail || c.is_whitespace() {
                c
            } else {
                '*'
            }
        })
        .collect()
}

/// Editable text shown through [`mask_middle`] (streamer mode for nicknames).
/// Every character maps to one character, so the cursor stays in place.
pub fn starred_field(ui: &mut Ui, value: &mut String, hint: &str, width: f32) -> Response {
    let font_id = font(15.5);
    let color = palette().text;
    let mut layouter = |ui: &Ui, buf: &dyn egui::TextBuffer, _wrap_width: f32| {
        let line_height =
            ui.fonts_mut(|f| f.row_height(&font_id)) + ui.spacing().extra_text_line_spacing;
        let mut job = egui::text::LayoutJob::simple_singleline(
            mask_middle(buf.as_str()),
            font_id.clone(),
            color,
        );
        job.keep_trailing_whitespace = true;
        for section in &mut job.sections {
            section.format.line_height = Some(line_height);
        }
        ui.fonts_mut(|f| f.layout_job(job))
    };
    ui.add(field(value, hint, false, width, 14, 14).layouter(&mut layouter))
}

pub fn search_field(ui: &mut Ui, value: &mut String, hint: &str, width: f32) -> Response {
    let r = ui.add(field(value, hint, false, width, 42, 14));
    let ir = Rect::from_center_size(
        pos2(r.rect.left() + 22.0, r.rect.center().y),
        vec2(16.0, 16.0),
    );
    icons::paint(ui.painter(), Icon::Search, ir, palette().muted);
    r
}

/// `can_reveal` adds a show/hide toggle inside the right edge; without it
/// (streamer mode) the value stays masked.
pub fn password_field(
    ui: &mut Ui,
    value: &mut String,
    show: &mut bool,
    tips: (&str, &str),
    can_reveal: bool,
) -> Response {
    let width = ui.available_width();
    if !can_reveal {
        *show = false;
        return ui.add(field(value, "", true, width, 14, 14));
    }
    let r = ui.add(field(value, "", !*show, width, 14, 46));
    let eye = Rect::from_center_size(
        pos2(r.rect.right() - 24.0, r.rect.center().y),
        vec2(32.0, 32.0),
    );
    let (icon, tip) = if *show {
        (Icon::EyeOff, tips.1)
    } else {
        (Icon::Eye, tips.0)
    };
    let toggle = hand(ui.interact(eye, ui.scope_id().with(("reveal", r.id)), Sense::click()));
    let color = if toggle.hovered() {
        palette().text
    } else {
        palette().muted
    };
    icons::paint(ui.painter(), icon, eye.shrink(7.0), color);
    if toggle.on_hover_text(tip).clicked() {
        *show = !*show;
    }
    r
}

/// Clicking anywhere on the row toggles.
pub fn toggle_row(ui: &mut Ui, icon: Icon, title: &str, body: &str, on: &mut bool) -> bool {
    const SWITCH: egui::Vec2 = egui::Vec2::new(46.0, 26.0);
    const GAP: f32 = 16.0;
    let inner = Frame::new()
        .fill(palette().field)
        .stroke(Stroke::new(
            1.0,
            if *on {
                ACCENT.gamma_multiply(0.6)
            } else {
                palette().border
            },
        ))
        .corner_radius(CornerRadius::same(RADIUS))
        .inner_margin(Margin::symmetric(16, 14))
        .show(ui, |ui| {
            let width = ui.available_width();
            ui.set_width(width);
            let text = ui
                .allocate_ui_with_layout(
                    vec2(width - SWITCH.x - GAP, 0.0),
                    Layout::top_down(Align::Min),
                    |ui| {
                        ui.spacing_mut().item_spacing.y = 3.0;
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 8.0;
                            let (ir, _) = ui.allocate_exact_size(vec2(17.0, 17.0), Sense::hover());
                            icons::paint(
                                ui.painter(),
                                icon,
                                ir,
                                if *on { ACCENT } else { palette().muted },
                            );
                            ui.label(RichText::new(title).font(bold(15.0)));
                        });
                        ui.label(RichText::new(body).font(font(13.0)).color(palette().muted));
                    },
                )
                .response
                .rect;
            let center = pos2(ui.max_rect().right() - SWITCH.x / 2.0, text.center().y);
            paint_switch(
                ui,
                Rect::from_center_size(center, SWITCH),
                *on,
                ui.scope_id().with(("switch", title)),
            );
        });
    let clicked = hand(ui.interact(
        inner.response.rect,
        ui.scope_id().with(("toggle", title)),
        Sense::click(),
    ))
    .clicked();
    if clicked {
        *on = !*on;
    }
    clicked
}

fn paint_switch(ui: &Ui, rect: Rect, on: bool, id: egui::Id) {
    let t = ui.ctx().animate_bool_responsive(id, on);
    let p = ui.painter();
    let track = palette().border_strong.lerp_to_gamma(ACCENT, t);
    p.rect_filled(rect, CornerRadius::same(13), track);
    let x = egui::lerp((rect.left() + 13.0)..=(rect.right() - 13.0), t);
    p.circle_filled(pos2(x, rect.center().y), 10.0, Color32::WHITE);
}

/// Sun on the left, moon on the right; the knob sits on the active theme.
pub fn theme_switch(ui: &mut Ui, light: &mut bool, tip: &str) -> bool {
    let (rect, resp) =
        ui.allocate_exact_size(vec2(2.0 * CONTROL_H + 8.0, CONTROL_H), Sense::click());
    let resp = hand(resp).on_hover_text(tip);
    let clicked = resp.clicked();
    if clicked {
        *light = !*light;
    }
    let dark = ui.ctx().animate_bool_responsive(resp.id, !*light);
    let p = ui.painter();
    let r = rect.height() / 2.0;
    let border = if resp.hovered() {
        palette().border_strong
    } else {
        palette().border
    };
    p.rect(
        rect,
        CornerRadius::same(r as u8),
        palette().surface_hi,
        Stroke::new(1.0, border),
        egui::StrokeKind::Inside,
    );
    let sun = pos2(rect.left() + r, rect.center().y);
    let moon = pos2(rect.right() - r, rect.center().y);
    p.circle_filled(sun.lerp(moon, dark), r - 5.0, ACCENT);
    for (icon, at, active) in [(Icon::Sun, sun, 1.0 - dark), (Icon::Moon, moon, dark)] {
        let color = palette().muted.lerp_to_gamma(Color32::WHITE, active);
        icons::paint(p, icon, Rect::from_center_size(at, vec2(18.0, 18.0)), color);
    }
    clicked
}

/// Secondary on the left, primary on the right, equal widths.
pub fn button_pair(
    ui: &mut Ui,
    secondary: &str,
    primary: &str,
    primary_color: Color32,
) -> (bool, bool) {
    let gap = ui.spacing().item_spacing.x;
    let w = (ui.available_width() - gap) / 2.0;
    ui.horizontal(|ui| {
        let a = secondary_button(ui, secondary, w, CONTROL_H).clicked();
        let b = primary_button(ui, primary, primary_color, w, CONTROL_H).clicked();
        (a, b)
    })
    .inner
}

pub fn button_pair_icon(
    ui: &mut Ui,
    secondary: &str,
    icon: Icon,
    primary: &str,
    primary_color: Color32,
) -> (bool, bool) {
    let gap = ui.spacing().item_spacing.x;
    let w = (ui.available_width() - gap) / 2.0;
    ui.horizontal(|ui| {
        let a = secondary_button(ui, secondary, w, CONTROL_H).clicked();
        let b = button(
            ui,
            Some(icon),
            primary,
            Tone::Primary(primary_color),
            w,
            CONTROL_H,
        )
        .clicked();
        (a, b)
    })
    .inner
}

/// Sized to the window so dialogs and forms stay usable when it is small.
pub fn fit_scroll<R>(ui: &mut Ui, reserve: f32, add: impl FnOnce(&mut Ui) -> R) -> R {
    let max_h = (ui.ctx().content_rect().height() - reserve).max(160.0);
    egui::ScrollArea::vertical()
        .max_height(max_h)
        .auto_shrink([false, true])
        .show(ui, add)
        .inner
}

/// Full color for installed, up-to-date games, grayscale otherwise.
pub struct GameIcons(HashMap<&'static str, (TextureHandle, TextureHandle)>);

impl GameIcons {
    pub fn load(ctx: &egui::Context) -> Self {
        let map = GAMES
            .iter()
            .map(|g| {
                let img = image::load_from_memory_with_format(g.icon, image::ImageFormat::Png)
                    .expect("bundled game icon is a valid PNG")
                    .to_rgba8();
                let size = [img.width() as usize, img.height() as usize];
                let color = ColorImage::from_rgba_unmultiplied(size, &img);
                let gray: Vec<u8> = img
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .flat_map(|p| {
                        let l = (0.299 * f32::from(p[0])
                            + 0.587 * f32::from(p[1])
                            + 0.114 * f32::from(p[2])) as u8;
                        let dim = (f32::from(l) * 0.55) as u8;
                        [dim, dim, dim, p[3]]
                    })
                    .collect();
                let gray = ColorImage::from_rgba_unmultiplied(size, &gray);
                (
                    g.id,
                    (
                        ctx.load_texture(g.id, color, TextureOptions::LINEAR),
                        ctx.load_texture(format!("{}-gray", g.id), gray, TextureOptions::LINEAR),
                    ),
                )
            })
            .collect();
        Self(map)
    }

    fn texture(&self, game: &Game, ready: bool) -> &TextureHandle {
        let (color, gray) = &self.0[game.id];
        if ready { color } else { gray }
    }

    pub fn atom(&self, game: &Game, size: f32, ready: bool) -> Atom<'static> {
        let tex = self.texture(game, ready);
        egui::Image::from_texture(SizedTexture::new(tex.id(), vec2(size, size))).into()
    }

    pub fn paint(&self, ui: &Ui, game: &Game, rect: Rect, ready: bool) {
        let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
        let tex = self.texture(game, ready);
        ui.painter().image(tex.id(), rect, uv, Color32::WHITE);
    }
}

/// `status(game)` gives the reason a game is not installed or not up to date;
/// those games are grayed out with the reason as tooltip.
pub fn game_picker<'s>(
    ui: &mut Ui,
    icons: &GameIcons,
    id_salt: impl std::hash::Hash + std::fmt::Debug,
    current: &Game,
    width: f32,
    status: impl Fn(&Game) -> Option<&'s str>,
) -> Option<&'static str> {
    let mut picked = None;
    let label = |g: &Game, icon: f32| {
        let ready = status(g).is_none();
        let text = RichText::new(g.name).font(font(14.5)).color(if ready {
            palette().text
        } else {
            palette().muted
        });
        (icons.atom(g, icon, ready), text)
    };
    ui.scope(|ui| {
        ui.spacing_mut().button_padding = vec2(12.0, 10.0);
        let r = egui::ComboBox::from_id_salt(id_salt)
            .width(width)
            .height(GAMES.len() as f32 * 48.0 + 16.0)
            .selected_text(label(current, 22.0))
            .show_ui(ui, |ui| {
                for g in GAMES {
                    let item = Button::selectable(g.id == current.id, label(g, 26.0))
                        .min_size(vec2(width - 12.0, 40.0));
                    let mut r = hand(ui.add(item));
                    if let Some(reason) = status(g) {
                        r = r.on_hover_text(reason);
                    }
                    if r.clicked() {
                        picked = Some(g.id);
                    }
                }
            });
        if let Some(reason) = status(current) {
            r.response.on_hover_text(reason);
        }
    });
    picked
}

pub fn avatar(ui: &mut Ui, initial: &str, color: Color32, size: f32) {
    let (rect, _) = ui.allocate_exact_size(vec2(size, size), Sense::hover());
    let p = ui.painter();
    p.circle_filled(rect.center(), size / 2.0, color.gamma_multiply(0.18));
    p.circle_stroke(
        rect.center(),
        size / 2.0 - 0.75,
        Stroke::new(1.5, color.gamma_multiply(0.9)),
    );
    p.text(
        rect.center(),
        Align2::CENTER_CENTER,
        initial,
        bold(size * 0.42),
        color,
    );
}

/// Same artwork as the exe and tray icon.
pub fn logo(ui: &mut Ui, tex: &TextureHandle, size: f32) {
    ui.add(egui::Image::from_texture(SizedTexture::new(
        tex.id(),
        vec2(size, size),
    )));
}

pub fn load_logo(ctx: &egui::Context) -> TextureHandle {
    let img = image::load_from_memory_with_format(
        include_bytes!("../../assets/app.png"),
        image::ImageFormat::Png,
    )
    .expect("embedded app.png is valid")
    .to_rgba8();
    let color =
        ColorImage::from_rgba_unmultiplied([img.width() as usize, img.height() as usize], &img);
    ctx.load_texture("app-logo", color, TextureOptions::LINEAR)
}

pub fn callout(ui: &mut Ui, icon: Icon, text: &str, color: Color32) {
    Frame::new()
        .fill(color.gamma_multiply(0.10))
        .stroke(Stroke::new(1.0, color.gamma_multiply(0.40)))
        .corner_radius(CornerRadius::same(RADIUS))
        .inner_margin(Margin::symmetric(14, 11))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                let (ir, _) = ui.allocate_exact_size(vec2(18.0, 18.0), Sense::hover());
                icons::paint(ui.painter(), icon, ir, color);
                ui.add(
                    egui::Label::new(RichText::new(text).color(palette().text).font(font(14.0)))
                        .wrap(),
                );
            });
        });
}

pub fn modal_frame() -> Frame {
    Frame::new()
        .fill(theme::palette().surface)
        .stroke(Stroke::new(1.0, palette().border))
        .corner_radius(CornerRadius::same(theme::CARD_RADIUS))
        .inner_margin(Margin::same(28))
        .shadow(egui::Shadow {
            offset: [0, 18],
            blur: 56,
            spread: 0,
            color: Color32::from_black_alpha(170),
        })
}

pub fn modal_header(ui: &mut Ui, title: &str, subtitle: Option<&str>) {
    ui.vertical_centered(|ui| {
        ui.label(RichText::new(title).font(bold(21.0)));
        if let Some(s) = subtitle {
            ui.label(RichText::new(s).font(font(14.0)).color(palette().muted));
        }
    });
    ui.add_space(8.0);
}

pub fn centered_column<R>(ui: &mut Ui, width: f32, add: impl FnOnce(&mut Ui) -> R) -> R {
    let width = width.min(ui.available_width());
    let pad = ((ui.available_width() - width) / 2.0).max(0.0);
    ui.horizontal_top(|ui| {
        ui.add_space(pad);
        ui.allocate_ui_with_layout(
            vec2(width, ui.available_height()),
            Layout::top_down(Align::Min),
            |ui| {
                ui.set_width(width);
                add(ui)
            },
        )
        .inner
    })
    .inner
}
