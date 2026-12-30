//! Listening statistics, read from the listener's public stats.fm profile.
//!
//! The queries, periods and ranking follow Listening Stats
//! (Xndr2/listening-stats, MIT). Every part of the page is asked for and
//! answered on its own, so one that fails leaves the others standing. No
//! figure is ever made up: what stats.fm doesn't say is `None`.

use std::time::{Duration, Instant};

use jiff::civil::Date;
use jiff::tz::TimeZone;
use serde_json::Value;

use crate::model::Loadable;

const BASE: &str = "https://api.stats.fm/api/v1";
/// How long an answer stays fresh while the page is open.
pub const FRESH: Duration = Duration::from_secs(5 * 60);
/// The heatmap's days: 26 weeks.
const HEATMAP_DAYS: i64 = 26 * 7;
pub const TOP_LIMIT: usize = 50;
pub const RECENT_LIMIT: usize = 30;
/// How many of the listener's own are compared with a world chart.
const MINE_LIMIT: usize = 500;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Period {
    Today,
    ThisWeek,
    ThisMonth,
    LastMonth,
    #[default]
    LastFourWeeks,
    LastSixMonths,
    ThisYear,
    AllTime,
}

impl Period {
    pub const ALL: [Self; 8] = [
        Self::Today,
        Self::ThisWeek,
        Self::ThisMonth,
        Self::LastMonth,
        Self::LastFourWeeks,
        Self::LastSixMonths,
        Self::ThisYear,
        Self::AllTime,
    ];
}

/// Where the page's figures come from.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    /// The listener's stats.fm profile.
    #[default]
    StatsFm,
    /// What was heard in this app. See [`crate::listens`].
    Local,
    /// What everyone on stats.fm plays.
    World,
}

impl Source {
    /// The parts it can tell.
    pub fn parts(self) -> &'static [Part] {
        match self {
            Self::StatsFm => &Part::ALL,
            Self::Local => &[
                Part::Summary,
                Part::Tracks,
                Part::Artists,
                Part::Albums,
                Part::Recent,
                Part::Clock,
                Part::Days,
            ],
            Self::World => &[Part::Tracks, Part::Artists, Part::Albums],
        }
    }

    pub fn periods(self) -> &'static [Period] {
        match self {
            Self::StatsFm | Self::Local => &Period::ALL,
            Self::World => &[
                Period::Today,
                Period::LastFourWeeks,
                Period::LastSixMonths,
                Period::AllTime,
            ],
        }
    }
}

/// What the top lists are ordered by.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Rank {
    #[default]
    Plays,
    Time,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Tab {
    #[default]
    Tracks,
    Artists,
    Albums,
    Genres,
}

/// A change the page asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    Period(Period),
    Rank(Rank),
    Tab(Tab),
    Source(Source),
    /// Whether to write down what is heard here.
    KeepListens(bool),
    KeepPodcasts(bool),
    Refresh,
}

/// Milliseconds since the Unix epoch, the end not included.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Span {
    pub start: i64,
    pub end: i64,
}

/// A period's time and the same length of time before it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Window {
    pub now: Span,
    pub before: Option<Span>,
}

fn back(date: Date, days: i64) -> Date {
    date.checked_sub(jiff::Span::new().days(days))
        .unwrap_or(date)
}

/// The heatmap's days, up to `today`.
pub fn heatmap_dates(today: Date) -> impl Iterator<Item = Date> {
    (0..HEATMAP_DAYS).rev().map(move |ago| back(today, ago))
}

fn months_back(date: Date, months: i64) -> Date {
    date.checked_sub(jiff::Span::new().months(months))
        .unwrap_or(date)
}

fn midnight(date: Date, zone: &TimeZone) -> i64 {
    date.to_zoned_datetime(zone.clone())
        .map_or(0, |at| at.timestamp().as_millisecond())
}

/// `period` as of `now`, in local days. A period still running is compared
/// with as much of the one before it, not with the whole of it.
pub fn window(period: Period, now: &jiff::ZonedDateTime) -> Window {
    let zone = now.time_zone();
    let today = now.date();
    let end = now.timestamp().as_millisecond() + 1;
    let (start, previous) = match period {
        Period::Today => (today, back(today, 1)),
        Period::ThisWeek => {
            let monday = back(today, i64::from(today.weekday().to_monday_zero_offset()));
            (monday, back(monday, 7))
        }
        Period::ThisMonth => {
            let first = today.first_of_month();
            (first, months_back(first, 1))
        }
        Period::LastMonth => {
            let next = today.first_of_month();
            let first = months_back(next, 1);
            let start = midnight(first, zone);
            return Window {
                now: Span {
                    start,
                    end: midnight(next, zone),
                },
                before: Some(Span {
                    start: midnight(months_back(first, 1), zone),
                    end: start,
                }),
            };
        }
        Period::LastFourWeeks => {
            let start = back(today, 27);
            (start, back(start, 28))
        }
        Period::LastSixMonths => {
            let start = back(months_back(today, 6), -1);
            (start, months_back(start, 6))
        }
        Period::ThisYear => {
            let first = today.first_of_year();
            (first, months_back(first, 12))
        }
        Period::AllTime => {
            return Window {
                now: Span { start: 0, end },
                before: None,
            };
        }
    };
    let start = midnight(start, zone);
    let previous = midnight(previous, zone);
    Window {
        now: Span { start, end },
        before: Some(Span {
            start: previous,
            end: (previous + (end - start)).min(start),
        }),
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Summary {
    pub plays: u64,
    pub ms: u64,
    pub previous_ms: Option<u64>,
    pub tracks: Option<u64>,
    pub artists: Option<u64>,
    pub albums: Option<u64>,
    /// Left before they counted as plays. stats.fm doesn't tell.
    pub skips: Option<u64>,
}

/// A row of a top list.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Row {
    /// Empty when stats.fm knows no Spotify id for it.
    pub uri: String,
    pub name: String,
    pub detail: String,
    pub image: Option<String>,
    pub plays: Option<u64>,
    pub ms: Option<u64>,
    /// On a world chart, how often the listener played it.
    pub mine: Option<u64>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Recent {
    pub row: Row,
    pub ended_at: Option<jiff::Timestamp>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Bucket {
    pub plays: u64,
    pub ms: u64,
}

/// Listening by hour, and by weekday from Monday.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Clock {
    pub hours: [Bucket; 24],
    pub weekdays: [Bucket; 7],
    /// Days with music, where the period is short enough to tell.
    pub active_days: Option<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Day {
    pub date: Date,
    pub heard: Bucket,
}

/// The parts of the page, each asked for on its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Summary,
    Tracks,
    Artists,
    Albums,
    Genres,
    Recent,
    Clock,
    Days,
}

impl Part {
    pub const ALL: [Self; 8] = [
        Self::Summary,
        Self::Tracks,
        Self::Artists,
        Self::Albums,
        Self::Genres,
        Self::Recent,
        Self::Clock,
        Self::Days,
    ];
}

#[derive(Clone, Debug)]
pub enum Data {
    Summary(Summary),
    Tracks(Vec<Row>),
    Artists(Vec<Row>),
    Albums(Vec<Row>),
    Genres(Vec<Row>),
    Recent(Vec<Recent>),
    Clock(Clock),
    Days(Vec<Day>),
}

#[derive(Clone, Debug)]
pub struct Request {
    pub seq: u64,
    pub source: Source,
    pub user: String,
    pub period: Period,
    pub rank: Rank,
}

#[derive(Clone, Debug)]
pub struct Answer {
    pub seq: u64,
    pub part: Part,
    pub result: Result<Data, String>,
}

/// What the page shows.
#[derive(Default)]
pub struct State {
    pub source: Source,
    pub period: Period,
    pub rank: Rank,
    pub tab: Tab,
    seq: u64,
    asked_at: Option<Instant>,
    pub summary: Loadable<Summary>,
    pub tracks: Loadable<Vec<Row>>,
    pub artists: Loadable<Vec<Row>>,
    pub albums: Loadable<Vec<Row>>,
    pub genres: Loadable<Vec<Row>>,
    pub recent: Loadable<Vec<Recent>>,
    pub clock: Loadable<Clock>,
    pub days: Loadable<Vec<Day>>,
    /// The playing song's own figures, by its URI.
    /// `None` when stats.fm doesn't know it.
    pub song: Option<(String, Loadable<Option<SongStats>>)>,
}

impl State {
    pub fn is_stale(&self) -> bool {
        self.asked_at.is_none_or(|at| at.elapsed() > FRESH)
    }

    /// Something changed that the page doesn't show yet.
    pub fn outdate(&mut self) {
        self.asked_at = None;
    }

    /// Turns to another source, within what it can tell.
    pub fn turn_to(&mut self, source: Source) {
        self.source = source;
        if !source.periods().contains(&self.period) {
            self.period = Period::default();
        }
        if !source.parts().contains(&Part::Genres) && self.tab == Tab::Genres {
            self.tab = Tab::Tracks;
        }
        self.recent = Loadable::NotLoaded;
        self.days = Loadable::NotLoaded;
        self.genres = Loadable::NotLoaded;
    }

    /// Starts asking for everything. `clear` drops what is shown, which
    /// belongs to another period or order; a refresh keeps it meanwhile.
    pub fn ask(&mut self, user: &str, clear: bool) -> Request {
        self.seq += 1;
        self.asked_at = Some(Instant::now());
        fn start<T>(part: &mut Loadable<T>, clear: bool) {
            if clear || part.get().is_none() {
                *part = Loadable::Loading;
            }
        }
        start(&mut self.summary, clear);
        start(&mut self.tracks, clear);
        start(&mut self.artists, clear);
        start(&mut self.albums, clear);
        start(&mut self.genres, clear);
        start(&mut self.clock, clear);
        // These two don't depend on the period.
        start(&mut self.recent, false);
        start(&mut self.days, false);
        Request {
            seq: self.seq,
            source: self.source,
            user: user.to_owned(),
            period: self.period,
            rank: self.rank,
        }
    }

    /// Takes an answer, unless something else was asked since.
    pub fn receive(&mut self, answer: Answer) {
        if answer.seq != self.seq {
            return;
        }
        let error = match answer.result {
            Ok(Data::Summary(data)) => return self.summary = Loadable::Loaded(data),
            Ok(Data::Tracks(data)) => return self.tracks = Loadable::Loaded(data),
            Ok(Data::Artists(data)) => return self.artists = Loadable::Loaded(data),
            Ok(Data::Albums(data)) => return self.albums = Loadable::Loaded(data),
            Ok(Data::Genres(data)) => return self.genres = Loadable::Loaded(data),
            Ok(Data::Recent(data)) => return self.recent = Loadable::Loaded(data),
            Ok(Data::Clock(data)) => return self.clock = Loadable::Loaded(data),
            Ok(Data::Days(data)) => return self.days = Loadable::Loaded(data),
            Err(error) => error,
        };
        match answer.part {
            Part::Summary => self.summary.refresh(Err(error)),
            Part::Tracks => self.tracks.refresh(Err(error)),
            Part::Artists => self.artists.refresh(Err(error)),
            Part::Albums => self.albums.refresh(Err(error)),
            Part::Genres => self.genres.refresh(Err(error)),
            Part::Recent => self.recent.refresh(Err(error)),
            Part::Clock => self.clock.refresh(Err(error)),
            Part::Days => self.days.refresh(Err(error)),
        }
    }
}

/// Letters, digits, `-`, `_` and `.`: nothing that could change the address.
fn valid_user(user: &str) -> bool {
    (2..=64).contains(&user.len())
        && user
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte))
}

async fn items(
    http: &reqwest::Client,
    user: &str,
    path: &str,
    query: &[(&str, String)],
) -> Result<Value, String> {
    if !valid_user(user) {
        return Err("that is not a stats.fm user name".into());
    }
    read(http, &format!("/users/{user}{path}"), query).await
}

async fn read(
    http: &reqwest::Client,
    path: &str,
    query: &[(&str, String)],
) -> Result<Value, String> {
    let response = http
        .get(format!("{BASE}{path}"))
        .query(query)
        .timeout(Duration::from_secs(20))
        .send()
        .await
        .map_err(|error| error.without_url().to_string())?;
    let status = response.status();
    if !status.is_success() {
        return Err(match status.as_u16() {
            404 => "stats.fm has no such profile".into(),
            403 => "this part of the stats.fm profile is private".into(),
            429 => "stats.fm asks to wait a little".into(),
            code => format!("stats.fm answered {code}"),
        });
    }
    let mut body: Value = response
        .json()
        .await
        .map_err(|error| error.without_url().to_string())?;
    match body.get_mut("items") {
        Some(items) if !items.is_null() => Ok(items.take()),
        _ => Err("stats.fm sent an unexpected answer".into()),
    }
}

fn between(span: Span) -> Vec<(&'static str, String)> {
    vec![
        ("after", span.start.max(0).to_string()),
        ("before", span.end.to_string()),
    ]
}

/// Asks stats.fm for one part.
pub async fn fetch(http: &reqwest::Client, request: &Request, part: Part) -> Result<Data, String> {
    if request.source == Source::World {
        return world(http, request, part).await;
    }
    let now = jiff::ZonedDateTime::now();
    let window = window(request.period, &now);
    let user = request.user.as_str();
    let top = |limit: usize| {
        let mut query = between(window.now);
        query.push(("limit", limit.to_string()));
        query.push((
            "orderBy",
            match request.rank {
                Rank::Plays => "COUNT",
                Rank::Time => "TIME",
            }
            .into(),
        ));
        query
    };
    Ok(match part {
        Part::Summary => {
            let stats = items(http, user, "/streams/stats", &between(window.now)).await?;
            let mut summary = parse_summary(&stats);
            if let Some(before) = window.before {
                // Without it the page just doesn't compare.
                summary.previous_ms = items(http, user, "/streams/stats", &between(before))
                    .await
                    .ok()
                    .and_then(|stats| stats["durationMs"].as_u64());
            }
            Data::Summary(summary)
        }
        Part::Tracks => Data::Tracks(parse_top(
            &items(http, user, "/top/tracks", &top(TOP_LIMIT)).await?,
            "track",
        )),
        Part::Artists => Data::Artists(parse_top(
            &items(http, user, "/top/artists", &top(TOP_LIMIT)).await?,
            "artist",
        )),
        Part::Albums => Data::Albums(parse_top(
            &items(http, user, "/top/albums", &top(TOP_LIMIT)).await?,
            "album",
        )),
        Part::Genres => {
            let mut genres = parse_top(
                &items(http, user, "/top/genres", &top(TOP_LIMIT)).await?,
                "genre",
            );
            // stats.fm keeps an order of its own here.
            genres.sort_by_key(|row| {
                std::cmp::Reverse(match request.rank {
                    Rank::Plays => row.plays,
                    Rank::Time => row.ms,
                })
            });
            Data::Genres(genres)
        }
        Part::Recent => {
            let query = [("limit", RECENT_LIMIT.to_string())];
            Data::Recent(parse_recent(
                &items(http, user, "/streams/recent", &query).await?,
            ))
        }
        Part::Clock => {
            let dates = dates(http, user, window.now, now.time_zone()).await?;
            let mut clock = parse_clock(&dates);
            // Days of the month name a day only within a month.
            if window.now.end - window.now.start > 28 * 86_400_000 + 3_600_000 {
                clock.active_days = None;
            }
            Data::Clock(clock)
        }
        Part::Days => {
            let today = now.date();
            let first = back(today, HEATMAP_DAYS - 1);
            let mut heard = std::collections::HashMap::new();
            let mut month = first.first_of_month();
            while month <= today {
                let next = months_back(month, -1);
                let span = Span {
                    start: midnight(month, now.time_zone()),
                    end: midnight(next, now.time_zone()),
                };
                let stats = dates(http, user, span, now.time_zone()).await?;
                for (day, bucket) in numbered(&stats["monthDays"]) {
                    if let Ok(day) = i8::try_from(day)
                        && let Ok(date) = Date::new(month.year(), month.month(), day)
                    {
                        heard.insert(date, bucket);
                    }
                }
                month = next;
            }
            Data::Days(
                heatmap_dates(today)
                    .map(|date| Day {
                        date,
                        heard: heard.get(&date).copied().unwrap_or_default(),
                    })
                    .collect(),
            )
        }
    })
}

/// A world chart, with how often the listener played what is on it.
async fn world(http: &reqwest::Client, request: &Request, part: Part) -> Result<Data, String> {
    let (path, kind) = match part {
        Part::Tracks => ("tracks", "track"),
        Part::Artists => ("artists", "artist"),
        Part::Albums => ("albums", "album"),
        _ => return Err("the world charts have no such part".into()),
    };
    let range = match request.period {
        Period::Today => "today",
        Period::LastSixMonths => "months",
        Period::AllTime => "lifetime",
        _ => "weeks",
    };
    let chart_path = format!("/charts/top/{path}");
    let chart_query = [
        ("range", range.to_owned()),
        ("limit", TOP_LIMIT.to_string()),
    ];
    let mine_path = format!("/top/{path}");
    let mine_query = [
        ("range", "lifetime".to_owned()),
        ("limit", MINE_LIMIT.to_string()),
    ];
    let (chart, mine) = tokio::join!(
        read(http, &chart_path, &chart_query),
        items(http, &request.user, &mine_path, &mine_query),
    );
    let mine = mine.unwrap_or_default();
    let rows = parse_chart(&chart?, &mine, kind);
    Ok(match part {
        Part::Artists => Data::Artists(rows),
        Part::Albums => Data::Albums(rows),
        _ => Data::Tracks(rows),
    })
}

fn parse_chart(chart: &Value, mine: &Value, kind: &str) -> Vec<Row> {
    let entries = |items: &Value| items.as_array().cloned().unwrap_or_default();
    let played: std::collections::HashMap<u64, u64> = entries(mine)
        .iter()
        .filter_map(|entry| Some((entry[kind]["id"].as_u64()?, entry["streams"].as_u64()?)))
        .collect();
    entries(chart)
        .iter()
        .map(|entry| Row {
            plays: entry["streams"].as_u64(),
            mine: entry[kind]["id"]
                .as_u64()
                .and_then(|id| played.get(&id).copied()),
            ..parse_item(&entry[kind], kind)
        })
        .filter(|row| !row.name.is_empty())
        .take(TOP_LIMIT)
        .collect()
}

/// One song's plays, and those of its last eight weeks, oldest first.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SongStats {
    pub all: Bucket,
    pub weeks: [Bucket; WEEKS],
}

pub const WEEKS: usize = 8;

/// The last eight stretches of seven days, today's last.
pub fn song_weeks(now: &jiff::ZonedDateTime) -> [Span; WEEKS] {
    let tomorrow = back(now.date(), -1);
    std::array::from_fn(|index| {
        let ago = (WEEKS - index) as i64 * 7;
        Span {
            start: midnight(back(tomorrow, ago), now.time_zone()),
            end: midnight(back(tomorrow, ago - 7), now.time_zone()),
        }
    })
}

/// A song to ask stats.fm about.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Song {
    /// Its Spotify id.
    pub id: String,
    pub name: String,
    pub artist: String,
}

/// stats.fm's ids for a song, which it may know several times: by the Spotify
/// id, or by the same name and artist.
fn matching_ids(found: &Value, song: &Song) -> Vec<String> {
    let same = |text: &Value, name: &str| {
        !name.trim().is_empty()
            && text
                .as_str()
                .is_some_and(|text| text.trim().to_lowercase() == name.trim().to_lowercase())
    };
    let any = |list: &Value, test: &dyn Fn(&Value) -> bool| {
        list.as_array().is_some_and(|list| list.iter().any(test))
    };
    found["tracks"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|track| {
            any(&track["externalIds"]["spotify"], &|id| {
                id.as_str() == Some(song.id.as_str())
            }) || (same(&track["name"], &song.name)
                && any(&track["artists"], &|artist| {
                    same(&artist["name"], &song.artist)
                }))
        })
        .filter_map(|track| track["id"].as_u64())
        .map(|id| id.to_string())
        .collect()
}

/// Finds the song among what the listener played by its artist, then by its
/// title: the search misses recent songs, and finds nothing once the artist
/// is in the words.
async fn song_ids(http: &reqwest::Client, user: &str, song: &Song) -> Result<Vec<String>, String> {
    let search = async |words: &str, kind: &str| {
        let query = [
            ("query", words.trim().to_owned()),
            ("type", kind.to_owned()),
            ("limit", "50".to_owned()),
        ];
        read(http, "/search/elastic", &query).await
    };
    let mut ids = Vec::new();
    if !song.artist.trim().is_empty() {
        let found = search(&song.artist, "artist").await?;
        let name = song.artist.trim().to_lowercase();
        let artists = found["artists"].as_array().into_iter().flatten();
        let artists = artists
            .filter(|artist| {
                artist["name"]
                    .as_str()
                    .is_some_and(|known| known.trim().to_lowercase() == name)
            })
            .filter_map(|artist| artist["id"].as_u64())
            .take(3);
        for artist in artists {
            let query = [
                ("range", "lifetime".to_owned()),
                ("limit", MINE_LIMIT.to_string()),
            ];
            let path = format!("/top/artists/{artist}/tracks");
            // An artist never played may be an error here, not an empty list.
            let played = items(http, user, &path, &query).await.unwrap_or_default();
            let tracks: Vec<Value> = played
                .as_array()
                .into_iter()
                .flatten()
                .map(|entry| entry["track"].clone())
                .collect();
            ids.extend(matching_ids(&serde_json::json!({ "tracks": tracks }), song));
        }
    }
    if ids.is_empty() {
        ids = matching_ids(&search(&song.name, "track").await?, song);
    }
    ids.sort();
    ids.dedup();
    Ok(ids)
}

/// Asks stats.fm how often one song was played. `None` when it doesn't know
/// the song.
pub async fn fetch_song(
    http: &reqwest::Client,
    user: &str,
    song: &Song,
) -> Result<Option<SongStats>, String> {
    let ids = song_ids(http, user, song).await?.join(",");
    if ids.is_empty() {
        return Ok(None);
    }

    let ask = async |span: Option<Span>| {
        let mut query = vec![("ids", ids.clone())];
        match span {
            Some(span) => query.extend(between(span)),
            None => query.push(("range", "lifetime".to_owned())),
        }
        let stats = items(http, user, "/streams/tracks/list/stats", &query).await?;
        Ok::<_, String>(sum_songs(&stats))
    };
    let mut song = SongStats {
        all: ask(None).await?,
        ..SongStats::default()
    };
    if song.all.plays > 0 {
        for (week, span) in song
            .weeks
            .iter_mut()
            .zip(song_weeks(&jiff::ZonedDateTime::now()))
        {
            *week = ask(Some(span)).await?;
        }
    }
    Ok(Some(song))
}

fn sum_songs(stats: &Value) -> Bucket {
    let mut sum = Bucket::default();
    for song in stats
        .as_object()
        .into_iter()
        .flat_map(|songs| songs.values())
    {
        sum.plays += song["count"].as_u64().unwrap_or(0);
        sum.ms += song["durationMs"].as_u64().unwrap_or(0);
    }
    sum
}

async fn dates(
    http: &reqwest::Client,
    user: &str,
    span: Span,
    zone: &TimeZone,
) -> Result<Value, String> {
    let mut query = between(span);
    query.push(("timeZone", zone.iana_name().unwrap_or("UTC").to_owned()));
    items(http, user, "/streams/stats/dates", &query).await
}

fn parse_summary(stats: &Value) -> Summary {
    let kinds = &stats["cardinality"];
    Summary {
        plays: stats["count"].as_u64().unwrap_or(0),
        ms: stats["durationMs"].as_u64().unwrap_or(0),
        previous_ms: None,
        tracks: kinds["tracks"].as_u64(),
        artists: kinds["artists"].as_u64(),
        albums: kinds["albums"].as_u64(),
        skips: None,
    }
}

fn names(artists: &Value) -> String {
    artists
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|artist| artist["name"].as_str())
        .collect::<Vec<_>>()
        .join(", ")
}

/// A track, artist, album or genre as stats.fm describes it.
fn parse_item(item: &Value, kind: &str) -> Row {
    let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
    let uri = item["externalIds"]["spotify"][0]
        .as_str()
        .filter(|id| id.len() == 22 && id.bytes().all(|byte| byte.is_ascii_alphanumeric()))
        .map(|id| format!("spotify:{kind}:{id}"))
        .unwrap_or_default();
    let (name, detail, image) = match kind {
        "genre" => (text(&item["tag"]), String::new(), &Value::Null),
        "artist" => (
            text(&item["name"]),
            item["genres"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .take(2)
                .collect::<Vec<_>>()
                .join(", "),
            &item["image"],
        ),
        "track" => (
            text(&item["name"]),
            names(&item["artists"]),
            &item["albums"][0]["image"],
        ),
        _ => (text(&item["name"]), names(&item["artists"]), &item["image"]),
    };
    Row {
        uri,
        name,
        detail,
        image: image.as_str().map(str::to_owned),
        plays: None,
        ms: None,
        mine: None,
    }
}

fn parse_top(items: &Value, kind: &str) -> Vec<Row> {
    items
        .as_array()
        .into_iter()
        .flatten()
        .map(|entry| Row {
            plays: entry["streams"].as_u64(),
            ms: entry["playedMs"].as_u64(),
            ..parse_item(&entry[kind], kind)
        })
        .filter(|row| !row.name.is_empty())
        .take(TOP_LIMIT)
        .collect()
}

fn parse_recent(items: &Value) -> Vec<Recent> {
    items
        .as_array()
        .into_iter()
        .flatten()
        .map(|entry| Recent {
            row: parse_item(&entry["track"], "track"),
            ended_at: entry["endTime"].as_str().and_then(|at| at.parse().ok()),
        })
        .filter(|recent| !recent.row.name.is_empty())
        .take(RECENT_LIMIT)
        .collect()
}

/// stats.fm's `{"7": {"count": 1, "durationMs": 2}}`.
fn numbered(buckets: &Value) -> impl Iterator<Item = (usize, Bucket)> + '_ {
    buckets
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(key, value)| {
            Some((
                key.parse().ok()?,
                Bucket {
                    plays: value["count"].as_u64().unwrap_or(0),
                    ms: value["durationMs"].as_u64().unwrap_or(0),
                },
            ))
        })
}

fn parse_clock(dates: &Value) -> Clock {
    let mut clock = Clock::default();
    for (hour, bucket) in numbered(&dates["hours"]) {
        if let Some(slot) = clock.hours.get_mut(hour) {
            *slot = bucket;
        }
    }
    // 1 is Monday.
    for (day, bucket) in numbered(&dates["weekDays"]) {
        if let Some(slot) = day.checked_sub(1).and_then(|at| clock.weekdays.get_mut(at)) {
            *slot = bucket;
        }
    }
    clock.active_days = Some(
        numbered(&dates["monthDays"])
            .filter(|(_, bucket)| bucket.plays > 0)
            .count(),
    );
    clock
}

/// Days in a row with music, up to the last day, or the one before it while
/// that has none yet.
pub fn streak(days: &[Day]) -> usize {
    let quiet_today = days.last().is_some_and(|day| day.heard.plays == 0);
    days.iter()
        .rev()
        .skip(usize::from(quiet_today))
        .take_while(|day| day.heard.plays > 0)
        .count()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_world_chart_says_what_was_played_here_too() {
        let song = |id: u64, streams: u64| json!({"streams": streams, "track": {"id": id, "name": format!("Song {id}")}});
        let rows = parse_chart(
            &json!([song(1, 900), song(2, 800)]),
            &json!([song(2, 7)]),
            "track",
        );
        assert_eq!(rows[0].mine, None);
        assert_eq!((rows[1].plays, rows[1].mine), (Some(800), Some(7)));
    }

    /// Reads the real service: `cargo test -- --ignored stats_fm_answers`.
    #[tokio::test]
    #[ignore = "needs the network"]
    async fn stats_fm_answers_every_part() {
        let _ = rustls::crypto::ring::default_provider().install_default();
        let http = reqwest::Client::new();
        let mut failed = Vec::new();
        for source in [Source::StatsFm, Source::World] {
            for period in source.periods().iter().copied() {
                let request = Request {
                    seq: 1,
                    source,
                    user: "lv1".into(),
                    period,
                    rank: Rank::Plays,
                };
                for part in source.parts().iter().copied() {
                    if period != Period::AllTime && matches!(part, Part::Days | Part::Recent) {
                        continue;
                    }
                    let told = match fetch(&http, &request, part).await {
                        Ok(Data::Summary(all)) => format!("{all:?}"),
                        Ok(
                            Data::Tracks(rows)
                            | Data::Artists(rows)
                            | Data::Albums(rows)
                            | Data::Genres(rows),
                        ) => format!(
                            "{} rows, {} known here, first {:?}",
                            rows.len(),
                            rows.iter().filter(|row| row.mine.is_some()).count(),
                            rows.first().map(|row| (&row.name, row.plays, row.ms))
                        ),
                        Ok(Data::Recent(rows)) => format!("{} recent", rows.len()),
                        Ok(Data::Clock(clock)) => format!(
                            "{} plays by hour, {} by weekday, {:?} days",
                            clock.hours.iter().map(|hour| hour.plays).sum::<u64>(),
                            clock.weekdays.iter().map(|day| day.plays).sum::<u64>(),
                            clock.active_days
                        ),
                        Ok(Data::Days(days)) => format!(
                            "{} days, {} plays, streak {}",
                            days.len(),
                            days.iter().map(|day| day.heard.plays).sum::<u64>(),
                            streak(&days)
                        ),
                        Err(error) => {
                            failed.push((source, period, part));
                            format!("FAILED: {error}")
                        }
                    };
                    println!("{source:?} {period:?} {part:?}: {told}");
                }
            }
        }
        let song = Song {
            id: "3u3NHYIAedYOLJ78nUYYLv".into(),
            name: "Memento MORI".into(),
            artist: "Josman".into(),
        };
        let song = fetch_song(&http, "lv1", &song).await;
        println!("song: {song:?}");
        assert!(song.is_ok_and(|song| song.is_some_and(|song| song.all.plays > 0)));
        assert!(failed.is_empty(), "{failed:?}");
    }

    #[test]
    fn a_source_only_shows_what_it_can_tell() {
        let mut state = State {
            period: Period::LastMonth,
            tab: Tab::Genres,
            ..State::default()
        };
        state.turn_to(Source::World);
        assert_eq!(state.period, Period::LastFourWeeks);
        assert_eq!(state.tab, Tab::Tracks);
    }

    #[test]
    fn a_songs_weeks_follow_each_other_up_to_tonight() {
        let weeks = song_weeks(&at("2026-12-29T12:00:00+01:00[Europe/Paris]"));
        assert!(weeks.windows(2).all(|pair| pair[0].end == pair[1].start));
        assert_eq!(day(weeks[WEEKS - 1].start), "2026-12-23");
        assert_eq!(day(weeks[WEEKS - 1].end), "2026-12-30");
    }

    #[test]
    fn only_the_very_song_is_counted() {
        let found = json!({"tracks": [
        {"id": 1, "name": "x", "externalIds": {"spotify": ["aaa", "bbb"]}},
        {"id": 2, "name": "Song", "artists": [{"name": "Other"}]},
        {"id": 3, "name": "SONG", "artists": [{"name": "Artist"}]},
           ]});
        let song = Song {
            id: "bbb".into(),
            name: "Song".into(),
            artist: "artist".into(),
        };
        assert_eq!(matching_ids(&found, &song), ["1", "3"]);

        let stats =
            json!({"1": {"count": 2, "durationMs": 10}, "3": {"count": 1, "durationMs": 5}});
        assert_eq!(sum_songs(&stats), Bucket { plays: 3, ms: 15 });
    }

    fn at(text: &str) -> jiff::ZonedDateTime {
        text.parse().expect("a time")
    }

    fn day(ms: i64) -> String {
        jiff::Timestamp::from_millisecond(ms)
            .unwrap()
            .to_zoned_datetime(TimeZone::get("Europe/Paris").unwrap())
            .date()
            .to_string()
    }

    #[test]
    fn periods_start_on_local_days() {
        // A Tuesday.
        let now = at("2026-12-29T12:00:00+01:00[Europe/Paris]");
        let start = |period| day(window(period, &now).now.start);
        assert_eq!(start(Period::Today), "2026-12-29");
        assert_eq!(start(Period::ThisWeek), "2026-12-28");
        assert_eq!(start(Period::ThisMonth), "2026-12-01");
        assert_eq!(start(Period::LastMonth), "2026-11-01");
        assert_eq!(start(Period::LastFourWeeks), "2026-12-02");
        assert_eq!(start(Period::LastSixMonths), "2026-06-30");
        assert_eq!(start(Period::ThisYear), "2026-01-01");
        assert_eq!(window(Period::AllTime, &now).now.start, 0);
        assert!(window(Period::AllTime, &now).before.is_none());
    }

    #[test]
    fn a_running_period_is_compared_with_as_much_of_the_last() {
        let now = at("2026-12-29T12:00:00+01:00[Europe/Paris]");
        for period in Period::ALL {
            let window = window(period, &now);
            let Some(before) = window.before else {
                continue;
            };
            assert!(before.end <= window.now.start, "{period:?} overlaps");
            assert!(before.start < before.end, "{period:?} is empty");
        }
        let week = window(Period::ThisWeek, &now);
        let before = week.before.unwrap();
        assert_eq!(before.end - before.start, week.now.end - week.now.start);
    }

    #[test]
    fn a_top_track_keeps_its_counts_and_spotify_id() {
        let rows = parse_top(
            &json!([{"position": 1, "streams": 45, "playedMs": 7423657, "track": {
  "name": "Memento MORI",
         "artists": [{"name": "Josman"}, {"name": "Guest"}],
  "albums": [{"image": "https://example.com/a.jpg"}],
         "externalIds": {"spotify": ["3u3NHYIAedYOLJ78nUYYLv"]}
     }}, {"streams": 2, "track": {"name": "Unknown", "externalIds": {"spotify": ["../x"]}}}]),
            "track",
        );
        assert_eq!(rows[0].uri, "spotify:track:3u3NHYIAedYOLJ78nUYYLv");
        assert_eq!(rows[0].detail, "Josman, Guest");
        assert_eq!((rows[0].plays, rows[0].ms), (Some(45), Some(7_423_657)));
        assert_eq!(rows[1].uri, "", "an id that is none is left out");
        assert_eq!(rows[1].ms, None, "unknown, not zero");
    }

    #[test]
    fn weeks_start_on_monday_and_odd_buckets_are_ignored() {
        let clock = parse_clock(&json!({
        "hours": {"0": {"count": 3, "durationMs": 9}, "24": {"count": 1, "durationMs": 1}},
               "weekDays": {"1": {"count": 5, "durationMs": 1}, "7": {"count": 6, "durationMs": 1}, "0": {"count": 9}},
        "monthDays": {"2": {"count": 1}, "3": {"count": 0}}
           }));
        assert_eq!(clock.hours[0], Bucket { plays: 3, ms: 9 });
        assert_eq!(clock.weekdays[0].plays, 5);
        assert_eq!(clock.weekdays[6].plays, 6);
        assert_eq!(clock.active_days, Some(1));
    }

    #[test]
    fn a_streak_survives_a_day_that_has_only_begun() {
        let days = |plays: &[u64]| -> Vec<Day> {
            plays
                .iter()
                .map(|plays| Day {
                    date: Date::constant(2026, 1, 1),
                    heard: Bucket {
                        plays: *plays,
                        ms: 0,
                    },
                })
                .collect()
        };
        assert_eq!(streak(&days(&[1, 0, 2, 3])), 2);
        assert_eq!(streak(&days(&[1, 0, 2, 3, 0])), 2);
        assert_eq!(streak(&days(&[1, 0, 0])), 0);
        assert_eq!(streak(&[]), 0);
    }

    #[test]
    fn a_late_answer_for_another_period_is_dropped() {
        let mut state = State::default();
        let old = state.ask("lv1", true);
        state.period = Period::Today;
        let new = state.ask("lv1", true);
        let answer = |seq| Answer {
            seq,
            part: Part::Summary,
            result: Ok(Data::Summary(Summary::default())),
        };
        state.receive(answer(old.seq));
        assert!(state.summary.is_loading());
        state.receive(answer(new.seq));
        assert!(state.summary.get().is_some());
    }

    #[test]
    fn a_user_name_cannot_change_the_address() {
        assert!(valid_user("lv1"));
        assert!(!valid_user("../me"));
        assert!(!valid_user("a?b"));
        assert!(!valid_user(""));
    }
}
