//! The music full screen the F key opens.
//!
//! A native take on the default mode of the Spicetify "Full Screen" extension
//! (daksh2k/Spicetify-stuff): the cover, the song and its controls in one
//! column, the lyrics beside it, the next song at the top right, a clock to
//! pin at the top, and the playing context while the pointer moves. The
//! sizes, breakpoints and times below are the extension's own. The next song
//! always shows, and the words start under it.

use std::sync::Arc;

use egui::emath::easing;
use egui::{
    Align, Align2, Color32, CornerRadius, Frame, Galley, Id, Layout, Rect, Sense, UiBuilder, Vec2,
    pos2, vec2,
};

use crate::app::{App, NowPlaying};
use crate::i18n::{gettext, pgettext};
use crate::model::{Action, Loadable, Page};
use crate::player::RepeatMode;
use crate::theme::{self, Icon};

use super::widgets;

/// How long the column takes to move aside for the lyrics, or back.
const MOVE_TIME: f32 = 0.8;
/// How long the next song takes to slide in.
const NEXT_TIME: f32 = 0.75;
/// How far outside the window the next song waits.
const NEXT_AWAY: f32 = 750.0;
const NEXT_TOP: f32 = 40.0;
const NEXT_HEIGHT: f32 = 102.0;
/// What the next song takes from the top, with a gap before the words.
const NEXT_ROOM: f32 = NEXT_TOP + NEXT_HEIGHT + 16.0;
/// The clock's card, at the top in the middle.
const CLOCK_TOP: f32 = 20.0;
const CLOCK_HEIGHT: f32 = 70.0;
/// Half the card's width at most, its pin included.
const CLOCK_HALF: f32 = 70.0;
/// What the pinned time takes from the top.
const CLOCK_ROOM: f32 = 76.0;
/// How long the clock stays once the pointer leaves the top, unless pinned.
const CLOCK_FOR: f64 = 3.0;
/// How long the pointer rests before the context fades and it hides.
const CONTEXT_FOR: f64 = 3.0;
const CURSOR_FOR: f64 = 2.0;
/// The lyrics are 85% of the window high, from 7.5% down.
const LYRICS_TOP: f32 = 0.075;
const LYRICS_HEIGHT: f32 = 0.85;

const PRIMARY: Color32 = Color32::WHITE;

fn faded(alpha: f32) -> Color32 {
    Color32::WHITE.gamma_multiply(alpha)
}

fn lerp(from: f32, to: f32, t: f32) -> f32 {
    from + (to - from) * t
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Sizes {
    art: f32,
    items: f32,
    title: f32,
    secondary: f32,
}

/// The extension's sizes for a window this wide, with the lyrics beside the
/// column or with the column alone.
fn sizes(width: f32, lyrics: bool) -> Sizes {
    let (art, items, title, secondary) = match (lyrics, width) {
        (true, w) if w <= 992.0 => (350.0, 330.0, 36.0, 20.0),
        (true, w) if w <= 1200.0 => (400.0, 380.0, 38.0, 20.0),
        (true, w) if w <= 1400.0 => (450.0, 430.0, 38.0, 20.0),
        (true, _) => (500.0, 480.0, 40.0, 23.0),
        (false, w) if w <= 992.0 => (450.0, 430.0, 38.0, 21.0),
        (false, w) if w <= 1200.0 => (500.0, 480.0, 40.0, 23.0),
        (false, w) if w <= 1400.0 => (550.0, 530.0, 45.0, 26.0),
        (false, _) => (600.0, 580.0, 50.0, 28.0),
    };
    Sizes {
        art,
        items,
        title,
        secondary,
    }
}

/// Where the column and the lyrics go.
#[derive(Clone, Copy, Debug)]
struct Arrangement {
    /// The middle of the column.
    center: egui::Pos2,
    /// The highest the column may start.
    top: f32,
    /// The room the column may take.
    room: Vec2,
    sizes: Sizes,
    lyrics: Rect,
}

/// `t` runs from the column alone (0) to the lyrics shown (1). A window
/// taller than it is wide puts the lyrics under the column. `next` and
/// `clock` are what the next song and the pinned clock take from the top.
fn arrange(rect: Rect, t: f32, next: f32, clock: f32) -> Arrangement {
    let taken = next.max(clock);
    let (w, h) = (rect.width(), rect.height());
    let alone = sizes(w, false);
    let beside = sizes(w, true);
    let mix = |a: f32, b: f32| lerp(a, b, t);
    let mut mixed = Sizes {
        art: mix(alone.art, beside.art),
        items: mix(alone.items, beside.items),
        // Whole points, so the move doesn't fill the atlas with letters.
        title: mix(alone.title, beside.title).round(),
        secondary: mix(alone.secondary, beside.secondary).round(),
    };
    if w <= 900.0 || h <= 900.0 {
        mixed.title = mixed.title.min(35.0);
    }
    if w < h {
        mixed.art = mix(400.0, 350.0);
        // Everything shares one column here, so it all starts lower.
        let top = rect.top() + taken;
        let h = h - taken;
        return Arrangement {
            center: pos2(rect.center().x, top + mix(h * 0.5, h * 0.25 + 10.0)),
            top,
            room: vec2(w - 48.0, mix(h, h * 0.5) - 20.0),
            sizes: mixed,
            lyrics: Rect::from_min_max(
                pos2(rect.left() + 32.0, top + h * 0.525),
                pos2(rect.right() - 32.0, rect.bottom() - 12.0),
            ),
        };
    }
    // Alone, the cover is right under the clock; beside the words it is not.
    let above = mix(clock, 0.0).max(24.0);
    Arrangement {
        center: pos2(rect.left() + w * mix(0.5, 0.25), rect.center().y),
        top: rect.top() + above,
        room: vec2(w * 0.5 - 48.0, h - 24.0 - above),
        sizes: mixed,
        lyrics: Rect::from_min_max(
            pos2(rect.center().x, rect.top() + (h * LYRICS_TOP).max(taken)),
            pos2(
                rect.right() - 50.0,
                rect.top() + h * (LYRICS_TOP + LYRICS_HEIGHT),
            ),
        ),
    }
}

/// The widest the cover gets: the extension's is the window's height less
/// 300 points.
fn cover_most(height: f32, place: &Arrangement) -> f32 {
    (height - 300.0)
        .clamp(300.0, place.sizes.art.max(300.0))
        .min(place.room.x)
}

/// Where the next song goes: clear of the clock, and of the cover when that
/// is beside it.
fn next_area(stage: Rect, place: &Arrangement) -> Rect {
    let right = stage.right() - 20.0;
    let mut left =
        (right - (stage.width() * 0.4).min(600.0)).max(stage.center().x + CLOCK_HALF + 12.0);
    if stage.width() >= stage.height() {
        left = left.max(place.center.x + cover_most(stage.height(), place) / 2.0 + 24.0);
    }
    Rect::from_min_max(
        pos2(left.min(right - 150.0), stage.top() + NEXT_TOP),
        pos2(right, stage.top() + NEXT_TOP + NEXT_HEIGHT),
    )
}

fn moved_id() -> Id {
    Id::unique("fullscreen-pointer-moved")
}

fn words_id() -> Id {
    Id::unique("fullscreen-words")
}

fn clock_id() -> Id {
    Id::unique("fullscreen-clock")
}

/// Called as the view opens: the context and the clock show first, then fade.
pub fn entered(ctx: &egui::Context) {
    ctx.data_mut(|data| {
        // Not a time yet: the first frame starts the clock.
        data.insert_temp(moved_id(), f64::NAN);
        data.insert_temp(clock_id(), f64::NAN);
        data.remove::<bool>(words_id());
    });
}

/// How long ago the pointer last moved over the view.
fn pointer_rest(ctx: &egui::Context) -> f64 {
    let (now, active) = ctx.input(|input| {
        (
            input.time,
            input.pointer.delta() != Vec2::ZERO || input.pointer.any_down(),
        )
    });
    let last = ctx.data(|data| data.get_temp::<f64>(moved_id()));
    match last {
        Some(last) if !active && !last.is_nan() => now - last,
        // Never moved: nothing to wait for, so nothing to draw again.
        None if !active => f64::INFINITY,
        _ => {
            ctx.data_mut(|data| data.insert_temp(moved_id(), now));
            0.0
        }
    }
}

/// Whether there are words to make room for. While the next song's lyrics
/// load, the column stays where the last song left it.
fn has_words(app: &App, ctx: &egui::Context) -> bool {
    if app.fullscreen_lyrics_hidden {
        return false;
    }
    let known = match &app.lyrics {
        Loadable::Loaded(Some(lyrics)) => !lyrics.instrumental && lyrics.lines.len() > 1,
        Loadable::Loaded(None) | Loadable::Failed(_) => false,
        Loadable::NotLoaded | Loadable::Loading => {
            return ctx
                .data(|data| data.get_temp::<bool>(words_id()))
                .unwrap_or(false);
        }
    };
    ctx.data_mut(|data| data.insert_temp(words_id(), known));
    known
}

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    egui::CentralPanel::default()
        .frame(Frame::new().fill(theme::Palette::dark().window))
        .show(ui, |ui| view(app, ui));
}

fn view(app: &mut App, ui: &mut egui::Ui) {
    let ctx = ui.ctx().clone();
    let rect = ui.max_rect();
    super::lyrics::background(app, ui, rect);

    // As in the extension, a double click on nothing leaves.
    let back = ui.interact(rect, ui.scope_id().with("fullscreen-back"), Sense::click());
    if back.double_clicked() {
        app.actions.push(Action::SetLyricsFullscreen(false));
    }

    let rest = pointer_rest(&ctx);
    if let Some(next) = [CURSOR_FOR, CONTEXT_FOR].into_iter().find(|at| rest < *at) {
        ctx.request_repaint_after(std::time::Duration::from_secs_f64(next - rest + 0.01));
    }
    if rest >= CURSOR_FOR {
        ctx.set_cursor_icon(egui::CursorIcon::None);
    }

    let Some(now) = app.now_playing() else {
        ui.painter().text(
            rect.center(),
            Align2::CENTER_CENTER,
            gettext(app.locale, "Nothing playing"),
            theme::semibold(24.0),
            faded(0.7),
        );
        corner(app, ui, rect, rest);
        clock(app, ui, rect, rest);
        return;
    };
    if now.playing {
        // The time played.
        ctx.request_repaint_after(std::time::Duration::from_millis(250));
    }

    let mut stage = rect;
    if app.show_queue_panel {
        let width = app
            .settings
            .queue_width
            .clamp(
                super::queue::FULLSCREEN_COLUMN_MIN,
                super::queue::FULLSCREEN_COLUMN_MAX,
            )
            .min(rect.width() * 0.45);
        let panel = Rect::from_min_max(
            pos2(rect.right() - width - 32.0, rect.top() + 24.0),
            pos2(rect.right() - 16.0, rect.bottom() - 24.0),
        );
        ui.painter()
            .rect_filled(panel, CornerRadius::same(10), Color32::from_black_alpha(90));
        let mut queue = ui.new_child(UiBuilder::new().max_rect(panel.shrink(8.0)));
        super::queue::fullscreen_column(app, &mut queue);
        stage.max.x = panel.left() - 8.0;
    }

    let words = has_words(app, &ctx);
    let t = ctx.animate_bool_with_time_and_easing(
        Id::unique("fullscreen-move"),
        words,
        crate::motion::seconds(&ctx, MOVE_TIME),
        easing::cubic_in_out,
    );
    let next = upcoming(app);
    let next_shown = ctx.animate_bool_with_time_and_easing(
        Id::unique("fullscreen-next"),
        next.is_some(),
        crate::motion::seconds(&ctx, NEXT_TIME),
        easing::cubic_in_out,
    );
    let pinned = ctx.animate_bool_with_time_and_easing(
        Id::unique("fullscreen-clock-room"),
        app.settings.fullscreen_clock_pinned,
        crate::motion::seconds(&ctx, MOVE_TIME),
        easing::cubic_in_out,
    );
    let place = arrange(stage, t, NEXT_ROOM * next_shown, CLOCK_ROOM * pinned);
    if words && t > 0.0 {
        // The words come in from the right as the column makes room.
        let area = place.lyrics.translate(vec2((1.0 - t) * 1000.0, 0.0));
        let align = if stage.width() < stage.height() {
            Align::Center
        } else {
            Align::Max
        };
        let mut lyrics = ui.new_child(
            UiBuilder::new()
                .max_rect(area)
                .layout(Layout::top_down(align)),
        );
        lyrics.set_clip_rect(area.intersect(rect));
        lyrics.multiply_opacity(t);
        super::lyrics::fullscreen_contents(app, &mut lyrics, align);
    }
    column(app, ui, &now, place, words);
    context(app, ui, stage, rest);
    let colour = cover_colour(app, &now);
    volume(app, ui, rect, &now, colour);
    if let Some(next) = next {
        next_song(app, ui, next_area(stage, &place), next, next_shown);
    }
    corner(app, ui, rect, rest);
    clock(app, ui, stage, rest);
}

/// Text laid out around its middle.
struct Block {
    galley: Arc<Galley>,
}

impl Block {
    fn new(
        ui: &egui::Ui,
        text: &str,
        font: egui::FontId,
        color: Color32,
        width: f32,
        rows: usize,
    ) -> Self {
        let galley = if crate::bidi::is_rtl(text) {
            crate::bidi::layout(ui.painter(), text, font, color, width, rows, Some('…'))
        } else {
            let mut job = egui::text::LayoutJob::simple(text.to_owned(), font, color, width);
            job.halign = Align::Center;
            job.wrap.max_rows = rows;
            job.wrap.break_anywhere = false;
            job.wrap.overflow_character = Some('…');
            ui.painter().layout_job(job)
        };
        Self { galley }
    }

    fn height(&self) -> f32 {
        self.galley.size().y
    }

    fn rect(&self, center: f32, top: f32) -> Rect {
        let size = self.galley.size();
        Rect::from_min_size(pos2(center - size.x / 2.0, top), size)
    }

    fn paint(&self, ui: &egui::Ui, rect: Rect) {
        let x = match self.galley.job.halign {
            Align::Min => rect.left(),
            Align::Center => rect.center().x,
            Align::Max => rect.right(),
        };
        ui.painter()
            .galley(pos2(x, rect.top()), self.galley.clone(), PRIMARY);
    }

    /// Paints the text for reading only, screen readers included.
    fn plain(&self, ui: &egui::Ui, id: Id, rect: Rect, label: &str) {
        let response = ui.interact(rect, id, Sense::hover());
        response.widget_info(|| {
            egui::WidgetInfo::labeled(egui::Role::Label, ui.is_enabled(), label.to_owned())
        });
        self.paint(ui, rect);
    }

    /// Paints the text as a link: underlined under the pointer.
    fn link(&self, ui: &egui::Ui, id: Id, rect: Rect, label: &str) -> bool {
        let response = ui
            .interact(rect, id, Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        response.widget_info(|| {
            egui::WidgetInfo::labeled(egui::Role::Link, ui.is_enabled(), label.to_owned())
        });
        self.paint(ui, rect);
        if response.hovered() || response.has_focus() {
            ui.painter().hline(
                rect.x_range(),
                rect.bottom() - 2.0,
                egui::Stroke::new(1.5, PRIMARY),
            );
        }
        response.clicked()
    }
}

/// The colour the extension takes from the cover for active controls.
fn cover_colour(app: &App, now: &NowPlaying) -> Color32 {
    now.art_small
        .as_ref()
        .or(now.art_url.as_ref())
        .and_then(|url| app.accents.get(url).copied())
        .unwrap_or(Color32::from_gray(175))
}

const CONTROLS_HEIGHT: f32 = 30.0;
const PROGRESS_HEIGHT: f32 = 26.0;

fn column(app: &mut App, ui: &mut egui::Ui, now: &NowPlaying, place: Arrangement, words: bool) {
    let Arrangement {
        center,
        room,
        sizes,
        ..
    } = place;
    let window = ui.max_rect();
    let items = sizes.items.min(room.x);
    let title_font = if sizes.title > 35.0 {
        theme::bold(sizes.title)
    } else {
        theme::semibold(sizes.title)
    };
    let title = Block::new(ui, &now.title, title_font, PRIMARY, items, 3);
    let names = if now.artists.is_empty() {
        now.subtitle.clone()
    } else {
        now.artists
            .iter()
            .map(|artist| artist.name.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    };
    let artist_font = theme::medium(sizes.secondary);
    let artist = Block::new(ui, &names, artist_font.clone(), faded(0.7), items, 2);
    let album = (!now.album_name.is_empty() && !now.is_episode).then(|| {
        Block::new(
            ui,
            &now.album_name,
            theme::regular(sizes.secondary),
            faded(0.5),
            items,
            2,
        )
    });
    let details = 30.0
        + title.height()
        + artist.height()
        + album.as_ref().map_or(0.0, Block::height)
        + 15.0
        + CONTROLS_HEIGHT
        + 5.0
        + PROGRESS_HEIGHT;
    // A short window or a long title gives the cover less than its most, so
    // the controls always show.
    let side = cover_most(window.height(), &place)
        .min(room.y - details)
        .max(96.0);

    let mut y = (center.y - (side + details) / 2.0).max(place.top);
    let cover = Rect::from_min_size(pos2(center.x - side / 2.0, y), Vec2::splat(side));
    ui.painter().add(
        egui::epaint::Shadow {
            offset: [0, 4],
            blur: 12,
            spread: 0,
            color: Color32::from_black_alpha(153),
        }
        .as_shape(
            cover.shrink(side * 0.03).translate(vec2(0.0, side * 0.03)),
            8.0,
        ),
    );
    widgets::playing_cover(
        ui,
        &theme::Palette::dark(),
        app.backend.art(),
        "fullscreen-lyrics",
        now.art_url.as_deref().or(now.art_small.as_deref()),
        cover,
        8.0,
    );
    let art = now.art_url.is_some() || now.art_small.is_some();
    super::lyrics::cover_opens_immersive(app, ui, cover, art);
    y = cover.bottom() + 30.0;

    let album_page = now
        .album_id
        .clone()
        .map(Page::Album)
        .or_else(|| now.show_id.clone().map(Page::Show));
    let id = ui.scope_id();
    let area = title.rect(center.x, y);
    match &album_page {
        Some(page) => {
            if title.link(ui, id.with("fullscreen-title"), area, &now.title) {
                app.actions.push(Action::Open(page.clone()));
            }
        }
        None => title.plain(ui, id.with("fullscreen-title"), area, &now.title),
    }
    y += title.height();
    artists(app, ui, now, &artist, &artist_font, center.x, y, items);
    y += artist.height();
    if let Some(album) = &album {
        let area = album.rect(center.x, y);
        match &album_page {
            Some(page) => {
                if album.link(ui, id.with("fullscreen-album"), area, &now.album_name) {
                    app.actions.push(Action::Open(page.clone()));
                }
            }
            None => album.plain(ui, id.with("fullscreen-album"), area, &now.album_name),
        }
        y += album.height();
    }
    y += 15.0;

    // 28% of the window wide, but never too narrow for seven buttons.
    let width = (window.width() * 0.28).clamp(260.0, items.max(260.0));
    let row = Rect::from_min_size(
        pos2(center.x - width / 2.0, y),
        vec2(width, CONTROLS_HEIGHT),
    );
    let colour = cover_colour(app, now);
    controls(app, ui, now, row, colour);
    let row = Rect::from_min_size(
        pos2(row.left(), row.bottom() + 5.0),
        vec2(width, PROGRESS_HEIGHT),
    );
    progress(app, ui, now, row, colour);
    if !words {
        status(app, ui, pos2(center.x, row.bottom() + 8.0));
    }
}

/// Why there are no words, quietly under the controls.
fn status(app: &mut App, ui: &mut egui::Ui, top: egui::Pos2) {
    if app.fullscreen_lyrics_hidden {
        return;
    }
    let locale = app.locale;
    let (heading, detail) = match &app.lyrics {
        Loadable::Loaded(Some(lyrics)) if !lyrics.instrumental => return,
        Loadable::Loaded(Some(_)) => (
            gettext(locale, "Instrumental").into_owned(),
            gettext(locale, "No timed lyrics for this track.").into_owned(),
        ),
        Loadable::Loaded(None) => (
            gettext(locale, "No lyrics").into_owned(),
            gettext(locale, "No lyrics found for this track.").into_owned(),
        ),
        Loadable::Failed(error) => (
            gettext(locale, "Couldn't fetch the lyrics: {error}").replace("{error}", error),
            String::new(),
        ),
        Loadable::NotLoaded | Loadable::Loading => {
            (gettext(locale, "Loading…").into_owned(), String::new())
        }
    };
    let heading = ui.painter().text(
        top,
        Align2::CENTER_TOP,
        heading,
        theme::semibold(13.0),
        faded(0.7),
    );
    let below = pos2(top.x, heading.bottom() + 4.0);
    if matches!(app.lyrics, Loadable::Failed(_)) {
        let area = Rect::from_center_size(below + vec2(0.0, 18.0), vec2(240.0, 32.0));
        let mut retry = ui.new_child(
            UiBuilder::new()
                .max_rect(area)
                .layout(Layout::top_down(Align::Center)),
        );
        let label = gettext(locale, "Try again");
        if theme::pill_button(&mut retry, &theme::Palette::dark(), &label, false).clicked() {
            app.actions.push(Action::RetryLyrics);
        }
        return;
    }
    ui.painter().text(
        below,
        Align2::CENTER_TOP,
        detail,
        theme::regular(13.0),
        faded(0.5),
    );
}

/// Each artist on their own link while the names fit on one line.
#[allow(clippy::too_many_arguments)]
fn artists(
    app: &mut App,
    ui: &egui::Ui,
    now: &NowPlaying,
    whole: &Block,
    font: &egui::FontId,
    center: f32,
    top: f32,
    width: f32,
) {
    let id = ui.scope_id().with("fullscreen-artist");
    if now.artists.is_empty() {
        let area = whole.rect(center, top);
        match &now.show_id {
            Some(show) => {
                if whole.link(ui, id, area, &now.subtitle) {
                    app.actions.push(Action::Open(Page::Show(show.clone())));
                }
            }
            None => whole.plain(ui, id, area, &now.subtitle),
        }
        return;
    }
    let one = |text: &str| Block::new(ui, text, font.clone(), faded(0.7), f32::INFINITY, 1);
    let comma = one(",");
    let gap = comma.galley.size().x + font.size * 0.28;
    let blocks: Vec<Block> = now.artists.iter().map(|artist| one(&artist.name)).collect();
    let total = blocks.iter().map(|b| b.galley.size().x).sum::<f32>()
        + gap * blocks.len().saturating_sub(1) as f32;
    if total > width {
        let area = whole.rect(center, top);
        whole.plain(ui, id, area, &whole.galley.job.text);
        return;
    }
    let mut x = center - total / 2.0;
    for (index, (artist, block)) in now.artists.iter().zip(&blocks).enumerate() {
        let area = Rect::from_min_size(pos2(x, top), block.galley.size());
        match &artist.id {
            Some(artist_id) => {
                if block.link(ui, id.with(index), area, &artist.name) {
                    app.actions
                        .push(Action::Open(Page::Artist(artist_id.clone())));
                }
            }
            None => block.plain(ui, id.with(index), area, &artist.name),
        }
        x = area.right();
        if index + 1 < blocks.len() {
            comma.paint(ui, Rect::from_min_size(pos2(x, top), comma.galley.size()));
            x += gap;
        }
    }
}

/// One of the extension's buttons: it grows under the pointer, and takes the
/// cover's colour behind it while on.
fn button(
    ui: &egui::Ui,
    name: &'static str,
    center: egui::Pos2,
    icon: Icon,
    on: bool,
    colour: Color32,
    label: &str,
) -> bool {
    let id = Id::unique(("fullscreen-button", name));
    let cell = Rect::from_center_size(center, vec2(30.0, 28.0));
    let response = ui
        .interact(cell, id, Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), label.to_owned())
    });
    let lit = response.hovered() || response.has_focus();
    let grown = 1.0
        + 0.2
            * ui.ctx().animate_bool_with_time(
                id.with("grown"),
                lit,
                crate::motion::seconds(ui.ctx(), 0.1),
            );
    let shape = Rect::from_center_size(center, cell.size() * grown);
    if on || lit {
        ui.painter().rect_filled(
            shape,
            CornerRadius::same(8),
            colour.gamma_multiply(if on { 0.6 } else { 0.3 }),
        );
    }
    let size = 20.0 * grown;
    icon.image(PRIMARY, size)
        .paint_at(ui, Rect::from_center_size(center, Vec2::splat(size)));
    response.on_hover_text(label).clicked()
}

fn controls(app: &mut App, ui: &egui::Ui, now: &NowPlaying, row: Rect, colour: Color32) {
    let y = row.center().y;
    let step = 40.0;
    let locale = app.locale;
    let (left, middle, right) = (row.left() + 15.0, row.center().x, row.right() - 15.0);

    if !now.is_episode {
        let saved = app.is_saved(&now.uri).unwrap_or(false);
        let label = if saved {
            gettext(locale, "Remove from Liked Songs")
        } else {
            gettext(locale, "Save to Liked Songs")
        };
        let icon = if saved {
            Icon::HeartFilled
        } else {
            Icon::Heart
        };
        if button(ui, "heart", pos2(left, y), icon, saved, colour, &label) {
            app.actions.push(Action::ToggleSaved(now.uri.clone()));
        }
    }
    let smart = now.shuffle && app.smart_shuffle_on();
    let label = if !now.shuffle {
        gettext(locale, "Shuffle")
    } else if smart {
        gettext(locale, "Shuffle off")
    } else {
        gettext(locale, "Smart shuffle")
    };
    let center = pos2(left + step, y);
    if button(
        ui,
        "shuffle",
        center,
        Icon::Shuffle,
        now.shuffle,
        colour,
        &label,
    ) {
        app.actions.push(Action::CycleShuffle);
    }
    if smart {
        crate::theme::smart_shuffle_mark(ui, center, 20.0, PRIMARY);
    }

    if button(
        ui,
        "previous",
        pos2(middle - step, y),
        Icon::SkipBackFilled,
        false,
        colour,
        &gettext(locale, "Previous"),
    ) {
        app.actions.push(Action::Previous);
    }
    let (icon, label) = if now.playing {
        (Icon::PauseFilled, gettext(locale, "Pause"))
    } else {
        (Icon::PlayFilled, gettext(locale, "Play"))
    };
    if button(ui, "play", pos2(middle, y), icon, false, colour, &label) {
        app.actions.push(Action::TogglePlay);
    }
    if button(
        ui,
        "next",
        pos2(middle + step, y),
        Icon::SkipForwardFilled,
        false,
        colour,
        &gettext(locale, "Next"),
    ) {
        app.actions.push(Action::Next);
    }

    let (icon, label) = match now.repeat {
        RepeatMode::Off => (Icon::Repeat, gettext(locale, "Repeat")),
        RepeatMode::Context => (Icon::Repeat, gettext(locale, "Repeat one")),
        RepeatMode::Track => (Icon::Repeat1, gettext(locale, "Repeat off")),
    };
    if button(
        ui,
        "repeat",
        pos2(right - step, y),
        icon,
        now.repeat != RepeatMode::Off,
        colour,
        &label,
    ) {
        app.actions.push(Action::CycleRepeat);
    }
    if button(
        ui,
        "queue",
        pos2(right, y),
        Icon::ListMusic,
        app.show_queue_panel,
        colour,
        &gettext(locale, "Queue"),
    ) {
        app.actions.push(Action::ToggleQueuePanel);
    }
}

fn progress(app: &mut App, ui: &egui::Ui, now: &NowPlaying, row: Rect, colour: Color32) {
    let duration = now.duration_ms;
    let played = if duration > 0 {
        (now.position_ms as f32 / duration as f32).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let shown = app.seek_preview.unwrap_or(played);
    let position = (shown * duration as f32) as u32;
    let font = theme::medium(14.0);
    let y = row.center().y;
    ui.painter().text(
        pos2(row.left(), y),
        Align2::LEFT_CENTER,
        crate::util::format_duration_ms(position),
        font.clone(),
        PRIMARY,
    );

    // A click on the length switches it to the time left, and back.
    let left_id = Id::unique("fullscreen-time-left");
    let mut left = ui
        .data_mut(|data| data.get_persisted::<bool>(left_id))
        .unwrap_or(false);
    let end = if left {
        format!(
            "-{}",
            crate::util::format_duration_ms(duration.saturating_sub(position))
        )
    } else {
        crate::util::format_duration_ms(duration)
    };
    let drawn = ui.painter().text(
        pos2(row.right(), y),
        Align2::RIGHT_CENTER,
        end,
        font,
        PRIMARY,
    );
    if ui
        .interact(drawn, left_id, Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
    {
        left = !left;
        ui.data_mut(|data| data.insert_persisted(left_id, left));
    }

    let bar = Rect::from_min_max(
        pos2(row.left() + 48.0, y - 8.0),
        pos2(row.right() - 52.0, y + 8.0),
    );
    let response = ui
        .interact(bar, Id::unique("fullscreen-seek"), Sense::click_and_drag())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    response.widget_info(|| {
        egui::WidgetInfo::slider(
            ui.is_enabled(),
            f64::from(shown) * 100.0,
            gettext(app.locale, "Playback position (%)"),
        )
    });
    let at = response
        .interact_pointer_pos()
        .map(|pos| ((pos.x - bar.left()) / bar.width()).clamp(0.0, 1.0));
    if response.drag_stopped() || response.clicked() {
        let chosen = app.seek_preview.take().or(at);
        if let Some(value) = chosen
            && duration > 0
        {
            app.actions
                .push(Action::Seek((value * duration as f32) as u32));
        }
    } else if response.is_pointer_button_down_on() || response.dragged() {
        app.seek_preview = at.or(app.seek_preview);
    }

    let track = Rect::from_center_size(bar.center(), vec2(bar.width(), 6.0));
    let radius = CornerRadius::same(4);
    ui.painter().rect_filled(track, radius, faded(0.35));
    let mut filled = track;
    filled.set_width(track.width() * shown);
    let lit = response.hovered() || response.dragged();
    let fill = if lit { colour } else { PRIMARY };
    ui.painter().rect_filled(filled, radius, fill);
    if lit {
        ui.painter()
            .circle_filled(pos2(filled.right(), y), 7.0, fill);
    }
}

/// What the song is played from, at the top left while the pointer moves.
fn context(app: &App, ui: &mut egui::Ui, rect: Rect, rest: f64) {
    let shown = ui.ctx().animate_bool_with_time(
        Id::unique("fullscreen-context"),
        rest < CONTEXT_FOR,
        crate::motion::seconds(ui.ctx(), 1.0),
    );
    if shown <= 0.0 {
        return;
    }
    let Some(from) = app.playing_from() else {
        return;
    };
    let locale = app.locale;
    let (icon, source) = match &from.page {
        Some(Page::Album(_)) => (Icon::Disc, gettext(locale, "Album")),
        Some(Page::Artist(_) | Page::ArtistLikedSongs(_)) => (Icon::Mic, gettext(locale, "Artist")),
        Some(Page::LikedSongs) => (Icon::HeartFilled, gettext(locale, "Your Library")),
        Some(Page::Show(_)) => (Icon::Headphones, gettext(locale, "Podcast")),
        Some(Page::Radio(_)) | None => (Icon::Radio, gettext(locale, "Radio")),
        _ => (Icon::ListMusic, gettext(locale, "Playlist")),
    };
    // It ends before the clock.
    let width = (rect.width() * 0.4)
        .min(rect.width() * 0.5 - 50.0 - CLOCK_HALF - 12.0)
        .max(90.0);
    let area = Rect::from_min_size(
        pos2(rect.left() + 50.0, rect.top() + 30.0),
        vec2(width, 52.0),
    );
    let mut ui = ui.new_child(UiBuilder::new().max_rect(area));
    ui.multiply_opacity(shown);
    icon.image(PRIMARY, 40.0).paint_at(
        &ui,
        Rect::from_center_size(pos2(area.left() + 24.0, area.center().y), Vec2::splat(40.0)),
    );
    let x = area.left() + 66.0;
    ui.painter().text(
        pos2(x, area.top() + 2.0),
        Align2::LEFT_TOP,
        source.to_uppercase(),
        theme::regular(16.0),
        faded(0.7),
    );
    let name = crate::bidi::layout(
        ui.painter(),
        &from.name,
        theme::bold(20.0),
        faded(0.7),
        area.right() - x,
        1,
        Some('…'),
    );
    let left = if name.job.halign == Align::RIGHT {
        x + name.size().x
    } else {
        x
    };
    ui.painter()
        .galley(pos2(left, area.top() + 24.0), name, PRIMARY);
}

/// How far a name too long for its room has moved, `at` seconds after it
/// showed: there, a short stop, and back.
fn marquee(overflow: f32, at: f64) -> f32 {
    if overflow <= 0.0 {
        return 0.0;
    }
    let length = (f64::from(overflow) / 35.0).max(1.7);
    let phase = ((at - 0.8).max(0.0) / length).fract() as f32;
    let part = match phase {
        p if p < 0.1 => 0.0,
        p if p < 0.5 => (p - 0.1) / 0.4,
        p if p < 0.55 => 1.0,
        p => 1.0 - (p - 0.55) / 0.45,
    };
    overflow * part
}

/// The song after this one.
struct Upcoming {
    name: String,
    artists: String,
    image: Option<String>,
}

fn upcoming(app: &App) -> Option<Upcoming> {
    let item = app.queue.get()?.queue.first()?;
    Some(Upcoming {
        name: item.name().to_owned(),
        artists: item.subtitle(),
        image: item.image(300).map(str::to_owned),
    })
}

/// The next song, all along. A click skips to it.
fn next_song(app: &mut App, ui: &mut egui::Ui, area: Rect, next: Upcoming, shown: f32) {
    let Upcoming {
        name,
        artists,
        image,
    } = next;
    let ctx = ui.ctx().clone();
    let time = ctx.input(|input| input.time);
    let area = area.translate(vec2((1.0 - shown) * NEXT_AWAY, 0.0));
    let label = format!("{name}  •  {artists}");
    // Another song's name starts from its beginning.
    let since_id = Id::unique("fullscreen-next-since");
    let since = match ctx.data(|data| data.get_temp::<(String, f64)>(since_id)) {
        Some((of, since)) if of == label => since,
        _ => {
            ctx.data_mut(|data| data.insert_temp(since_id, (label.clone(), time)));
            time
        }
    };
    let response = ui
        .interact(area, Id::unique("fullscreen-next-song"), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), label.clone())
    });
    if response.clicked() {
        app.actions.push(Action::Next);
    }
    let cover = Rect::from_min_size(pos2(area.right() - 100.0, area.top()), Vec2::splat(100.0));
    widgets::playing_cover(
        ui,
        &theme::Palette::dark(),
        app.backend.art(),
        "fullscreen-next",
        image.as_deref(),
        cover,
        15.0,
    );
    let words = Rect::from_min_max(
        pos2(area.left(), area.top() + 17.0),
        pos2(cover.left() - 18.0, area.bottom()),
    );
    ui.painter().text(
        words.right_top(),
        Align2::RIGHT_TOP,
        gettext(app.locale, "Next up").to_uppercase(),
        theme::regular(19.0),
        PRIMARY,
    );
    let line = crate::bidi::layout_line(ui.painter(), label, theme::bold(22.0), PRIMARY);
    let overflow = line.size().x - words.width();
    let x = if overflow > 0.0 {
        if !crate::motion::reduced(&ctx) {
            // It moves for the whole song now, so not at every frame.
            ctx.request_repaint_after(std::time::Duration::from_millis(33));
        }
        words.left() - marquee(overflow, time - since)
    } else {
        words.right() - line.size().x
    };
    ui.painter()
        .with_clip_rect(words.intersect(ui.clip_rect()))
        .galley(pos2(x, words.top() + 32.0), line, PRIMARY);
}

/// The time, at the top in the middle. It comes in as the pointer reaches
/// the top and leaves after a while, unless pinned: then the time stays
/// alone, and its card and pin show under the pointer.
fn clock(app: &mut App, ui: &mut egui::Ui, stage: Rect, rest: f64) {
    let ctx = ui.ctx().clone();
    let id = clock_id();
    let pinned = app.settings.fullscreen_clock_pinned;
    let now = jiff::ZonedDateTime::now();
    let text = now.strftime("%H:%M").to_string();
    let galley = ui
        .painter()
        .layout_no_wrap(text.clone(), theme::bold(24.0), PRIMARY);
    let card = Rect::from_center_size(
        pos2(
            stage.center().x,
            stage.top() + CLOCK_TOP + CLOCK_HEIGHT / 2.0,
        ),
        vec2(galley.size().x + 40.0, CLOCK_HEIGHT),
    );

    let time = ctx.input(|input| input.time);
    let pointer = ctx.pointer_hover_pos();
    let near = Rect::from_min_max(
        pos2(stage.left() + stage.width() * 0.3, stage.top()),
        pos2(
            stage.left() + stage.width() * 0.7,
            stage.top() + stage.height() * 0.15,
        ),
    );
    let reached = rest == 0.0 && pointer.is_some_and(|pos| near.contains(pos));
    let seen = match ctx.data(|data| data.get_temp::<f64>(id)) {
        Some(seen) if !seen.is_nan() && !reached => seen,
        None if !reached => f64::NEG_INFINITY,
        _ => {
            ctx.data_mut(|data| data.insert_temp(id, time));
            time
        }
    };
    let over = rest < CURSOR_FOR && pointer.is_some_and(|pos| card.expand(12.0).contains(pos));
    let left = CLOCK_FOR - (time - seen);
    let shown = ctx.animate_bool_with_time_and_easing(
        id.with("shown"),
        pinned || over || left > 0.0,
        crate::motion::seconds(&ctx, MOVE_TIME),
        easing::cubic_in_out,
    );
    if left > 0.0 {
        ctx.request_repaint_after(std::time::Duration::from_secs_f64(left + 0.01));
    }
    if shown <= 0.0 {
        return;
    }
    // Paused, nothing else draws the next minute.
    let minute = 60_u64.saturating_sub(now.second() as u64).max(1);
    ctx.request_repaint_after(std::time::Duration::from_secs(minute));

    let framed = ctx.animate_bool_with_time(
        id.with("framed"),
        !pinned || over,
        crate::motion::seconds(&ctx, 0.3),
    );
    let card = card.translate(vec2(0.0, (shown - 1.0) * 140.0));
    let mut ui = ui.new_child(UiBuilder::new().max_rect(card));
    ui.multiply_opacity(shown);
    // A click on the card is not one on the view behind it.
    let response = ui.interact(card, id.with("card"), Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, text.clone()));
    ui.painter().rect_filled(
        card,
        CornerRadius::same(20),
        Color32::from_black_alpha((90.0 * framed) as u8),
    );
    ui.painter()
        .galley(card.center() - galley.size() / 2.0, galley, PRIMARY);

    let (icon, label) = if pinned {
        (Icon::PinOff, gettext(app.locale, "Unpin the clock"))
    } else {
        (Icon::Pin, gettext(app.locale, "Pin the clock"))
    };
    let at = card.right_top() + vec2(-6.0, 6.0);
    ui.multiply_opacity(framed);
    ui.painter()
        .circle_filled(at, 16.0, Color32::from_black_alpha(110));
    if button(
        &ui,
        "clock-pin",
        at,
        icon,
        false,
        Color32::from_gray(175),
        &label,
    ) {
        app.actions.push(Action::ToggleFullscreenClockPin);
    }
}

/// The upright volume bar on the left. It shows for two seconds after a
/// change, and while the pointer is near it.
fn volume(app: &mut App, ui: &mut egui::Ui, rect: Rect, now: &NowPlaying, colour: Color32) {
    let ctx = ui.ctx().clone();
    let time = ctx.input(|input| input.time);
    let seen_id = Id::unique("fullscreen-volume-seen");
    let seen = ctx.data(|data| data.get_temp::<(u8, f64)>(seen_id));
    let changed_at = match seen {
        Some((level, at)) if level == now.volume_percent => at,
        Some(_) => time,
        // The first look at the level is no change.
        None => f64::NEG_INFINITY,
    };
    ctx.data_mut(|data| data.insert_temp(seen_id, (now.volume_percent, changed_at)));

    let height = (rect.height() * 0.33).min(250.0);
    let area = Rect::from_min_size(
        pos2(rect.left() + 30.0, rect.top() + rect.height() * 0.3),
        vec2(50.0, height),
    );
    let near = ctx
        .pointer_hover_pos()
        .is_some_and(|pos| area.expand2(vec2(30.0, 40.0)).contains(pos));
    let id = Id::unique("fullscreen-volume");
    let held = ctx.is_being_dragged(id);
    let recent = time - changed_at < 2.0;
    if recent {
        ctx.request_repaint_after(std::time::Duration::from_millis(250));
    }
    let shown = ctx.animate_bool_with_time_and_easing(
        id.with("shown"),
        recent || near || held,
        crate::motion::seconds(&ctx, 0.6),
        easing::cubic_in_out,
    );
    if shown <= 0.0 {
        return;
    }
    let area = area.translate(vec2((shown - 1.0) * 100.0, 0.0));
    let x = area.center().x;
    let mut ui = ui.new_child(UiBuilder::new().max_rect(area));
    ui.multiply_opacity(shown);
    if !now.can_set_volume {
        ui.disable();
    }
    let bar = Rect::from_min_max(
        pos2(x - 4.0, area.top() + 28.0),
        pos2(x + 4.0, area.bottom() - 32.0),
    );
    let response = ui
        .interact(bar.expand2(vec2(10.0, 0.0)), id, Sense::click_and_drag())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let chosen = response
        .interact_pointer_pos()
        .map(|pos| ((bar.bottom() - pos.y) / bar.height()).clamp(0.0, 1.0))
        .map(|level| (level * 100.0).round() as u8);
    if response.drag_stopped() || response.clicked() {
        if let Some(level) = chosen {
            app.actions.push(Action::SetVolume(level));
        }
    } else if response.dragged()
        && let Some(level) = chosen
    {
        app.actions.push(Action::PreviewVolume(level));
    }
    let level = chosen.unwrap_or(now.volume_percent).min(100);
    response.widget_info(|| {
        egui::WidgetInfo::slider(
            ui.is_enabled(),
            f64::from(level),
            gettext(app.locale, "Volume"),
        )
    });
    ui.painter().text(
        pos2(x, area.top()),
        Align2::CENTER_TOP,
        format!("{level}%"),
        theme::regular(18.0),
        PRIMARY,
    );
    let radius = CornerRadius::same(4);
    ui.painter().rect_filled(bar, radius, faded(0.35));
    let mut filled = bar;
    filled.min.y = bar.bottom() - bar.height() * f32::from(level) / 100.0;
    let lit = response.hovered() || response.dragged();
    let fill = if lit { colour } else { PRIMARY };
    ui.painter().rect_filled(filled, radius, fill);
    if lit {
        ui.painter().circle_filled(filled.center_top(), 7.0, fill);
    }
    let icon = if level == 0 {
        Icon::VolumeX
    } else {
        Icon::Volume2
    };
    let label = gettext(app.locale, "Mute");
    if button(
        &ui,
        "mute",
        pos2(x, area.bottom() - 14.0),
        icon,
        false,
        colour,
        &label,
    ) {
        app.actions.push(Action::ToggleMute);
    }
}

/// The way out, and the way back to a song scrolled away from, at the bottom
/// right.
fn corner(app: &mut App, ui: &mut egui::Ui, rect: Rect, rest: f64) {
    let palette = theme::Palette::dark();
    let area = Rect::from_min_max(
        pos2(rect.right() - 320.0, rect.bottom() - 52.0),
        pos2(rect.right() - 20.0, rect.bottom() - 16.0),
    );
    let shown = ui.ctx().animate_bool_with_time(
        Id::unique("fullscreen-corner"),
        rest < CONTEXT_FOR,
        crate::motion::seconds(ui.ctx(), 0.4),
    );
    let mut ui = ui.new_child(
        UiBuilder::new()
            .max_rect(area)
            .layout(Layout::right_to_left(Align::Center)),
    );
    ui.multiply_opacity(shown);
    if theme::icon_button(
        &mut ui,
        Icon::Shrink,
        18.0,
        palette.text,
        palette.text,
        &gettext(app.locale, "Leave full screen (Esc)"),
    )
    .clicked()
    {
        app.actions.push(Action::SetLyricsFullscreen(false));
    }
    if matches!(app.lyrics, Loadable::Loaded(Some(_)))
        && !app.lyrics_following
        && !app.fullscreen_lyrics_hidden
        && theme::pill_button(
            &mut ui,
            &palette,
            &pgettext(app.locale, "lyrics", "Follow"),
            false,
        )
        .clicked()
    {
        app.actions.push(Action::FollowLyrics);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window(width: f32, height: f32) -> Rect {
        Rect::from_min_size(egui::Pos2::ZERO, vec2(width, height))
    }

    #[test]
    fn the_sizes_follow_the_extensions_breakpoints() {
        assert_eq!(sizes(1920.0, true).art, 500.0);
        assert_eq!(sizes(1920.0, false).title, 50.0);
        assert_eq!(sizes(1400.0, true).art, 450.0);
        assert_eq!(sizes(1200.0, false).art, 500.0);
        assert_eq!(sizes(992.0, true).items, 330.0);
    }

    #[test]
    fn the_column_is_centred_alone_and_moves_aside_for_the_words() {
        let alone = arrange(window(1920.0, 1080.0), 0.0, 0.0, 0.0);
        assert_eq!(alone.center, pos2(960.0, 540.0));
        let beside = arrange(window(1920.0, 1080.0), 1.0, 0.0, 0.0);
        assert_eq!(beside.center, pos2(480.0, 540.0));
        assert!(beside.lyrics.left() >= 960.0);
        assert!(beside.lyrics.right() <= 1920.0);
    }

    #[test]
    fn a_tall_window_puts_the_words_under_the_column() {
        let place = arrange(window(1080.0, 1920.0), 1.0, NEXT_ROOM, CLOCK_ROOM);
        assert_eq!(place.center.x, 540.0);
        assert!(place.center.y + place.room.y / 2.0 <= place.lyrics.top());
    }

    #[test]
    fn the_next_song_covers_neither_the_words_nor_the_cover_nor_the_clock() {
        for (w, h) in [
            (1920.0, 1080.0),
            (2560.0, 1440.0),
            (1366.0, 768.0),
            (1280.0, 720.0),
            (900.0, 720.0),
            (1080.0, 1920.0),
        ] {
            let stage = window(w, h);
            for t in [0.0, 0.5, 1.0] {
                let place = arrange(stage, t, NEXT_ROOM, CLOCK_ROOM);
                let next = next_area(stage, &place);
                assert!(next.bottom() < place.lyrics.top(), "{w}x{h} words");
                assert!(place.lyrics.height() > 200.0, "{w}x{h} room for words");
                assert!(next.left() > w / 2.0 + CLOCK_HALF, "{w}x{h} clock");
                let cover = place.center.x + cover_most(h, &place) / 2.0;
                assert!(
                    next.left() > cover || next.bottom() < place.top,
                    "{w}x{h} cover"
                );
            }
        }
    }

    #[test]
    fn the_pinned_clock_stays_above_the_cover_and_the_words() {
        let alone = arrange(window(1280.0, 720.0), 0.0, 0.0, CLOCK_ROOM);
        assert!(alone.top >= CLOCK_ROOM);
        assert!(alone.top + alone.room.y <= 720.0);
        let beside = arrange(window(1280.0, 720.0), 1.0, 0.0, CLOCK_ROOM);
        assert!(beside.lyrics.top() >= CLOCK_ROOM);
    }

    #[test]
    fn a_long_name_goes_and_comes_back() {
        assert_eq!(marquee(-5.0, 3.0), 0.0);
        assert_eq!(marquee(70.0, 0.0), 0.0);
        let furthest = marquee(70.0, 0.8 + 2.0 * 0.52);
        assert!((furthest - 70.0).abs() < 0.01, "{furthest}");
    }
}
