//! A picture of the statistics to share: the first five of the list shown,
//! drawn as a card, then taken from the frame and saved as a PNG file.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use egui::pos2;
use egui::{Align, Align2, CornerRadius, Rect, Sense};

use crate::app::App;
use crate::stats::Row;
use crate::theme::{self, Icon};

use super::stats::say;
use super::widgets;

const SIDE: f32 = 480.0;
const ROWS: usize = 5;

type Saved = Arc<Mutex<Option<Result<PathBuf, String>>>>;

/// An open card.
pub struct Card {
    pub title: String,
    pub subtitle: String,
    pub figures: String,
    pub rows: Vec<(Row, String)>,
    /// Artists are round, and genres have no picture at all.
    pub round: bool,
    pub covers: bool,
    saving: Option<Saved>,
}

impl Card {
    pub fn new(title: String, subtitle: String, figures: String) -> Self {
        Self {
            title,
            subtitle,
            figures,
            rows: Vec::new(),
            round: false,
            covers: true,
            saving: None,
        }
    }

    pub fn with_rows(mut self, rows: impl Iterator<Item = (Row, String)>) -> Self {
        self.rows = rows.take(ROWS).collect();
        self
    }
}

/// Shows the card over the page while there is one.
pub fn show(app: &mut App, ctx: &egui::Context) {
    let Some(mut card) = app.stats_card.take() else {
        return;
    };
    let locale = app.locale;
    let palette = app.palette;
    let answer = card
        .saving
        .as_ref()
        .and_then(|saved| saved.lock().unwrap_or_else(|lock| lock.into_inner()).take());
    match answer {
        Some(Ok(path)) => {
            let saved = say(locale, "Picture saved:", "Image enregistrée :");
            app.toast(format!("{saved} {}", path.display()));
            return;
        }
        Some(Err(error)) => {
            app.toast_error(error);
            card.saving = None;
        }
        None => {}
    }
    let mut close = false;
    let response = egui::Modal::new(egui::Id::unique("stats-card"))
        .frame(egui::Frame::NONE)
        .show(ctx, |ui| {
            // The card is a square that fits, whatever the window.
            let screen = ctx.content_rect();
            let side = SIDE
                .min(screen.width() - 32.0)
                .min(screen.height() - 96.0)
                .max(200.0);
            let (rect, _) = ui.allocate_exact_size(egui::Vec2::splat(side), Sense::hover());
            paint(app, ui, rect, &card);
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                let save = say(locale, "Save the picture", "Enregistrer l'image");
                if theme::pill_button(ui, &palette, save, true).clicked() && card.saving.is_none() {
                    card.saving = Some(capture(ctx, rect));
                }
                let label = say(locale, "Close", "Fermer");
                close = theme::soft_button(ui, &palette, None, label, false).clicked();
            });
        });
    if !(close || response.should_close()) {
        app.stats_card = Some(card);
    }
}

fn paint(app: &App, ui: &mut egui::Ui, rect: Rect, card: &Card) {
    let palette = app.palette;
    let scale = rect.width() / SIDE;
    let painter = ui.painter().with_clip_rect(rect);
    painter.rect_filled(rect, CornerRadius::ZERO, palette.window);
    let mut glow = egui::Mesh::default();
    let tint = palette.accent.gamma_multiply(0.45);
    for (corner, color) in [
        (rect.left_top(), tint),
        (rect.right_top(), tint),
        (rect.right_bottom(), egui::Color32::TRANSPARENT),
        (rect.left_bottom(), egui::Color32::TRANSPARENT),
    ] {
        glow.colored_vertex(corner, color);
    }
    glow.add_triangle(0, 1, 2);
    glow.add_triangle(0, 2, 3);
    painter.add(glow);

    let left = rect.left() + 28.0 * scale;
    let right = rect.right() - 28.0 * scale;
    let line = |text: &str, font, color, width: f32, at: egui::Pos2| {
        let galley = crate::bidi::layout(&painter, text, font, color, width, 1, Some('…'));
        let x = if galley.job.halign == Align::RIGHT {
            at.x + galley.size().x
        } else {
            at.x
        };
        painter.galley(pos2(x, at.y), galley, color);
    };
    let width = right - left;
    let mut y = rect.top() + 24.0 * scale;
    line(
        &card.title,
        theme::bold(28.0 * scale),
        palette.text,
        width,
        pos2(left, y),
    );
    y += 38.0 * scale;
    line(
        &card.subtitle,
        theme::regular(14.0 * scale),
        palette.secondary,
        width,
        pos2(left, y),
    );
    y += 32.0 * scale;
    let step = 62.0 * scale;
    let cover = 48.0 * scale;
    for (index, (row, value)) in card.rows.iter().enumerate() {
        let middle = y + cover / 2.0;
        painter.text(
            pos2(left + 8.0 * scale, middle),
            Align2::CENTER_CENTER,
            (index + 1).to_string(),
            theme::bold(16.0 * scale),
            palette.secondary,
        );
        let mut x = left + 28.0 * scale;
        if card.covers {
            let art = Rect::from_min_size(pos2(x, y), egui::Vec2::splat(cover));
            let (radius, icon) = if card.round {
                (cover / 2.0, Icon::Mic)
            } else {
                (5.0 * scale, Icon::Music)
            };
            widgets::paint_cover(
                ui,
                &palette,
                row.image.as_deref(),
                art,
                radius,
                icon,
                Some(app.backend.art()),
            );
            x = art.right() + 14.0 * scale;
        }
        let value = painter.text(
            pos2(right, middle),
            Align2::RIGHT_CENTER,
            value,
            theme::medium(13.0 * scale),
            palette.text,
        );
        let room = (value.left() - 12.0 * scale - x).max(20.0);
        let top = if row.detail.is_empty() {
            middle - 10.0 * scale
        } else {
            y + 4.0 * scale
        };
        line(
            &row.name,
            theme::semibold(16.0 * scale),
            palette.text,
            room,
            pos2(x, top),
        );
        line(
            &row.detail,
            theme::regular(13.0 * scale),
            palette.secondary,
            room,
            pos2(x, y + 26.0 * scale),
        );
        y += step;
    }
    line(
        &card.figures,
        theme::medium(14.0 * scale),
        palette.text,
        width,
        pos2(left, rect.bottom() - 40.0 * scale),
    );
}

/// Takes the card out of the next frame and saves it, off the UI thread.
fn capture(ctx: &egui::Context, card: Rect) -> Saved {
    let saved = Saved::default();
    let answer = saved.clone();
    let scale = ctx.pixels_per_point();
    let waker = ctx.clone();
    ctx.request_screenshot(move |frame| {
        std::thread::spawn(move || {
            let result = save(&frame, card, scale);
            *answer.lock().unwrap_or_else(|lock| lock.into_inner()) = Some(result);
            waker.request_repaint();
        });
    });
    ctx.request_repaint();
    saved
}

fn save(frame: &egui::ColorImage, card: Rect, scale: f32) -> Result<PathBuf, String> {
    let picture = crop(frame, card, scale).ok_or("the card is out of the window")?;
    let dirs = directories::UserDirs::new().ok_or("no home folder")?;
    let folder = dirs
        .picture_dir()
        .unwrap_or_else(|| dirs.home_dir())
        .to_owned();
    std::fs::create_dir_all(&folder).map_err(|error| error.to_string())?;
    let now = jiff::ZonedDateTime::now().strftime("%Y-%m-%d-%H%M%S");
    let path = folder.join(format!("spotifast-stats-{now}.png"));
    picture.save(&path).map_err(|error| error.to_string())?;
    Ok(path)
}

fn crop(frame: &egui::ColorImage, card: Rect, scale: f32) -> Option<image::RgbaImage> {
    let [width, height] = [frame.width(), frame.height()];
    let left = (card.left() * scale).round().max(0.0) as usize;
    let top = (card.top() * scale).round().max(0.0) as usize;
    let right = ((card.right() * scale).round().max(0.0) as usize).min(width);
    let bottom = ((card.bottom() * scale).round().max(0.0) as usize).min(height);
    if left >= right || top >= bottom {
        return None;
    }
    let pixels = frame.pixels();
    let bytes: Vec<u8> = (top..bottom)
        .flat_map(|y| &pixels[y * width + left..y * width + right])
        .flat_map(|pixel| [pixel.r(), pixel.g(), pixel.b(), 255])
        .collect();
    image::RgbaImage::from_raw((right - left) as u32, (bottom - top) as u32, bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::vec2;

    #[test]
    fn the_picture_holds_the_card_and_nothing_around_it() {
        let mut frame = egui::ColorImage::filled([10, 8], egui::Color32::BLACK);
        for y in 2..6 {
            for x in 4..8 {
                frame.pixels_mut()[y * 10 + x] = egui::Color32::WHITE;
            }
        }
        let card = Rect::from_min_size(pos2(2.0, 1.0), vec2(2.0, 2.0));
        let picture = crop(&frame, card, 2.0).unwrap();
        assert_eq!(picture.dimensions(), (4, 4));
        assert!(picture.pixels().all(|pixel| pixel.0 == [255; 4]));
        let away = Rect::from_min_size(pos2(50.0, 50.0), vec2(2.0, 2.0));
        assert!(crop(&frame, away, 2.0).is_none());
    }
}
