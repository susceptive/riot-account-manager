//! Fluent Emoji animal faces (MIT, see `assets/avatars/LICENSE`): 256 px PNGs
//! resized to the drawn pixel size.

use eframe::egui::{ColorImage, CornerRadius, Painter, Rect, epaint::RectShape, pos2, vec2};

use super::icons::cached_texture;

macro_rules! avatars {
    ($($n:literal),*) => { [$(include_bytes!(concat!("../../assets/avatars/", $n, ".png")).as_slice()),*] };
}

const AVATARS: [&[u8]; 24] = avatars!(
    "01", "02", "03", "04", "05", "06", "07", "08", "09", "10", "11", "12", "13", "14", "15", "16",
    "17", "18", "19", "20", "21", "22", "23", "24"
);

pub const COUNT: u16 = AVATARS.len() as u16;

pub fn random() -> u16 {
    getrandom::u32().map_or(0, |r| (r % u32::from(COUNT)) as u16)
}

/// Always differs from `current` (re-roll button).
pub fn random_other(current: u16) -> u16 {
    let step = 1 + getrandom::u32().map_or(0, |r| (r % u32::from(COUNT - 1)) as u16);
    (current + step) % COUNT
}

fn rasterize(index: u16, px: u32) -> ColorImage {
    let png = AVATARS[usize::from(index % COUNT)];
    let img = image::load_from_memory_with_format(png, image::ImageFormat::Png)
        .expect("bundled avatar is a valid PNG");
    let sized = image::imageops::resize(
        &img.to_rgba8(),
        px,
        px,
        image::imageops::FilterType::Lanczos3,
    );
    ColorImage::from_rgba_unmultiplied([px as usize, px as usize], sized.as_raw())
}

/// Drawn as a rounded square.
pub fn paint(painter: &Painter, index: u16, rect: Rect) {
    let side = rect.width().min(rect.height());
    let ppp = painter.ctx().pixels_per_point();
    let px = (side * ppp).round().max(1.0) as u32;
    let target = Rect::from_center_size(rect.center(), vec2(side, side));
    let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
    let radius = CornerRadius::same((side * 0.24) as u8);
    let tex = cached_texture(painter, format!("avatar-{index}-{px}"), || {
        rasterize(index, px)
    });
    painter.add(
        RectShape::filled(target, radius, eframe::egui::Color32::WHITE).with_texture(tex.id(), uv),
    );
}

#[cfg(test)]
mod tests {
    #[test]
    fn every_avatar_renders() {
        for i in 0..super::COUNT {
            let img = super::rasterize(i, 32);
            assert!(
                img.pixels().iter().all(|p| p.a() == 255),
                "avatar {i} failed to render"
            );
        }
    }
}
