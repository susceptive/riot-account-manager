//! Neutral colors come from the active [`Palette`]; brand and status colors
//! are shared by both themes.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use eframe::egui::{
    self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, FontTweak, Margin,
    Shadow, Stroke, TextStyle, Visuals,
};

pub const ACCENT: Color32 = Color32::from_rgb(255, 70, 85);
/// Positive actions: adding and saving.
pub const GREEN: Color32 = Color32::from_rgb(22, 163, 74);
pub const SUCCESS: Color32 = Color32::from_rgb(38, 190, 125);
pub const WARNING: Color32 = Color32::from_rgb(240, 160, 40);
pub const ERROR: Color32 = Color32::from_rgb(240, 80, 86);

pub const RADIUS: u8 = 12;
pub const CARD_RADIUS: u8 = 18;

pub struct Palette {
    pub bg: Color32,
    pub surface: Color32,
    pub surface_hi: Color32,
    pub surface_hover: Color32,
    pub field: Color32,
    pub border: Color32,
    pub border_strong: Color32,
    pub text: Color32,
    pub muted: Color32,
    pub shadow: u8,
}

const DARK: Palette = Palette {
    bg: Color32::from_rgb(13, 15, 20),
    surface: Color32::from_rgb(22, 25, 33),
    surface_hi: Color32::from_rgb(30, 34, 45),
    surface_hover: Color32::from_rgb(38, 43, 56),
    field: Color32::from_rgb(17, 19, 26),
    border: Color32::from_rgb(40, 45, 58),
    border_strong: Color32::from_rgb(60, 66, 82),
    text: Color32::from_rgb(236, 238, 243),
    muted: Color32::from_rgb(139, 146, 165),
    shadow: 150,
};

const LIGHT: Palette = Palette {
    bg: Color32::from_rgb(243, 244, 247),
    surface: Color32::from_rgb(255, 255, 255),
    surface_hi: Color32::from_rgb(238, 240, 244),
    surface_hover: Color32::from_rgb(228, 231, 238),
    field: Color32::from_rgb(248, 249, 251),
    border: Color32::from_rgb(220, 223, 230),
    border_strong: Color32::from_rgb(190, 195, 206),
    text: Color32::from_rgb(20, 22, 28),
    muted: Color32::from_rgb(96, 103, 120),
    shadow: 40,
};

static IS_LIGHT: AtomicBool = AtomicBool::new(false);

pub fn palette() -> &'static Palette {
    if IS_LIGHT.load(Ordering::Relaxed) {
        &LIGHT
    } else {
        &DARK
    }
}

pub fn is_light() -> bool {
    IS_LIGHT.load(Ordering::Relaxed)
}

pub fn bold_family() -> FontFamily {
    FontFamily::Name("bold".into())
}

pub fn font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Proportional)
}

pub fn bold(size: f32) -> FontId {
    FontId::new(size, bold_family())
}

pub fn rgb(c: [u8; 3]) -> Color32 {
    Color32::from_rgb(c[0], c[1], c[2])
}

/// Dark or light text, whichever reads better on `bg`.
pub fn on_color(bg: Color32) -> Color32 {
    let l = 0.299 * f32::from(bg.r()) + 0.587 * f32::from(bg.g()) + 0.114 * f32::from(bg.b());
    if l > 150.0 {
        Color32::from_rgb(16, 18, 24)
    } else {
        Color32::WHITE
    }
}

pub fn apply_style(ctx: &egui::Context, light: bool) {
    IS_LIGHT.store(light, Ordering::Relaxed);
    let p = palette();
    let mut v = if light {
        Visuals::light()
    } else {
        Visuals::dark()
    };
    v.panel_fill = p.bg;
    v.window_fill = p.surface;
    v.window_stroke = Stroke::new(1.0, p.border);
    v.window_corner_radius = CornerRadius::same(CARD_RADIUS);
    v.window_shadow = Shadow {
        offset: [0, 12],
        blur: 40,
        spread: 0,
        color: Color32::from_black_alpha(p.shadow),
    };
    v.popup_shadow = Shadow {
        offset: [0, 8],
        blur: 24,
        spread: 0,
        color: Color32::from_black_alpha(p.shadow),
    };
    v.menu_corner_radius = CornerRadius::same(RADIUS);
    v.extreme_bg_color = p.field;
    v.text_edit_bg_color = Some(p.field);
    v.faint_bg_color = p.surface_hi;
    v.override_text_color = Some(p.text);
    v.hyperlink_color = p.muted;
    v.error_fg_color = ERROR;
    v.warn_fg_color = WARNING;
    v.selection.bg_fill = ACCENT.gamma_multiply(0.45);
    v.selection.stroke = Stroke::new(1.5, ACCENT);

    let r = CornerRadius::same(RADIUS);
    let w = &mut v.widgets;
    w.noninteractive.bg_stroke = Stroke::new(1.0, p.border);
    w.noninteractive.corner_radius = r;
    w.noninteractive.fg_stroke = Stroke::new(1.0, p.text);
    for (state, fill, stroke) in [
        (&mut w.inactive, p.surface_hi, p.border),
        (&mut w.hovered, p.surface_hover, p.border_strong),
        (&mut w.active, p.surface_hover, ACCENT),
        (&mut w.open, p.surface_hi, p.border),
    ] {
        state.bg_fill = fill;
        state.weak_bg_fill = fill;
        state.bg_stroke = Stroke::new(1.0, stroke);
        state.corner_radius = r;
        state.fg_stroke = Stroke::new(1.5, p.text);
        state.expansion = 0.0;
    }
    // Pin egui to the chosen theme so the Windows app theme does not override it.
    let theme = if light {
        egui::Theme::Light
    } else {
        egui::Theme::Dark
    };
    ctx.set_theme(theme);
    ctx.set_visuals_of(theme, v);

    ctx.all_styles_mut(|s| {
        s.spacing.item_spacing = egui::vec2(10.0, 10.0);
        s.spacing.button_padding = egui::vec2(16.0, 9.0);
        s.spacing.interact_size = egui::vec2(40.0, 36.0);
        s.spacing.window_margin = Margin::same(24);
        s.spacing.menu_margin = Margin::same(8);
        s.spacing.combo_width = 200.0;
        // Solid bars take their own space instead of floating over content.
        s.spacing.scroll = egui::style::ScrollStyle::solid();
        s.text_styles = [
            (TextStyle::Heading, bold(26.0)),
            (TextStyle::Body, font(15.0)),
            (TextStyle::Button, font(15.0)),
            (TextStyle::Small, font(12.5)),
            (TextStyle::Monospace, FontId::monospace(14.0)),
        ]
        .into();
    });
}

/// System fonts, loaded once. Windows ships fonts for every Riot language:
/// Segoe UI (Latin, Greek, Cyrillic, Arabic, Vietnamese), Leelawadee UI (Thai)
/// and per-region CJK faces, whose order decides which Han glyph style wins.
pub struct Fonts {
    loaded: HashMap<&'static str, Arc<memmap2::Mmap>>,
}

const REGULAR: &str = "segoeui.ttf";
const SEMIBOLD: &str = "seguisb.ttf";
const THAI: &str = "LeelawUI.ttf";
const THAI_BOLD: &str = "LeelaUIb.ttf";
const ZH_CN: &str = "msyh.ttc";
const ZH_TW: &str = "msjh.ttc";
const JA: &str = "YuGothM.ttc";
const KO: &str = "malgun.ttf";

/// Segoe UI's line box (hhea ascent 2210, descent 514, per 2048 em) has far more
/// room above the caps than below the baseline, so text sits low wherever egui
/// centers its line box. Shifting the glyphs up by
/// `(ascent - cap_height / 2) - (ascent + descent) / 2 = 131 / 2048` em puts the
/// middle of the cap height on the middle of the line box.
const SEGOE_Y_OFFSET: f32 = -131.0 / 2048.0;

impl Fonts {
    pub fn load() -> Self {
        let dir = std::env::var_os("WINDIR")
            .map_or_else(|| "C:\\Windows".into(), std::path::PathBuf::from)
            .join("Fonts");
        let loaded = [REGULAR, SEMIBOLD, THAI, THAI_BOLD, ZH_CN, ZH_TW, JA, KO]
            .into_iter()
            .filter_map(|f| {
                let file = std::fs::File::open(dir.join(f)).ok()?;
                // SAFETY: system fonts are not modified while the app runs; mapping keeps
                // the multi-megabyte CJK collections out of the working set until glyphs are used.
                let map = unsafe { memmap2::Mmap::map(&file) }.ok()?;
                Some((f, Arc::new(map)))
            })
            .collect();
        Self { loaded }
    }

    pub fn definitions(&self, lang: &str) -> FontDefinitions {
        let cjk: [&str; 4] = match lang {
            "ja" => [JA, ZH_CN, ZH_TW, KO],
            "ko" => [KO, ZH_CN, JA, ZH_TW],
            "zh-TW" => [ZH_TW, ZH_CN, JA, KO],
            _ => [ZH_CN, ZH_TW, JA, KO],
        };
        let mut defs = FontDefinitions::default();
        let builtin_prop = defs
            .families
            .get(&FontFamily::Proportional)
            .cloned()
            .unwrap_or_default();

        let mut add = |name: &'static str| -> Option<String> {
            let bytes = self.loaded.get(name)?.clone();
            let mut data = FontData::from_blob(bytes, 0);
            if name == REGULAR || name == SEMIBOLD {
                data = data.tweak(FontTweak {
                    y_offset_factor: SEGOE_Y_OFFSET,
                    ..FontTweak::default()
                });
            }
            defs.font_data.insert(name.to_owned(), Arc::new(data));
            Some(name.to_owned())
        };
        let regular: Vec<String> = [REGULAR, THAI]
            .into_iter()
            .chain(cjk)
            .filter_map(&mut add)
            .collect();
        let bold: Vec<String> = [SEMIBOLD, THAI_BOLD]
            .into_iter()
            .filter_map(&mut add)
            .collect();

        let prop: Vec<String> = regular
            .iter()
            .cloned()
            .chain(builtin_prop.iter().cloned())
            .collect();
        // Bold faces first, then the regular stack for scripts without a bold face.
        let bold_stack: Vec<String> = bold.into_iter().chain(prop.iter().cloned()).collect();
        defs.families.insert(FontFamily::Proportional, prop);
        defs.families.insert(bold_family(), bold_stack);
        defs
    }
}
