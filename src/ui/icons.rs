//! Lucide icons (https://lucide.dev, ISC, see `assets/icons/LICENSE`).
//!
//! Rasterized with resvg at the physical pixel size they are drawn at so
//! strokes stay crisp at any display scale, then cached and tinted.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};

use eframe::egui::{
    Color32, ColorImage, Context, Painter, Rect, TextureHandle, TextureOptions, pos2, vec2,
};

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Icon {
    Lock,
    Gear,
    Edit,
    Play,
    Trash,
    Eye,
    EyeOff,
    Globe,
    Plus,
    Search,
    Shield,
    Check,
    Warning,
    Info,
    Sun,
    Moon,
    Video,
    Power,
    Tray,
    Key,
    Gamepad,
    ArrowUp,
    Shuffle,
    Upload,
    Download,
    Close,
    Keyboard,
    Transfer,
}

macro_rules! svg {
    ($name:literal) => {
        include_str!(concat!("../../assets/icons/", $name, ".svg"))
    };
}

fn source(icon: Icon) -> &'static str {
    match icon {
        Icon::Lock => svg!("lock"),
        Icon::Gear => svg!("settings"),
        Icon::Edit => svg!("pencil"),
        Icon::Play => svg!("play"),
        Icon::Trash => svg!("trash"),
        Icon::Eye => svg!("eye"),
        Icon::EyeOff => svg!("eye-off"),
        Icon::Globe => svg!("globe"),
        Icon::Plus => svg!("plus"),
        Icon::Search => svg!("search"),
        Icon::Shield => svg!("shield-check"),
        Icon::Check => svg!("check"),
        Icon::Warning => svg!("triangle-alert"),
        Icon::Info => svg!("info"),
        Icon::Sun => svg!("sun"),
        Icon::Moon => svg!("moon"),
        Icon::Video => svg!("video"),
        Icon::Power => svg!("power"),
        Icon::Tray => svg!("arrow-down-to-line"),
        Icon::Key => svg!("key-round"),
        Icon::Gamepad => svg!("gamepad-2"),
        Icon::ArrowUp => svg!("arrow-big-up"),
        Icon::Shuffle => svg!("shuffle"),
        Icon::Upload => svg!("upload"),
        Icon::Download => svg!("download"),
        Icon::Close => svg!("x"),
        Icon::Keyboard => svg!("keyboard"),
        Icon::Transfer => svg!("arrow-right-left"),
    }
}

/// White, so tinting can multiply it to any color.
fn rasterize(icon: Icon, px: u32) -> ColorImage {
    let svg = source(icon).replace("currentColor", "#ffffff");
    let tree = resvg::usvg::Tree::from_str(&svg, &resvg::usvg::Options::default())
        .expect("bundled icon is valid SVG");
    let mut pixmap = resvg::tiny_skia::Pixmap::new(px, px).expect("px is at least 1");
    let scale = px as f32 / tree.size().width().max(tree.size().height());
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    ColorImage::from_rgba_premultiplied([px as usize, px as usize], pixmap.data())
}

/// One GPU texture per name for the life of the app; `make` runs on first use.
pub fn cached_texture(
    ctx: &Context,
    name: String,
    make: impl FnOnce() -> ColorImage,
) -> TextureHandle {
    static CACHE: LazyLock<Mutex<HashMap<String, TextureHandle>>> = LazyLock::new(Default::default);
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(tex) = cache.get(&name) {
        return tex.clone();
    }
    let tex = ctx.load_texture(name.clone(), make(), TextureOptions::LINEAR);
    cache.insert(name, tex.clone());
    tex
}

/// Physical pixel size of a square drawn at `side` points.
pub fn physical_px(ctx: &Context, side: f32) -> u32 {
    (side * ctx.pixels_per_point()).round().max(1.0) as u32
}

/// Square of `px` physical pixels centered in `rect`, snapped to whole
/// physical pixels so a texture of exactly `px` maps 1:1 and stays sharp.
pub fn pixel_square(ctx: &Context, rect: Rect, px: u32) -> Rect {
    let ppp = ctx.pixels_per_point();
    let size = px as f32 / ppp;
    let min = ((rect.center() - vec2(size, size) / 2.0) * ppp).round() / ppp;
    Rect::from_min_size(min, vec2(size, size))
}

/// Bundled PNG scaled to `px` square with Lanczos. Bilinear sampling of the
/// full-size texture would skip source pixels when shrinking and look jagged.
pub fn resized_png(png: &[u8], px: u32) -> image::RgbaImage {
    let img = image::load_from_memory_with_format(png, image::ImageFormat::Png)
        .expect("bundled image is a valid PNG");
    image::imageops::resize(
        &img.to_rgba8(),
        px,
        px,
        image::imageops::FilterType::Lanczos3,
    )
}

pub const FULL_UV: Rect = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));

/// Centered in `rect`, sized to its shorter side.
pub fn paint(painter: &Painter, icon: Icon, rect: Rect, color: Color32) {
    let ctx = painter.ctx();
    let px = physical_px(ctx, rect.width().min(rect.height()));
    let target = pixel_square(ctx, rect, px);
    let tex = cached_texture(ctx, format!("icon-{icon:?}-{px}"), || rasterize(icon, px));
    painter.image(tex.id(), target, FULL_UV, color);
}
