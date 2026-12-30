//! The listening statistics page. See [`crate::stats`] for where the figures
//! come from; a figure the source doesn't give is left out, never guessed.

use egui::{Align, Align2, CornerRadius, Frame, Layout, Margin, Rect, Sense, UiBuilder, Vec2};
use egui::{pos2, vec2};

use crate::app::App;
use crate::i18n::Locale;
use crate::model::{Action, Loadable, Page};
use crate::stats::Period;
use crate::stats::{Bucket, Change, Clock, Day, Rank, Recent, Row, Source, Tab};
use crate::theme::{self, Icon, Palette};

use super::stats_share::Card;
use super::widgets;

/// The page's width from which the charts sit beside the lists.
const TWO_COLUMNS: f32 = 860.0;
const GAP: f32 = 16.0;

/// The page's own words. They belong to this personal build, so they are kept
/// here rather than in the shared catalogs.
pub(crate) fn say(locale: Locale, english: &'static str, french: &'static str) -> &'static str {
    if locale == Locale::French {
        french
    } else {
        english
    }
}

fn period_name(locale: Locale, period: Period) -> &'static str {
    match period {
        Period::Today => say(locale, "Today", "Aujourd'hui"),
        Period::ThisWeek => say(locale, "This week", "Cette semaine"),
        Period::ThisMonth => say(locale, "This month", "Ce mois-ci"),
        Period::LastMonth => say(locale, "Last month", "Mois dernier"),
        Period::LastFourWeeks => say(locale, "Last 4 weeks", "4 semaines"),
        Period::LastSixMonths => say(locale, "Last 6 months", "6 mois"),
        Period::ThisYear => say(locale, "This year", "Cette année"),
        Period::AllTime => say(locale, "All time", "Depuis toujours"),
    }
}

/// What an import brought.
pub(crate) fn imported(locale: Locale, added: usize) -> String {
    let added = added as u64;
    match (locale == Locale::French, added) {
        (true, 0) => "Rien de nouveau dans cet historique".into(),
        (true, _) => format!("{} écoutes ajoutées", count(added)),
        (false, 0) => "Nothing new in this history".into(),
        (false, _) => format!("{} listens added", count(added)),
    }
}

/// `18736` as `18 736`, with a space that never breaks.
fn count(number: u64) -> String {
    let digits = number.to_string();
    let mut out = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push('\u{a0}');
        }
        out.push(digit);
    }
    out
}

fn duration(ms: u64) -> String {
    let minutes = ms / 60_000;
    if minutes >= 60 {
        format!("{} h {:02}", count(minutes / 60), minutes % 60)
    } else {
        format!("{minutes} min")
    }
}

/// How much more or less was heard than before, in percent.
fn change(now: u64, before: u64) -> Option<i64> {
    (before > 0).then(|| ((now as f64 / before as f64 - 1.0) * 100.0).round() as i64)
}

fn weekday(locale: Locale, index: usize) -> &'static str {
    const ENGLISH: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
    const FRENCH: [&str; 7] = ["Lun", "Mar", "Mer", "Jeu", "Ven", "Sam", "Dim"];
    say(locale, ENGLISH[index], FRENCH[index])
}

pub fn page(app: &mut App, ui: &mut egui::Ui) {
    let ctx = ui.ctx().clone();
    super::stats_share::show(app, &ctx);
    let palette = app.palette;
    let locale = app.locale;
    if app.stats.is_stale() {
        app.actions.push(Action::Stats(Change::Refresh));
    }
    if app.stats.source != Source::World {
        app.ask_song_stats();
    }
    ui.add_space(12.0);
    ui.horizontal(|ui| {
        theme::text(
            ui,
            say(locale, "Statistics", "Statistiques"),
            theme::bold(30.0),
            palette.text,
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if theme::icon_button(
                ui,
                Icon::Refresh,
                18.0,
                palette.secondary,
                palette.text,
                say(locale, "Refresh", "Actualiser"),
            )
            .clicked()
            {
                app.actions.push(Action::Stats(Change::Refresh));
            }
            let from = match app.stats.source {
                Source::StatsFm => format!("stats.fm · {}", app.settings.statsfm_user),
                Source::Local => {
                    say(locale, "Heard in this app", "Écouté dans cette application").to_owned()
                }
                Source::World => {
                    say(locale, "Everyone on stats.fm", "Tous les profils stats.fm").to_owned()
                }
            };
            theme::subtle(ui, &palette, &from);
        });
    });
    ui.add_space(10.0);
    let sources = [
        (Source::StatsFm, "stats.fm"),
        (Source::Local, say(locale, "This app", "Cette application")),
        (Source::World, say(locale, "World", "Monde")),
    ];
    if let Some(source) = widgets::chips(ui, &palette, &sources, app.stats.source) {
        app.actions.push(Action::Stats(Change::Source(source)));
    }
    ui.add_space(8.0);
    let periods: Vec<(Period, &str)> = app
        .stats
        .source
        .periods()
        .iter()
        .map(|period| (*period, period_name(locale, *period)))
        .collect();

    if let Some(period) = widgets::chips(ui, &palette, &periods, app.stats.period) {
        app.actions.push(Action::Stats(Change::Period(period)));
    }
    ui.add_space(14.0);
    if app.stats.source == Source::World {
        // Only lists: a chart of everyone has no hours or days.
        lists(app, ui);
        return;
    }
    overview(app, ui);

    ui.add_space(GAP);

    let area = ui.available_rect_before_wrap();
    if area.width() < TWO_COLUMNS {
        lists(app, ui);
        ui.add_space(GAP);
        charts(app, ui);
        keeping(app, ui);
        return;
    }
    // Room to grow downwards; what is drawn decides the page's height.
    let tall = 20_000.0;
    let side = (area.width() * 0.36).clamp(300.0, 420.0);
    let main = Rect::from_min_size(area.min, vec2(area.width() - side - GAP, tall));
    let rail = Rect::from_min_size(pos2(main.right() + GAP, area.top()), vec2(side, tall));
    let mut left = ui.new_child(UiBuilder::new().id_salt("stats-lists").max_rect(main));
    lists(app, &mut left);
    let mut right = ui.new_child(UiBuilder::new().id_salt("stats-charts").max_rect(rail));
    charts(app, &mut right);
    keeping(app, &mut right);
    let height = left.min_rect().height().max(right.min_rect().height());
    ui.allocate_space(vec2(area.width(), height));
}

/// A titled block over the page.
fn card(ui: &mut egui::Ui, palette: &Palette, title: &str, add: impl FnOnce(&mut egui::Ui)) {
    Frame::new()
        .fill(theme::glass(ui.ctx(), palette.surface))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::same(16))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            if !title.is_empty() {
                theme::text(ui, title, theme::semibold(15.0), palette.text);
                ui.add_space(8.0);
            }
            add(ui);
        });
}

/// What a part shows until it has something. `None` once it does.
fn waiting<'a, T>(
    ui: &mut egui::Ui,
    palette: &Palette,
    locale: Locale,
    part: &'a Loadable<T>,
) -> Option<&'a T> {
    match part {
        Loadable::Loaded(value) => return Some(value),
        Loadable::Loading | Loadable::NotLoaded => widgets::loading_row(ui, palette, locale),
        Loadable::Failed(error) => {
            let error = widgets::sanitize_error_message(error, locale);
            theme::text(ui, error.as_ref(), theme::regular(13.0), palette.danger);
        }
    }
    None
}

fn nothing(ui: &mut egui::Ui, palette: &Palette, locale: Locale) {
    theme::subtle(
        ui,
        palette,
        say(
            locale,
            "Nothing heard in this period.",
            "Aucune écoute sur cette période.",
        ),
    );
}

fn overview(app: &App, ui: &mut egui::Ui) {
    let palette = app.palette;
    let locale = app.locale;
    card(ui, &palette, "", |ui| {
        let Some(summary) = waiting(ui, &palette, locale, &app.stats.summary) else {
            return;
        };
        let mut figures = vec![
            (
                duration(summary.ms),
                say(locale, "listened", "d'écoute").to_owned(),
            ),
            (
                count(summary.plays),
                say(locale, "plays", "écoutes").to_owned(),
            ),
        ];
        if let Some(change) = summary
            .previous_ms
            .and_then(|before| change(summary.ms, before))
        {
            let against = say(locale, "vs the period before", "vs période précédente");
            figures.push((format!("{change:+} %"), against.to_owned()));
        }
        for (number, name) in [
            (summary.tracks, say(locale, "tracks", "titres")),
            (summary.artists, say(locale, "artists", "artistes")),
            (summary.albums, say(locale, "albums", "albums")),
        ] {
            if let Some(number) = number {
                figures.push((count(number), name.to_owned()));
            }
        }
        if let Some(skips) = summary.skips {
            figures.push((
                count(skips),
                say(locale, "skipped", "titres passés").to_owned(),
            ));
        }
        if let Some(days) = app.stats.clock.get().and_then(|clock| clock.active_days) {
            let name = say(locale, "active days", "jours actifs");
            figures.push((count(days as u64), name.to_owned()));
        }
        if let Some(days) = app.stats.days.get() {
            let streak = crate::stats::streak(days);
            // The heatmap's days are all the page knows of.
            let more = if streak >= days.len() { "+" } else { "" };
            figures.push((
                format!("{streak}{more}"),
                say(locale, "days in a row", "jours d'affilée").to_owned(),
            ));
        }
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(32.0, 12.0);
            for (figure, name) in figures {
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    theme::text(ui, figure, theme::bold(24.0), palette.text);
                    theme::text(ui, name, theme::regular(12.5), palette.secondary);
                });
            }
        });
    });
}

fn lists(app: &mut App, ui: &mut egui::Ui) {
    let palette = app.palette;
    let locale = app.locale;
    card(ui, &palette, "", |ui| {
        let mut tabs = vec![
            (Tab::Tracks, say(locale, "Tracks", "Titres")),
            (Tab::Artists, say(locale, "Artists", "Artistes")),
            (Tab::Albums, say(locale, "Albums", "Albums")),
            (Tab::Genres, say(locale, "Genres", "Genres")),
        ];
        if app.stats.source != Source::StatsFm {
            tabs.retain(|(tab, _)| *tab != Tab::Genres);
        }
        if let Some(tab) = widgets::chips(ui, &palette, &tabs, app.stats.tab) {
            app.actions.push(Action::Stats(Change::Tab(tab)));
        }
        let ranks = [
            (Rank::Plays, say(locale, "By plays", "Par écoutes")),
            (Rank::Time, say(locale, "By time", "Par durée")),
        ];
        if app.stats.source != Source::World
            && let Some(rank) = widgets::chips(ui, &palette, &ranks, app.stats.rank)
        {
            app.actions.push(Action::Stats(Change::Rank(rank)));
        }
        ui.add_space(8.0);
        let part = match app.stats.tab {
            Tab::Tracks => &app.stats.tracks,
            Tab::Artists => &app.stats.artists,
            Tab::Albums => &app.stats.albums,
            Tab::Genres => &app.stats.genres,
        };
        let Some(rows) = waiting(ui, &palette, locale, part) else {
            return;
        };
        if rows.is_empty() {
            return nothing(ui, &palette, locale);
        }
        let rank = match app.stats.source {
            Source::World => Rank::Plays,
            _ => app.stats.rank,
        };
        let measure = |row: &Row| match rank {
            Rank::Plays => row.plays.unwrap_or(0),
            Rank::Time => row.ms.unwrap_or(0),
        };
        let most = rows.iter().map(measure).max().unwrap_or(0).max(1);
        let mut chosen = None;
        for (index, row) in rows.iter().enumerate() {
            let share = measure(row) as f32 / most as f32;
            if top_row(app, ui, index, row, share) {
                chosen = Some(index);
            }
        }
        ui.add_space(8.0);
        let share = say(locale, "Share as a picture", "Partager en image");
        if theme::soft_button(ui, &palette, None, share, false).clicked() {
            app.stats_card = Some(share_card(app, rows, rank));
        }
        if app.stats.tab == Tab::Tracks {
            let uris: Vec<String> = rows
                .iter()
                .filter(|row| !row.uri.is_empty())
                .map(|row| row.uri.clone())
                .collect();
            ui.add_space(8.0);
            let label = say(locale, "Make a playlist", "En faire une playlist");
            if !uris.is_empty() && theme::soft_button(ui, &palette, None, label, false).clicked() {
                let name = format!(
                    "{} · {}",
                    say(locale, "Top tracks", "Top titres"),
                    period_name(locale, app.stats.period)
                );
                app.actions
                    .push(Action::ShowDialog(crate::model::Dialog::CreatePlaylist {
                        name,
                        public: false,
                        add_uris: uris,
                    }));
            }
        }
        if let Some(index) = chosen {
            let action = open(rows, index, app.stats.tab);
            app.actions.push(action);
        }
    });
    if app.stats.source == Source::World {
        return;
    }
    ui.add_space(GAP);
    let title = say(locale, "Recently played", "Écoutes récentes");
    card(ui, &palette, title, |ui| {
        let Some(plays) = waiting(ui, &palette, locale, &app.stats.recent) else {
            return;
        };
        if plays.is_empty() {
            return nothing(ui, &palette, locale);
        }
        let mut chosen = None;
        for (index, play) in plays.iter().enumerate() {
            if recent_row(app, ui, index, play) {
                chosen = Some(play.row.clone());
            }
        }
        if let Some(row) = chosen {
            app.actions.push(open(&[row], 0, Tab::Tracks));
        }
    });
}

fn share_card(app: &App, rows: &[Row], rank: Rank) -> Card {
    let locale = app.locale;
    let tab = app.stats.tab;
    let world = app.stats.source == Source::World;
    let title = match tab {
        Tab::Tracks => say(locale, "Top tracks", "Top titres"),
        Tab::Artists => say(locale, "Top artists", "Top artistes"),
        Tab::Albums => say(locale, "Top albums", "Top albums"),
        Tab::Genres => say(locale, "Top genres", "Top genres"),
    };
    let period = period_name(locale, app.stats.period);
    let plays = say(locale, "plays", "écoutes");
    let subtitle = if world {
        format!("{period} · {}", say(locale, "World", "Monde"))
    } else {
        period.to_owned()
    };
    let figures = match app.stats.summary.get().filter(|_| !world) {
        Some(all) => format!("{} · {} {plays}", duration(all.ms), count(all.plays)),
        None => String::new(),
    };
    let mut card = Card::new(title.into(), subtitle, figures).with_rows(rows.iter().map(|row| {
        let value = match rank {
            Rank::Plays => format!("{} {plays}", count(row.plays.unwrap_or(0))),
            Rank::Time => duration(row.ms.unwrap_or(0)),
        };
        (row.clone(), value)
    }));
    card.round = tab == Tab::Artists;
    card.covers = tab != Tab::Genres;
    card
}

/// A track plays, with the list after it; an artist or album opens its page.
/// What stats.fm can't tie to Spotify is searched for.
fn open(rows: &[Row], index: usize, tab: Tab) -> Action {
    let row = &rows[index];
    if tab == Tab::Tracks && !row.uri.is_empty() {
        let uris: Vec<String> = rows
            .iter()
            .filter(|row| !row.uri.is_empty())
            .map(|row| row.uri.clone())
            .collect();
        let before = rows[..index].iter().filter(|row| !row.uri.is_empty());
        return Action::PlayUris {
            index: before.count() as u32,
            uris,
        };
    }
    match Page::from_uri(&row.uri) {
        Some(page) if !row.uri.is_empty() => Action::Open(page),
        _ if tab == Tab::Tracks || tab == Tab::Albums => {
            Action::Search(format!("{} {}", row.name, row.detail).trim().to_owned())
        }
        _ => Action::Search(row.name.clone()),
    }
}

/// The room, cover and names every row shares. Answers its place and clicks.
fn row_base(
    app: &App,
    ui: &mut egui::Ui,
    row: &Row,
    left: f32,
    right: f32,
    round: bool,
    cover: bool,
) -> (Rect, egui::Response) {
    let palette = app.palette;
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 50.0), Sense::click());
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    response.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::Role::Button,
            ui.is_enabled(),
            format!("{} {}", row.name, row.detail),
        )
    });
    theme::focus_ring(ui, &response);
    if !ui.is_rect_visible(rect) {
        return (rect, response);
    }
    if response.hovered() {
        let fill = palette.surface_hover.gamma_multiply(0.7);
        ui.painter().rect_filled(rect, CornerRadius::same(6), fill);
    }
    let mut x = rect.left() + left;
    if cover {
        let art = Rect::from_center_size(pos2(x + 20.0, rect.center().y), Vec2::splat(40.0));
        let (radius, icon) = if round {
            (20.0, Icon::Mic)
        } else {
            (4.0, Icon::Music)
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
        x = art.right() + 12.0;
    }
    let width = (rect.right() - right - x).max(20.0);
    let line = |text: &str, font, color| {
        crate::bidi::layout(ui.painter(), text, font, color, width, 1, Some('…'))
    };
    let paint = |galley: std::sync::Arc<egui::Galley>, y: f32| {
        let at = if galley.job.halign == Align::RIGHT {
            x + galley.size().x
        } else {
            x
        };
        ui.painter().galley(pos2(at, y), galley, palette.text);
    };
    let name = line(&row.name, theme::medium(14.0), palette.text);
    if row.detail.is_empty() {
        let y = rect.center().y - name.size().y / 2.0;
        paint(name, y);
    } else {
        paint(name, rect.top() + 7.0);
        let detail = line(&row.detail, theme::regular(12.5), palette.secondary);
        paint(detail, rect.top() + 27.0);
    }
    (rect, response)
}

fn top_row(app: &App, ui: &mut egui::Ui, index: usize, row: &Row, share: f32) -> bool {
    let palette = app.palette;
    let tab = app.stats.tab;
    let (rect, response) = row_base(
        app,
        ui,
        row,
        38.0,
        120.0,
        tab == Tab::Artists,
        tab != Tab::Genres,
    );
    if ui.is_rect_visible(rect) {
        ui.painter().text(
            pos2(rect.left() + 16.0, rect.center().y),
            Align2::CENTER_CENTER,
            (index + 1).to_string(),
            theme::semibold(13.0),
            palette.secondary,
        );
        let plays = row
            .plays
            .map(|plays| format!("{} {}", count(plays), say(app.locale, "plays", "écoutes")));
        let time = match app.stats.source {
            Source::World => row
                .mine
                .map(|mine| format!("{} {}", say(app.locale, "you:", "vous :"), count(mine))),
            _ => row.ms.map(duration),
        };
        let rank = match app.stats.source {
            Source::World => Rank::Plays,
            _ => app.stats.rank,
        };

        let (first, second) = match rank {
            Rank::Plays => (plays, time),
            Rank::Time => (time, plays),
        };
        let right = rect.right() - 10.0;
        if let Some(first) = first {
            ui.painter().text(
                pos2(right, rect.top() + 7.0),
                Align2::RIGHT_TOP,
                first,
                theme::medium(13.0),
                palette.text,
            );
        }
        if let Some(second) = second {
            ui.painter().text(
                pos2(right, rect.top() + 25.0),
                Align2::RIGHT_TOP,
                second,
                theme::regular(12.0),
                palette.secondary,
            );
        }
        let bar = Rect::from_min_size(pos2(right - 90.0, rect.bottom() - 6.0), vec2(90.0, 3.0));
        let radius = CornerRadius::same(2);
        ui.painter().rect_filled(bar, radius, palette.outline);
        let mut filled = bar;
        filled.min.x = bar.right() - bar.width() * share.clamp(0.0, 1.0);
        ui.painter().rect_filled(filled, radius, palette.accent);
    }
    response.clicked()
}

fn recent_row(app: &App, ui: &mut egui::Ui, index: usize, play: &Recent) -> bool {
    let (rect, response) = ui
        .push_id(("stats-recent", index), |ui| {
            row_base(app, ui, &play.row, 6.0, 110.0, false, true)
        })
        .inner;
    if ui.is_rect_visible(rect)
        && let Some(ended) = play.ended_at
    {
        let zone = jiff::tz::TimeZone::system();
        let ended = ended.to_zoned_datetime(zone);
        let format = if ended.date() == jiff::ZonedDateTime::now().date() {
            "%H:%M"
        } else {
            "%d/%m %H:%M"
        };
        ui.painter().text(
            pos2(rect.right() - 10.0, rect.center().y),
            Align2::RIGHT_CENTER,
            ended.strftime(format).to_string(),
            theme::regular(12.5),
            app.palette.secondary,
        );
    }
    response.clicked()
}

fn charts(app: &App, ui: &mut egui::Ui) {
    let palette = app.palette;
    let locale = app.locale;
    let rank = app.stats.rank;
    let value = move |bucket: &Bucket| match rank {
        Rank::Plays => bucket.plays,
        Rank::Time => bucket.ms,
    };
    let tip = move |name: String, bucket: &Bucket| {
        format!(
            "{name} : {} {}, {}",
            count(bucket.plays),
            say(locale, "plays", "écoutes"),
            duration(bucket.ms)
        )
    };
    let clock: &Loadable<Clock> = &app.stats.clock;

    if let Some((uri, song)) = &app.stats.song
        && let Some(now) = app.now_playing().filter(|now| now.uri == *uri)
    {
        let title = say(locale, "Now playing", "En cours de lecture");
        card(ui, &palette, title, |ui| {
            theme::text(ui, now.title, theme::medium(14.0), palette.text);
            let Some(song) = waiting(ui, &palette, locale, song) else {
                return;
            };
            let Some(song) = song else {
                let unknown = say(
                    locale,
                    "stats.fm doesn't know this song.",
                    "stats.fm ne connaît pas ce titre.",
                );
                theme::subtle(ui, &palette, unknown);
                return;
            };

            let all = format!(
                "{} {} · {}",
                count(song.all.plays),
                say(locale, "plays", "écoutes"),
                duration(song.all.ms)
            );
            theme::text(ui, all, theme::regular(12.5), palette.secondary);
            if song.all.plays == 0 {
                return;
            }
            ui.add_space(6.0);
            let last = song.weeks.len() - 1;
            let bars: Vec<Bar> = song
                .weeks
                .iter()
                .enumerate()
                .map(|(index, week)| {
                    let name = if index == last {
                        say(locale, "Last 7 days", "7 derniers jours").to_owned()
                    } else {
                        let ago = last - index;
                        let weeks = say(locale, "weeks before", "sem. avant");
                        format!("{ago} {weeks}")
                    };
                    Bar {
                        value: value(week),
                        label: (index == 0 || index == last).then(|| {
                            if index == last {
                                say(locale, "now", "auj.").to_owned()
                            } else {
                                say(locale, "8 wk", "8 sem.").to_owned()
                            }
                        }),
                        tip: tip(name, week),
                    }
                })
                .collect();
            chart(ui, &palette, &bars, "stats-song");
        });
        ui.add_space(GAP);
    }
    card(ui, &palette, say(locale, "By hour", "Par heure"), |ui| {
        if let Some(clock) = waiting(ui, &palette, locale, clock) {
            let bars: Vec<Bar> = clock
                .hours
                .iter()
                .enumerate()
                .map(|(hour, bucket)| Bar {
                    value: value(bucket),
                    label: hour.is_multiple_of(6).then(|| format!("{hour} h")),
                    tip: tip(format!("{hour} h"), bucket),
                })
                .collect();
            chart(ui, &palette, &bars, "stats-hours");
        }
    });
    ui.add_space(GAP);
    let title = say(locale, "By weekday", "Par jour de la semaine");
    card(ui, &palette, title, |ui| {
        if let Some(clock) = waiting(ui, &palette, locale, clock) {
            let bars: Vec<Bar> = clock
                .weekdays
                .iter()
                .enumerate()
                .map(|(day, bucket)| Bar {
                    value: value(bucket),
                    label: Some(weekday(locale, day).to_owned()),
                    tip: tip(weekday(locale, day).to_owned(), bucket),
                })
                .collect();
            chart(ui, &palette, &bars, "stats-weekdays");
        }
    });
    ui.add_space(GAP);
    let title = say(locale, "Last 26 weeks", "26 dernières semaines");
    card(ui, &palette, title, |ui| {
        if let Some(days) = waiting(ui, &palette, locale, &app.stats.days) {
            heatmap(ui, &palette, days, value, tip);
        }
    });
    if app.stats.source != Source::StatsFm {
        return;
    }
    ui.add_space(GAP);
    let title = say(locale, "Genre mix", "Répartition des genres");
    card(ui, &palette, title, |ui| {
        if let Some(genres) = waiting(ui, &palette, locale, &app.stats.genres) {
            if genres.is_empty() {
                return nothing(ui, &palette, locale);
            }
            mix(ui, &palette, genres, rank);
        }
    });
}

/// What is written down here, and its way in and out.
fn keeping(app: &mut App, ui: &mut egui::Ui) {
    if app.stats.source != Source::Local {
        return;
    }
    let palette = app.palette;
    let locale = app.locale;
    ui.add_space(GAP);
    let title = say(locale, "Listens kept here", "Écoutes enregistrées ici");
    card(ui, &palette, title, |ui| {
        let held = app.listens.rows().len() as u64;
        let held = format!(
            "{} {}",
            count(held),
            say(
                locale,
                "listens on this computer, skips included.",
                "écoutes sur cet ordinateur, titres passés compris."
            )
        );
        theme::subtle(ui, &palette, &held);
        ui.add_space(8.0);
        let switches = [
            (
                say(locale, "Keep what I hear", "Enregistrer mes écoutes"),
                app.settings.keep_listens,
                Change::KeepListens as fn(bool) -> Change,
            ),
            (
                say(locale, "Podcasts too", "Podcasts aussi"),
                app.settings.keep_podcast_listens,
                Change::KeepPodcasts,
            ),
        ];
        for (label, mut on, change) in switches {
            ui.horizontal(|ui| {
                theme::text(ui, label, theme::regular(13.5), palette.text);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if widgets::switch(ui, &palette, label, &mut on).changed() {
                        app.actions.push(Action::Stats(change(on)));
                    }
                });
            });
            ui.add_space(4.0);
        }
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            let import = say(locale, "Import…", "Importer…");
            if theme::soft_button(ui, &palette, None, import, false)
  .on_hover_text(say(
      locale,
      "Listening Stats (JSON, CSV) or Spotify's extended streaming history (ZIP, JSON)",
      "Listening Stats (JSON, CSV) ou historique étendu de Spotify (ZIP, JSON)",
  ))
         .clicked()
            {
         app.actions.push(Action::ImportListens);
     }
            for (label, csv) in [
                (say(locale, "Export JSON", "Exporter en JSON"), false),
                (say(locale, "Export CSV", "Exporter en CSV"), true),
            ] {
                if theme::soft_button(ui, &palette, None, label, false).clicked() {
                    app.actions.push(Action::ExportListens { csv });
                }
            }
        });
    });
}

struct Bar {
    value: u64,
    label: Option<String>,
    tip: String,
}

fn chart(ui: &mut egui::Ui, palette: &Palette, bars: &[Bar], id: &str) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 118.0), Sense::hover());
    let plot = Rect::from_min_max(rect.min, pos2(rect.right(), rect.bottom() - 18.0));
    let most = bars.iter().map(|bar| bar.value).max().unwrap_or(0).max(1) as f32;
    let step = plot.width() / bars.len().max(1) as f32;
    for (index, bar) in bars.iter().enumerate() {
        let left = plot.left() + step * index as f32;
        let slot = Rect::from_min_size(pos2(left, plot.top()), vec2(step, plot.height()));
        let response = ui.interact(slot, egui::Id::unique((id, index)), Sense::hover());
        // An empty hour keeps a hairline, so the row reads as a whole.
        let height = (bar.value as f32 / most * plot.height()).max(2.0);
        let shape = Rect::from_min_max(
            pos2(slot.left() + step * 0.14, plot.bottom() - height),
            pos2(slot.right() - step * 0.14, plot.bottom()),
        );
        let fill = if response.hovered() {
            palette.accent_hover
        } else if bar.value == 0 {
            palette.outline
        } else {
            palette.accent.gamma_multiply(0.85)
        };
        ui.painter().rect_filled(shape, CornerRadius::same(2), fill);
        if let Some(label) = &bar.label {
            ui.painter().text(
                pos2(slot.center().x, rect.bottom()),
                Align2::CENTER_BOTTOM,
                label,
                theme::regular(11.0),
                palette.secondary,
            );
        }
        response.on_hover_text(&bar.tip);
    }
}

/// A square a day, a column a week from Monday down.
fn heatmap(
    ui: &mut egui::Ui,
    palette: &Palette,
    days: &[Day],
    value: impl Fn(&Bucket) -> u64,
    tip: impl Fn(String, &Bucket) -> String,
) {
    let Some(first) = days.first() else {
        return;
    };
    let offset = usize::try_from(first.date.weekday().to_monday_zero_offset()).unwrap_or(0);
    let columns = (days.len() + offset).div_ceil(7);
    let step = (ui.available_width() / columns as f32).min(18.0);
    let size = vec2(step * columns as f32, step * 7.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
    let most = days.iter().map(|day| value(&day.heard)).max().unwrap_or(0);
    let mut pointed = None;
    for (index, day) in days.iter().enumerate() {
        let at = index + offset;
        let corner = rect.min + vec2(step * (at / 7) as f32, step * (at % 7) as f32);
        let cell = Rect::from_min_size(corner, Vec2::splat(step));
        let heard = value(&day.heard);
        let fill = if heard == 0 {
            palette.outline
        } else {
            // The root spreads out the quiet days, which are most of them.
            let level = (heard as f32 / most.max(1) as f32).sqrt();
            palette.accent.gamma_multiply(0.25 + 0.75 * level)
        };
        let square = cell.shrink(step * 0.1);
        ui.painter()
            .rect_filled(square, CornerRadius::same(2), fill);
        if response.hover_pos().is_some_and(|pos| cell.contains(pos)) {
            pointed = Some(tip(day.date.strftime("%d/%m/%Y").to_string(), &day.heard));
        }
    }
    if let Some(text) = pointed {
        response.on_hover_text_at_pointer(text);
    }
}

fn mix(ui: &mut egui::Ui, palette: &Palette, genres: &[Row], rank: Rank) {
    let measure = |row: &Row| match rank {
        Rank::Plays => row.plays.unwrap_or(0),
        Rank::Time => row.ms.unwrap_or(0),
    };
    // A song has several genres, so these are shares of all the tags.
    let total = genres.iter().map(measure).sum::<u64>().max(1) as f32;
    for genre in genres.iter().take(6) {
        let share = measure(genre) as f32 / total;
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::hover());
        ui.painter().text(
            rect.left_top(),
            Align2::LEFT_TOP,
            &genre.name,
            theme::medium(13.0),
            palette.text,
        );
        ui.painter().text(
            rect.right_top(),
            Align2::RIGHT_TOP,
            format!("{:.0} %", share * 100.0),
            theme::regular(12.5),
            palette.secondary,
        );
        let bar = Rect::from_min_size(
            pos2(rect.left(), rect.bottom() - 8.0),
            vec2(rect.width(), 4.0),
        );
        let radius = CornerRadius::same(2);
        ui.painter().rect_filled(bar, radius, palette.outline);
        let mut filled = bar;
        filled.set_width(bar.width() * share);
        ui.painter().rect_filled(filled, radius, palette.accent);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn figures_read_well() {
        assert_eq!(count(7), "7");
        assert_eq!(count(1_000), "1\u{a0}000");
        assert_eq!(count(18_736), "18\u{a0}736");
        assert_eq!(count(1_234_567), "1\u{a0}234\u{a0}567");
        assert_eq!(duration(59_000), "0 min");
        assert_eq!(duration(3_660_000), "1 h 01");
    }

    #[test]
    fn a_change_needs_something_to_compare_with() {
        assert_eq!(change(150, 100), Some(50));
        assert_eq!(change(50, 100), Some(-50));
        assert_eq!(change(50, 0), None);
    }

    #[test]
    fn a_track_plays_from_its_place_among_the_playable_ones() {
        let row = |uri: &str| Row {
            uri: uri.into(),
            name: "Name".into(),
            ..Row::default()
        };
        let rows = [row(""), row("spotify:track:a"), row("spotify:track:b")];
        match open(&rows, 2, Tab::Tracks) {
            Action::PlayUris { uris, index } => {
                assert_eq!(uris.len(), 2);
                assert_eq!(index, 1);
            }
            other => panic!("{other:?}"),
        }
        assert!(matches!(open(&rows, 0, Tab::Tracks), Action::Search(query) if query == "Name"));
    }
}
