//! What was heard here, kept for the statistics page.
//!
//! Spotify never records what librespot plays, so stats.fm may miss it. Every
//! listen is written down here with the time really heard, skips included.
//! The rules and the row format follow Listening Stats
//! (Xndr2/listening-stats, MIT), so the two can read each other's exports.
//!
//! There is a file a month, and only the months that changed are written.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use jiff::tz::TimeZone;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::stats::{Bucket, Clock, Data, Day, Part, Rank, Recent, Request, Row, Span, Summary};

/// Heard this long, a song counts as played.
const PLAY_AFTER: u64 = 30_000;
/// So does one heard almost whole, however short.
const FULL_PLAY: f64 = 0.9;
/// Less than this is only passing by.
const MIN_SKIP: u64 = 1_000;
/// From the last tenth back to the first seconds: the song repeats.
const RESTART_TAIL: f64 = 0.9;
const RESTART_HEAD: u64 = 5_000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    #[default]
    Play,
    Skip,
}

/// One listen. The names are those of Listening Stats' exports.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Listen {
    #[serde(default)]
    pub track_uri: String,
    pub track_name: String,
    #[serde(default)]
    pub artist_name: String,
    #[serde(default)]
    pub artist_uri: String,
    #[serde(default)]
    pub album_name: String,
    #[serde(default)]
    pub album_uri: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub album_art: Option<String>,
    #[serde(default)]
    pub duration_ms: u64,
    pub played_ms: u64,
    /// Milliseconds since the Unix epoch, as is `ended_at`.
    pub started_at: i64,
    pub ended_at: i64,
    #[serde(default, rename = "type")]
    pub kind: Kind,
}

impl Listen {
    fn is_same(&self, other: &Self) -> bool {
        self.started_at == other.started_at && self.track_uri == other.track_uri
    }
}

/// The player at one moment.
#[derive(Clone, Debug)]
pub struct Seen {
    /// The song; its times are filled in by the tracker.
    pub song: Listen,
    pub playing: bool,
    pub position_ms: u64,
    /// The local engine's count of loaded tracks.
    pub sequence: Option<u64>,
}

struct Current {
    song: Listen,
    heard: Duration,
    playing_since: Option<Instant>,
    position_ms: u64,
    sequence: Option<u64>,
    recorded: bool,
}

impl Current {
    fn new(seen: Seen, at: Instant, wall: i64) -> Self {
        let mut song = seen.song;
        song.started_at = wall;
        Self {
            song,
            heard: Duration::ZERO,
            playing_since: seen.playing.then_some(at),
            position_ms: seen.position_ms,
            sequence: seen.sequence,
            recorded: false,
        }
    }

    /// Time heard, by the clock, so that seeking never adds any. Never more
    /// than the song lasts.
    fn heard_ms(&self, at: Instant) -> u64 {
        let running = self
            .playing_since
            .map_or(Duration::ZERO, |since| at.saturating_duration_since(since));
        let heard = u64::try_from((self.heard + running).as_millis()).unwrap_or(u64::MAX);
        match self.song.duration_ms {
            0 => heard,
            duration => heard.min(duration),
        }
    }

    fn counts(&self, heard: u64) -> bool {
        let duration = self.song.duration_ms;
        heard >= PLAY_AFTER || (duration > 0 && heard as f64 >= duration as f64 * FULL_PLAY)
    }

    fn row(&self, kind: Kind, at: Instant, wall: i64) -> Listen {
        Listen {
            played_ms: self.heard_ms(at),
            ended_at: wall,
            kind,
            ..self.song.clone()
        }
    }
}

/// Follows the player and tells which rows to write.
#[derive(Default)]
pub struct Tracker {
    current: Option<Current>,
}

impl Tracker {
    /// The rows to insert, or to put in place of the same listen's row.
    pub fn see(&mut self, seen: Option<Seen>, at: Instant, wall: i64) -> Vec<Listen> {
        let mut rows = Vec::new();
        let Some(seen) = seen else {
            // The player may only be reconnecting: the listen stays open.
            if let Some(current) = &mut self.current
                && let Some(since) = current.playing_since.take()
            {
                current.heard += at.saturating_duration_since(since);
            }
            return rows;
        };
        let goes_on = self.current.as_ref().is_some_and(|current| {
            current.song.track_uri == seen.song.track_uri && !restarted(current, &seen, at)
        });
        if !goes_on {
            rows.extend(self.finish(at, wall));
            self.current = Some(Current::new(seen, at, wall));
            return rows;
        }
        let Some(current) = &mut self.current else {
            return rows;
        };
        match (seen.playing, current.playing_since) {
            (false, Some(since)) => {
                current.heard += at.saturating_duration_since(since);
                current.playing_since = None;
            }
            (true, None) => {
                // Loaded paused, it begins when it is first played.
                if current.heard.is_zero() && !current.recorded {
                    current.song.started_at = wall;
                }
                current.playing_since = Some(at);
            }
            _ => {}
        }
        current.position_ms = seen.position_ms;
        current.sequence = seen.sequence.or(current.sequence);
        if current.song.duration_ms == 0 {
            current.song.duration_ms = seen.song.duration_ms;
        }
        // Written as soon as it counts, so that a crash can't lose it.
        if !current.recorded && current.counts(current.heard_ms(at)) {
            current.recorded = true;
            rows.push(current.row(Kind::Play, at, wall));
        }
        rows
    }

    /// The open listen as it stands, if it already counts.
    pub fn so_far(&self, at: Instant, wall: i64) -> Option<Listen> {
        self.current
            .as_ref()
            .filter(|current| current.recorded)
            .map(|current| current.row(Kind::Play, at, wall))
    }

    /// Closes the open listen.
    pub fn finish(&mut self, at: Instant, wall: i64) -> Option<Listen> {
        let current = self.current.take()?;
        let heard = current.heard_ms(at);
        if current.recorded || current.counts(heard) {
            Some(current.row(Kind::Play, at, wall))
        } else {
            (heard >= MIN_SKIP).then(|| current.row(Kind::Skip, at, wall))
        }
    }

    /// Forgets the open listen without writing it.
    pub fn forget(&mut self) {
        self.current = None;
    }
}

fn restarted(current: &Current, seen: &Seen, at: Instant) -> bool {
    let duration = current.song.duration_ms;
    let looped = duration > 0
        && current.position_ms as f64 >= duration as f64 * RESTART_TAIL
        && seen.position_ms < RESTART_HEAD;
    let reloaded = matches!((current.sequence, seen.sequence), (Some(a), Some(b)) if a != b)
        && seen.position_ms < current.position_ms
        && current.heard_ms(at) >= RESTART_HEAD;
    looped || reloaded
}

type Months = BTreeSet<String>;

fn month(ms: i64) -> String {
    jiff::Timestamp::from_millisecond(ms)
        .unwrap_or(jiff::Timestamp::UNIX_EPOCH)
        .to_zoned_datetime(TimeZone::UTC)
        .strftime("%Y-%m")
        .to_string()
}

/// Every listen kept, oldest first.
#[derive(Default)]
pub struct Listens {
    rows: Arc<Vec<Listen>>,
    dir: PathBuf,
    /// The files being read, until they are.
    loading: Option<mpsc::Receiver<Vec<Listen>>>,
    /// The months whose file is behind.
    dirty: Months,
    failed: Arc<AtomicBool>,
    /// Months whose last write may have failed.
    handed: Months,
}

impl Listens {
    /// Starts reading `dir` on a thread of its own.
    pub fn open(dir: PathBuf) -> Self {
        let (send, receive) = mpsc::channel();
        let from = dir.clone();
        let started = std::thread::Builder::new()
            .name("listens".into())
            .spawn(move || {
                let _ = send.send(read_all(&from));
            });
        if let Err(error) = started {
            log::warn!("could not read the listens: {error}");
        }
        Self {
            dir,
            loading: Some(receive),
            ..Self::default()
        }
    }

    /// Takes in what was read. With `wait`, until it is.
    fn settle(&mut self, wait: bool) {
        let Some(loading) = &self.loading else {
            return;
        };
        let read = if wait {
            loading.recv().unwrap_or_default()
        } else {
            match loading.try_recv() {
                Ok(read) => read,
                Err(mpsc::TryRecvError::Empty) => return,
                Err(mpsc::TryRecvError::Disconnected) => Vec::new(),
            }
        };
        self.loading = None;
        // What was heard meanwhile comes after.
        let since = std::mem::replace(&mut self.rows, Arc::new(read));
        for row in since.iter() {
            self.put(row.clone());
        }
    }

    /// All the rows, once the files are read.
    pub fn ready_rows(&mut self) -> Arc<Vec<Listen>> {
        self.settle(true);
        self.rows()
    }

    pub fn rows(&self) -> Arc<Vec<Listen>> {
        self.rows.clone()
    }

    /// Adds a row, or replaces the row of the same listen.
    pub fn put(&mut self, row: Listen) {
        self.dirty.insert(month(row.started_at));
        let rows = Arc::make_mut(&mut self.rows);
        let place = rows.partition_point(|held| held.started_at < row.started_at);
        let same = rows[place..]
            .iter()
            .take_while(|held| held.started_at == row.started_at)
            .position(|held| held.is_same(&row));
        match same {
            Some(ahead) => rows[place + ahead] = row,
            None => rows.insert(place, row),
        }
    }

    /// Adds what isn't there yet, and tells how much that was.
    pub fn import(&mut self, new: Vec<Listen>) -> usize {
        self.settle(true);
        let mut known: HashSet<(i64, String)> = self
            .rows
            .iter()
            .map(|row| (row.started_at, row.track_uri.clone()))
            .collect();
        let new: Vec<Listen> = new
            .into_iter()
            .filter(|row| known.insert((row.started_at, row.track_uri.clone())))
            .collect();
        let added = new.len();
        self.dirty
            .extend(new.iter().map(|row| month(row.started_at)));
        let rows = Arc::make_mut(&mut self.rows);
        rows.extend(new);
        rows.sort_by_key(|row| row.started_at);
        added
    }

    /// Hands the months that changed to `files`. With `wait`, reads what is
    /// on disk first if that isn't done, so that nothing is lost at exit.
    pub fn save(&mut self, files: &fastframe_file::Writer, wait: bool) {
        self.settle(wait && !self.dirty.is_empty());
        if self.loading.is_some() {
            return;
        }
        if self.failed.swap(false, Ordering::SeqCst) {
            self.dirty.append(&mut self.handed);
        }
        for name in std::mem::take(&mut self.dirty) {
            let rows: Vec<&Listen> = self
                .rows
                .iter()
                .filter(|row| month(row.started_at) == name)
                .collect();
            match serde_json::to_string(&rows) {
                Ok(text) => {
                    let failed = self.failed.clone();
                    files.write_or(
                        &self.dir.join(format!("{name}.json")),
                        text,
                        fastframe_file::Access::Private,
                        move || failed.store(true, Ordering::SeqCst),
                    );
                    self.handed.insert(name);
                }
                Err(error) => log::warn!("could not write the listens: {error}"),
            }
        }
    }
}

fn read_all(dir: &Path) -> Vec<Listen> {
    let mut rows = Vec::new();
    let files = std::fs::read_dir(dir).into_iter().flatten().flatten();
    for path in files.map(|entry| entry.path()) {
        if path.extension().is_none_or(|kind| kind != "json") {
            continue;
        }
        let read = std::fs::read(&path)
            .map_err(|error| error.to_string())
            .and_then(|text| {
                serde_json::from_slice::<Vec<Listen>>(&text).map_err(|error| error.to_string())
            });
        match read {
            Ok(mut month) => rows.append(&mut month),
            Err(error) => {
                // Set aside: the month's next write must not replace it.
                log::warn!("could not read {}: {error}", path.display());
                let _ = std::fs::rename(&path, path.with_extension("json.unreadable"));
            }
        }
    }
    rows.sort_by_key(|row| row.started_at);
    rows
}

/// The rows started within `span`, which are kept in that order.
fn within(rows: &[Listen], span: Span) -> &[Listen] {
    let from = rows.partition_point(|row| row.started_at < span.start);
    let to = rows.partition_point(|row| row.started_at < span.end);
    &rows[from..to.max(from)]
}

/// One part of the statistics page. Plays make the lists; the time heard
/// counts the skips too.
pub fn answer(
    rows: &[Listen],
    request: &Request,
    part: Part,
    now: &jiff::ZonedDateTime,
) -> Result<Data, String> {
    let window = crate::stats::window(request.period, now);
    let zone = now.time_zone();
    let heard = within(rows, window.now);
    let plays = || heard.iter().filter(|row| row.kind == Kind::Play);
    let sum = |rows: &[Listen]| rows.iter().map(|row| row.played_ms).sum::<u64>();
    let day = |ms: i64| {
        jiff::Timestamp::from_millisecond(ms)
            .ok()
            .map(|at| at.to_zoned_datetime(zone.clone()))
    };
    let kinds = |key: fn(&Listen) -> String| {
        let kinds: HashSet<String> = plays().map(key).collect();
        Some(kinds.len() as u64)
    };
    Ok(match part {
        Part::Summary => Data::Summary(Summary {
            plays: plays().count() as u64,
            ms: sum(heard),
            previous_ms: window.before.map(|before| sum(within(rows, before))),
            tracks: kinds(track_key),
            artists: kinds(artist_key),
            albums: kinds(album_key),
            skips: Some(heard.len() as u64 - plays().count() as u64),
        }),
        Part::Tracks => Data::Tracks(ranked(plays(), track_key, request.rank, |row| Row {
            uri: spotify(&row.track_uri),
            name: row.track_name.clone(),
            detail: row.artist_name.clone(),
            image: row.album_art.clone(),
            ..Row::default()
        })),
        Part::Artists => Data::Artists(ranked(plays(), artist_key, request.rank, |row| Row {
            uri: spotify(&row.artist_uri),
            name: row.artist_name.clone(),
            ..Row::default()
        })),
        Part::Albums => Data::Albums(ranked(
            plays().filter(|row| !row.album_name.is_empty()),
            album_key,
            request.rank,
            |row| Row {
                uri: spotify(&row.album_uri),
                name: row.album_name.clone(),
                detail: row.artist_name.clone(),
                image: row.album_art.clone(),
                ..Row::default()
            },
        )),
        // The player never says a song's genre.
        Part::Genres => return Err("the listens kept here have no genres".into()),
        Part::Recent => Data::Recent(
            rows.iter()
                .rev()
                .filter(|row| row.kind == Kind::Play)
                .take(crate::stats::RECENT_LIMIT)
                .map(|row| Recent {
                    row: Row {
                        uri: spotify(&row.track_uri),
                        name: row.track_name.clone(),
                        detail: row.artist_name.clone(),
                        image: row.album_art.clone(),
                        ..Row::default()
                    },
                    ended_at: jiff::Timestamp::from_millisecond(row.ended_at).ok(),
                })
                .collect(),
        ),
        Part::Clock => {
            let mut clock = Clock::default();
            let mut days = HashSet::new();
            for row in plays() {
                let Some(at) = day(row.started_at) else {
                    continue;
                };
                let hour = usize::try_from(at.hour()).unwrap_or(0);
                let weekday = usize::try_from(at.weekday().to_monday_zero_offset()).unwrap_or(0);
                for bucket in [&mut clock.hours[hour], &mut clock.weekdays[weekday]] {
                    bucket.plays += 1;
                    bucket.ms += row.played_ms;
                }
                days.insert(at.date());
            }
            clock.active_days = Some(days.len());
            Data::Clock(clock)
        }
        Part::Days => {
            let mut heard: HashMap<_, Bucket> = HashMap::new();
            for row in rows.iter().filter(|row| row.kind == Kind::Play) {
                if let Some(at) = day(row.started_at) {
                    let bucket = heard.entry(at.date()).or_default();
                    bucket.plays += 1;
                    bucket.ms += row.played_ms;
                }
            }
            Data::Days(
                crate::stats::heatmap_dates(now.date())
                    .map(|date| Day {
                        date,
                        heard: heard.get(&date).copied().unwrap_or_default(),
                    })
                    .collect(),
            )
        }
    })
}

/// `uri` if the app can open it.
fn spotify(uri: &str) -> String {
    let known = ["spotify:track:", "spotify:artist:", "spotify:album:"]
        .iter()
        .any(|kind| uri.strip_prefix(kind).is_some_and(|id| id.len() == 22));
    if known { uri.to_owned() } else { String::new() }
}

fn track_key(row: &Listen) -> String {
    if row.track_uri.is_empty() {
        format!("{}|{}", row.track_name, row.artist_name).to_lowercase()
    } else {
        row.track_uri.clone()
    }
}

/// By name: an import often lacks the URI that the player gives.
fn artist_key(row: &Listen) -> String {
    row.artist_name.to_lowercase()
}

fn album_key(row: &Listen) -> String {
    format!("{}|{}", row.album_name, row.artist_name).to_lowercase()
}

fn ranked<'a>(
    rows: impl Iterator<Item = &'a Listen>,
    key: fn(&Listen) -> String,
    rank: Rank,
    describe: fn(&Listen) -> Row,
) -> Vec<Row> {
    let mut found: BTreeMap<String, (Row, u64, u64)> = BTreeMap::new();
    for row in rows {
        let (held, plays, ms) = found
            .entry(key(row))
            .or_insert_with(|| (describe(row), 0, 0));
        *plays += 1;
        *ms += row.played_ms;
        if held.uri.is_empty() || held.image.is_none() {
            let other = describe(row);
            if held.uri.is_empty() {
                held.uri = other.uri;
            }
            held.image = held.image.take().or(other.image);
        }
    }
    let mut out: Vec<Row> = found
        .into_values()
        .filter(|(row, _, _)| !row.name.is_empty())
        .map(|(row, plays, ms)| Row {
            plays: Some(plays),
            ms: Some(ms),
            ..row
        })
        .collect();
    out.sort_by_key(|row| {
        std::cmp::Reverse(match rank {
            Rank::Plays => (row.plays, row.ms),
            Rank::Time => (row.ms, row.plays),
        })
    });
    out.truncate(crate::stats::TOP_LIMIT);
    out
}

/// Listening Stats' own export, which it reads back.
pub fn to_json(rows: &[Listen]) -> Result<String, String> {
    serde_json::to_string_pretty(&serde_json::json!({
    "format": "listening-stats",
    "version": 3,
           "events": rows,
       }))
    .map_err(|error| error.to_string())
}

const CSV: &str = "Track,Artist,Album,Duration (ms),Played (ms),Started At,Ended At,Type,\
     Track URI,Artist URI,Album URI,Album Art";

pub fn to_csv(rows: &[Listen]) -> String {
    let date = |ms: i64| {
        jiff::Timestamp::from_millisecond(ms)
            .map(|at| at.to_string())
            .unwrap_or_default()
    };
    let mut out = format!("{CSV}\n");
    for row in rows {
        let fields = [
            row.track_name.clone(),
            row.artist_name.clone(),
            row.album_name.clone(),
            row.duration_ms.to_string(),
            row.played_ms.to_string(),
            date(row.started_at),
            date(row.ended_at),
            match row.kind {
                Kind::Play => "play".into(),
                Kind::Skip => "skip".into(),
            },
            row.track_uri.clone(),
            row.artist_uri.clone(),
            row.album_uri.clone(),
            row.album_art.clone().unwrap_or_default(),
        ];
        out.push_str(&fields.map(|field| csv_field(&field)).join(","));
        out.push('\n');
    }
    out
}

/// Quoted, and never taken for a formula by a spreadsheet.
fn csv_field(text: &str) -> String {
    let guard = if text.starts_with(['=', '+', '-', '@']) {
        "'"
    } else {
        ""
    };
    format!("\"{guard}{}\"", text.replace('"', "\"\""))
}

/// The records of a CSV file, whose quoted fields may hold line breaks.
fn csv_records(text: &str) -> Vec<Vec<String>> {
    let mut records = Vec::new();
    let mut record = Vec::new();
    let mut field = String::new();
    let mut quoted = false;
    let mut chars = text.trim_start_matches('\u{feff}').chars().peekable();
    while let Some(char) = chars.next() {
        match char {
            '"' if quoted && chars.peek() == Some(&'"') => {
                chars.next();
                field.push('"');
            }
            '"' => quoted = !quoted,
            ',' if !quoted => record.push(std::mem::take(&mut field)),
            '\r' if !quoted => {}
            '\n' if !quoted => {
                record.push(std::mem::take(&mut field));
                records.push(std::mem::take(&mut record));
            }
            _ => field.push(char),
        }
    }
    if !field.is_empty() || !record.is_empty() {
        record.push(field);
        records.push(record);
    }
    records.retain(|record| record.iter().any(|field| !field.trim().is_empty()));
    records
}

fn parse_csv(text: &str) -> Result<Vec<Listen>, String> {
    let mut records = csv_records(text).into_iter();
    let header = records.next().unwrap_or_default().join(",");
    if !CSV.starts_with(header.trim()) || header.split(',').count() < 7 {
        return Err("this CSV is not a play history".into());
    }
    let time = |text: &str| {
        text.parse::<jiff::Timestamp>()
            .ok()
            .map(|at| at.as_millisecond())
    };
    Ok(records
        .filter_map(|record| {
            let field = |index: usize| {
                let text = record.get(index).map_or("", String::as_str);
                match text.strip_prefix('\'') {
                    Some(rest) if rest.starts_with(['=', '+', '-', '@']) => rest.to_owned(),
                    _ => text.to_owned(),
                }
            };
            Some(Listen {
                track_name: field(0),
                artist_name: field(1),
                album_name: field(2),
                duration_ms: field(3).parse().unwrap_or(0),
                played_ms: field(4).parse().ok()?,
                started_at: time(&field(5))?,
                ended_at: time(&field(6))?,
                kind: if field(7) == "skip" {
                    Kind::Skip
                } else {
                    Kind::Play
                },
                track_uri: field(8),
                artist_uri: field(9),
                album_uri: field(10),
                album_art: Some(field(11)).filter(|art| !art.is_empty()),
            })
        })
        .collect())
}

/// A row of Spotify's extended streaming history. Only the song is read: the
/// address, country and device in there are left alone.
fn from_spotify(record: &Value) -> Option<Listen> {
    let text = |key: &str| record[key].as_str().unwrap_or_default().to_owned();
    let played = record["ms_played"].as_u64().filter(|played| *played > 0)?;
    let ended = record["ts"]
        .as_str()?
        .parse::<jiff::Timestamp>()
        .ok()?
        .as_millisecond();
    Some(Listen {
        track_name: text("master_metadata_track_name"),
        artist_name: text("master_metadata_album_artist_name"),
        album_name: text("master_metadata_album_album_name"),
        track_uri: text("spotify_track_uri"),
        played_ms: played,
        started_at: ended.checked_sub(i64::try_from(played).ok()?)?,
        ended_at: ended,
        kind: if played < PLAY_AFTER {
            Kind::Skip
        } else {
            Kind::Play
        },
        ..Listen::default()
    })
}

/// The files of a play history in Spotify's archive.
fn is_history(name: &str) -> bool {
    let file = name.rsplit('/').next().unwrap_or_default().to_lowercase();
    file.ends_with(".json")
        && (file.starts_with("streaming_history_audio_") || file.starts_with("endsong_"))
}

/// More than any month of music takes, and little enough to hold.
const LARGEST_FILE: u64 = 512 * 1024 * 1024;

/// Reads the play histories in `paths`, zip archives from Spotify included.
/// Blocks; not for the UI thread.
pub fn read_files(paths: &[PathBuf]) -> Result<Vec<Listen>, String> {
    use std::io::Read as _;
    let mut rows = Vec::new();
    for path in paths {
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        let fail = |error: String| format!("{name}: {error}");
        if !name.to_lowercase().ends_with(".zip") {
            let text = std::fs::read_to_string(path).map_err(|error| fail(error.to_string()))?;
            rows.extend(parse_import(&name, &text).map_err(fail)?);
            continue;
        }
        let file = std::fs::File::open(path).map_err(|error| fail(error.to_string()))?;
        let mut archive = zip::ZipArchive::new(file).map_err(|error| fail(error.to_string()))?;
        let mut found = false;
        for index in 0..archive.len() {
            let entry = archive
                .by_index(index)
                .map_err(|error| fail(error.to_string()))?;
            let inner = entry
                .name()
                .map(|name| name.into_owned())
                .map_err(|error| fail(error.to_string()))?;
            if !is_history(&inner) {
                continue;
            }
            found = true;
            let mut text = String::new();
            entry
                .take(LARGEST_FILE)
                .read_to_string(&mut text)
                .map_err(|error| fail(error.to_string()))?;
            // A year of podcasts only holds nothing, which is no failure.
            rows.extend(parse_import(&inner, &text).unwrap_or_default());
        }
        if !found {
            return Err(fail("no streaming history in this archive".into()));
        }
    }
    Ok(rows)
}

/// How often one song was heard here.
pub fn song(rows: &[Listen], uri: &str, now: &jiff::ZonedDateTime) -> crate::stats::SongStats {
    let sum = |rows: &[Listen]| {
        let mut sum = Bucket::default();
        for row in rows {
            if row.kind == Kind::Play && row.track_uri == uri {
                sum.plays += 1;
                sum.ms += row.played_ms;
            }
        }
        sum
    };
    crate::stats::SongStats {
        all: sum(rows),
        weeks: crate::stats::song_weeks(now).map(|week| sum(within(rows, week))),
    }
}

/// Reads an export of Listening Stats, of this app, or of Spotify itself.
pub fn parse_import(name: &str, text: &str) -> Result<Vec<Listen>, String> {
    let rows = if name.to_lowercase().ends_with(".csv") {
        parse_csv(text)?
    } else {
        let mut json: Value = serde_json::from_str(text.trim_start_matches('\u{feff}'))
            .map_err(|_| "the file is not valid JSON".to_owned())?;
        let rows = if json.is_array() {
            json.take()
        } else {
            json["events"].take()
        };
        let Value::Array(rows) = rows else {
            return Err("the file holds no play history".into());
        };
        rows.into_iter()
            .filter_map(|row| {
                if row.get("ms_played").is_some() {
                    from_spotify(&row)
                } else {
                    serde_json::from_value(row).ok()
                }
            })
            .collect()
    };
    let now = jiff::Timestamp::now().as_millisecond();
    let rows: Vec<Listen> = rows
        .into_iter()
        .filter(|row: &Listen| {
            !row.track_name.is_empty()
                && row.started_at > 0
                && row.ended_at >= row.started_at
                && row.started_at <= now
        })
        .collect();
    if rows.is_empty() {
        return Err("the file holds no play history".into());
    }
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stats::Period;

    const TRACK: &str = "spotify:track:4uLU6hMCjMI75M1A2tKUQC";

    fn seen(uri: &str, playing: bool, position_ms: u64) -> Option<Seen> {
        Some(Seen {
            song: Listen {
                track_uri: uri.into(),
                track_name: uri.into(),
                artist_name: "Artist".into(),
                duration_ms: 200_000,
                ..Listen::default()
            },
            playing,
            position_ms,
            sequence: None,
        })
    }

    struct Player {
        tracker: Tracker,
        start: Instant,
        rows: Vec<Listen>,
    }

    impl Player {
        fn new() -> Self {
            Self {
                tracker: Tracker::default(),
                start: Instant::now(),
                rows: Vec::new(),
            }
        }

        fn at(&mut self, second: u64, seen: Option<Seen>) {
            let at = self.start + Duration::from_secs(second);
            let wall = 1_000_000 + second as i64 * 1000;
            self.rows.extend(self.tracker.see(seen, at, wall));
        }
    }

    #[test]
    fn a_listen_is_written_once_it_counts_then_with_all_its_time() {
        let mut player = Player::new();
        player.at(0, seen("a", true, 0));
        player.at(29, seen("a", true, 29_000));
        assert!(player.rows.is_empty());
        player.at(31, seen("a", true, 31_000));
        assert_eq!(player.rows.len(), 1);
        // A pause and a seek add nothing.
        player.at(40, seen("a", false, 40_000));
        player.at(100, seen("a", true, 150_000));
        player.at(110, seen("b", true, 0));
        assert_eq!(player.rows.len(), 2);
        assert_eq!(player.rows[1].played_ms, 50_000);
        assert!(player.rows[0].is_same(&player.rows[1]));
        assert_eq!(player.rows[1].kind, Kind::Play);
    }

    #[test]
    fn leaving_early_is_a_skip_and_passing_by_is_nothing() {
        let mut player = Player::new();
        player.at(0, seen("a", true, 0));
        player.at(10, seen("b", true, 0));
        assert_eq!(player.rows[0].kind, Kind::Skip);
        assert_eq!(player.rows[0].played_ms, 10_000);
        player.at(10, seen("c", true, 0));
        assert_eq!(player.rows.len(), 1);
    }

    #[test]
    fn a_song_on_repeat_is_heard_each_time() {
        let mut player = Player::new();
        player.at(0, seen("a", true, 0));
        player.at(100, seen("a", true, 100_000));
        player.at(199, seen("a", true, 199_000));
        player.at(201, seen("a", true, 1_000));
        player.at(260, seen("a", true, 60_000));
        let starts: HashSet<i64> = player.rows.iter().map(|row| row.started_at).collect();
        assert_eq!(starts.len(), 2);
    }

    #[test]
    fn a_player_that_comes_back_goes_on_with_the_same_listen() {
        let mut player = Player::new();
        player.at(0, seen("a", true, 0));
        player.at(20, None);
        player.at(50, seen("a", true, 20_000));
        assert!(player.rows.is_empty());
        player.at(61, seen("a", true, 31_000));
        assert_eq!(player.rows.len(), 1);
        assert_eq!(player.rows[0].played_ms, 31_000);
    }

    fn listen(started_at: i64, kind: Kind, played_ms: u64) -> Listen {
        Listen {
            track_uri: TRACK.into(),
            track_name: "Song, \"live\"".into(),
            artist_name: "=Artist".into(),
            album_name: "Album\nTwo".into(),
            played_ms,
            started_at,
            ended_at: started_at + played_ms as i64,
            kind,
            ..Listen::default()
        }
    }

    #[test]
    fn exports_read_back_whole() {
        let rows = vec![
            listen(1_700_000_000_000, Kind::Play, 100_000),
            listen(1_700_000_200_000, Kind::Skip, 5_000),
        ];
        assert_eq!(parse_import("a.csv", &to_csv(&rows)).unwrap(), rows);
        assert_eq!(
            parse_import("a.json", &to_json(&rows).unwrap()).unwrap(),
            rows
        );
    }

    #[test]
    fn spotifys_history_is_read_without_its_podcasts() {
        let text = format!(
            r#"[{{"ts":"2023-01-02T03:04:05Z","ms_played":100000,"ip_addr":"1.2.3.4",
        "master_metadata_track_name":"Song","master_metadata_album_artist_name":"Artist",
        "master_metadata_album_album_name":"Album","spotify_track_uri":"{TRACK}"}},
{{"ts":"2023-01-02T03:04:05Z","ms_played":100000,
        "master_metadata_track_name":null,"episode_name":"Talk"}}]"#
        );
        let rows = parse_import("Streaming_History_Audio_2023.json", &text).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].ended_at - rows[0].started_at, 100_000);
        assert!(parse_import("a.json", "{}").is_err());
    }

    #[test]
    fn listens_survive_a_restart_and_an_import_adds_no_double() {
        let dir = std::env::temp_dir().join(format!("spotifast-listens-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("2020-01.json"), "not json").unwrap();
        let files = fastframe_file::Writer::new();
        let mut listens = Listens::open(dir.clone());
        let january = listen(1_704_100_000_000, Kind::Play, 100_000);
        listens.put(january.clone());
        listens.put(listen(1_704_100_000_000, Kind::Play, 150_000));
        listens.save(&files, true);
        assert_eq!(listens.import(vec![january]), 0);
        assert_eq!(
            listens.import(vec![listen(1_707_000_000_000, Kind::Play, 90_000)]),
            1
        );
        listens.save(&files, true);
        assert!(files.flush(Duration::from_secs(10)));

        let mut again = Listens::open(dir.clone());
        again.settle(true);
        assert_eq!(again.rows().len(), 2);
        assert_eq!(again.rows()[0].played_ms, 150_000);
        assert!(dir.join("2024-01.json").exists() && dir.join("2024-02.json").exists());
        assert!(dir.join("2020-01.json.unreadable").exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn figures_come_from_the_rows_alone() {
        let now: jiff::ZonedDateTime = "2026-12-29T12:00:00+01:00[Europe/Paris]".parse().unwrap();
        let noon = now.timestamp().as_millisecond();
        let hour = 3_600_000;
        let rows = vec![
            listen(noon - 24 * hour, Kind::Play, 60_000),
            listen(noon - 2 * hour, Kind::Play, 100_000),
            listen(noon - hour, Kind::Skip, 5_000),
        ];
        let request = Request {
            seq: 1,
            source: crate::stats::Source::Local,
            user: String::new(),
            period: Period::Today,
            rank: Rank::Plays,
        };
        let part = |part| answer(&rows, &request, part, &now);
        let Ok(Data::Summary(summary)) = part(Part::Summary) else {
            panic!("no summary");
        };
        assert_eq!((summary.plays, summary.ms), (1, 105_000));
        assert_eq!(summary.previous_ms, Some(60_000));
        assert_eq!(summary.skips, Some(1));
        let Ok(Data::Tracks(tracks)) = part(Part::Tracks) else {
            panic!("no tracks");
        };
        assert_eq!(tracks.len(), 1);
        assert_eq!(tracks[0].ms, Some(100_000));
        let Ok(Data::Clock(clock)) = part(Part::Clock) else {
            panic!("no clock");
        };
        assert_eq!(clock.hours[10].plays, 1);
        let Ok(Data::Days(days)) = part(Part::Days) else {
            panic!("no days");
        };
        assert_eq!(crate::stats::streak(&days), 2);
        assert!(part(Part::Genres).is_err());
    }
}
