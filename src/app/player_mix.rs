//! One list of Spotify songs and local files, played by two players.
//!
//! Soloist plays Spotify's songs and cannot open a local file; the built-in
//! player opens the files. A list holding both is therefore ordered here,
//! shuffled or not, and handed over in runs: neighbouring songs of one kind
//! go to the player that can play them, and the next run starts as the last
//! song of this one ends. Edits to the queue change the order kept here, and
//! the player gets the changed rest once the current song ends.

use super::*;
use rand::seq::SliceRandom;

/// How long before a song's end the next run is asked for. Soloist answers
/// over the network, and its clock is an estimate.
const SOLOIST_LEAD: Duration = Duration::from_millis(600);
const BUILT_IN_LEAD: Duration = Duration::from_millis(200);
/// A song seen this close to its end has ended when another one follows.
const NEAR_END: Duration = Duration::from_secs(4);
/// How long a run may take to start before the mix gives up on it.
const START_WAIT: Duration = Duration::from_secs(30);
/// How often a player is told again to leave the order alone.
const OPTIONS_RETRY: Duration = Duration::from_secs(8);
/// How many upcoming songs the queue shows.
const QUEUE_SHOWN: usize = 200;

pub(super) struct Mix {
    /// The playlist these songs come from, or nothing for a plain list.
    pub(super) context: String,
    /// Whether rows the playlist loads later still join.
    grows: bool,
    /// How many rows of the playlist have been looked at.
    read: usize,
    /// The list's own order, for when shuffle is turned off.
    original: Vec<String>,
    /// The songs in the order they play.
    rows: Vec<PlayableItem>,
    at: usize,
    /// The rows the player holds: `from..until`.
    from: usize,
    until: usize,
    /// The order changed after the player got its run.
    stale: bool,
    /// Rows at the end the queue does not show.
    hidden: usize,
    /// The rows are only the start of what the context still holds, so the
    /// last one is handed back to the context, which carries on from it.
    continues: bool,
    pub(super) shuffle: bool,
    pub(super) repeat: RepeatMode,
    /// When the current run was asked for, until its song plays.
    starting: Option<Instant>,
    near_end: Option<Instant>,
    options_sent: Option<Instant>,
}

impl Mix {
    fn uri(&self) -> &str {
        self.rows[self.at].uri()
    }

    /// Whether another run has to start after the current song.
    fn run_ends_here(&self) -> bool {
        self.stale || self.at + 1 >= self.until
    }

    fn has_next(&self) -> bool {
        self.at + 1 < self.rows.len() || self.repeat == RepeatMode::Context
    }
}

fn is_file(uri: &str) -> bool {
    uri.starts_with(LOCAL_URI_PREFIX)
}

/// The rows from `at` on that one player can play in a row.
fn run_end(rows: &[PlayableItem], at: usize) -> usize {
    let file = is_file(rows[at].uri());
    let length = rows[at..]
        .iter()
        .take(MAX_PLAYED_URIS)
        .take_while(|row| is_file(row.uri()) == file)
        .count();
    at + length
}

impl App {
    /// The rows of a playlist that can play here, each with its place in it.
    fn mix_rows(&self, playlist_uri: &str, from: usize) -> Vec<(usize, PlayableItem)> {
        let Some(page) = playlist_uri
            .strip_prefix("spotify:playlist:")
            .and_then(|id| self.playlist_pages.get(id))
            .filter(|page| page.items.base_offset == 0)
        else {
            return Vec::new();
        };
        page.items
            .items
            .iter()
            .enumerate()
            .skip(from)
            .filter_map(|(index, row)| Some((index, row.playable()?)))
            .filter(|(_, item)| {
                self.mix_can_play(item) && !self.hidden_in(playlist_uri, item.uri())
            })
            .map(|(index, item)| {
                let mut item = item.clone();
                self.dress_local(&mut item);
                (index, item)
            })
            .collect()
    }

    fn mix_can_play(&self, item: &PlayableItem) -> bool {
        if is_file(item.uri()) {
            return self.local_file(item.uri()).is_some();
        }
        !item.uri().is_empty()
            && !matches!(item, PlayableItem::Track(track)
         if track.is_local || track.is_playable == Some(false))
    }

    /// Whether both players are there and playback belongs on this computer.
    fn mix_possible(&self) -> bool {
        self.soloist_device_id.is_some()
            && self.local_ready
            && self.local.connected
            && !self.soloist_waiting()
            && (matches!(self.target(), Target::Local) || self.targets_own_soloist())
    }

    /// Starts `request` as a mix when its list holds both kinds of song.
    /// Returns whether it did.
    pub(super) fn start_mix(&mut self, request: &PlayRequest, shuffle: bool) -> bool {
        if !self.mix_possible() {
            return false;
        }
        let context = request.context_uri.clone().unwrap_or_default();
        let from_playlist = request.uris.is_empty();
        let rows = if from_playlist {
            self.mix_rows(&context, 0)
        } else {
            let files = request.uris.iter().filter(|uri| is_file(uri)).count();
            if files == 0 || files == request.uris.len() {
                return false;
            }
            request
                .uris
                .iter()
                .enumerate()
                .map(|(index, uri)| (index, self.mix_item(uri)))
                .filter(|(_, item)| self.mix_can_play(item))
                .collect()
        };
        let files = rows.iter().filter(|(_, row)| is_file(row.uri())).count();
        if files == 0 || files == rows.len() {
            return false;
        }
        let start = match (&request.offset_uri, request.offset_position) {
            (Some(uri), _) => rows.iter().position(|(_, row)| row.uri() == uri),
            (None, Some(position)) => rows
                .iter()
                .position(|(index, _)| *index == position as usize),
            (None, None) if shuffle => Some(rand::random_range(0..rows.len())),
            (None, None) => Some(0),
        };
        // The chosen row may not be loaded yet, or its file may be missing.
        let Some(start) = start else {
            return false;
        };
        let repeat = self
            .now_playing()
            .map_or(self.repeat_wanted, |now| now.repeat);
        let read = self.mix_read(&context);
        let mix = Mix::new(
            context,
            from_playlist,
            read,
            rows.into_iter().map(|(_, row)| row).collect(),
            start,
            shuffle,
            repeat,
        );
        log::info!(
            "mixing {} songs, {files} of them local files, from both players",
            mix.rows.len()
        );
        self.mix = Some(mix);
        self.mix_take_queued_songs();
        self.mix_send(start_of(shuffle, start), request.position_ms);
        true
    }

    /// Shows a renamed local file in the rows still to play.
    pub(super) fn mix_redress(&mut self, uri: &str, shown: &PlayableItem) {
        let rows = self.mix.iter_mut().flat_map(|mix| &mut mix.rows);
        for row in rows.filter(|row| row.uri() == uri) {
            row.clone_from(shown);
        }
    }

    /// How many rows of the playlist are loaded.
    fn mix_read(&self, context: &str) -> usize {
        context
            .strip_prefix("spotify:playlist:")
            .and_then(|id| self.playlist_pages.get(id))
            .map_or(0, |page| page.items.items.len())
    }

    fn mix_item(&self, uri: &str) -> PlayableItem {
        if is_file(uri) {
            let mut item = self.tagged_local_item(uri);
            self.dress_local(&mut item);
            return item;
        }
        self.optimistic_queue_item(uri, "")
    }

    /// Songs queued by hand before the mix keep their place at its front.
    /// The player holding them forgets them, or they would play twice.
    fn mix_take_queued_songs(&mut self) {
        if self.manual_queue.is_empty() {
            return;
        }
        let queued = self.manual_queue.clone();
        if self.connect_queue_editable() {
            let shown = self.queued_rows_len();
            let rows: Vec<(usize, String)> = self
                .queue
                .get()
                .map(|queue| {
                    queue.queue[..shown]
                        .iter()
                        .enumerate()
                        .rev()
                        .map(|(index, row)| (index, row.uri().to_owned()))
                        .collect()
                })
                .unwrap_or_default();
            if !rows.is_empty() {
                self.backend.edit_queue(QueueEdit::Remove { rows });
            }
        } else if self.queue_locally_reorderable() {
            self.backend.player(PlayerCommand::ClearQueue);
        }
        let items: Vec<PlayableItem> = queued.iter().map(|uri| self.mix_item(uri)).collect();
        if let Some(mix) = &mut self.mix {
            let next = mix.at + 1;
            mix.rows.splice(next..next, items);
        }
    }

    /// Whether a local file can join what Soloist plays: the songs it has
    /// coming are known, and the built-in player is there for the file.
    pub(super) fn mix_can_take_file(&self) -> bool {
        self.mix.is_none()
            && self.queued_play.is_none()
            && matches!(self.queue, Loadable::Loaded(_))
            && self.targets_own_soloist()
            && self.mix_possible()
            && self.now_playing_live().is_some()
    }

    /// Turns what Soloist plays into a mix, so that a local file can be
    /// queued: Spotify's own queue refuses one. The song goes on playing and
    /// the songs shown as coming keep their order.
    pub(super) fn mix_for_queued_file(&mut self) {
        if !self.mix_can_take_file() {
            return;
        }
        let Some(now) = self.now_playing_live() else {
            return;
        };
        let current = self
            .now_playing_item()
            .filter(|item| item.uri() == now.uri)
            .unwrap_or_else(|| self.mix_item(&now.uri));
        let mut rows = vec![current];
        let queued = self.queued_rows_len();
        if let Loadable::Loaded(queue) = &self.queue {
            let upcoming = &queue.queue[queued..];
            // A queue read before this song started still lists it.
            let behind = queue
                .currently_playing
                .as_ref()
                .is_some_and(|item| item.uri() != now.uri);
            let first = upcoming
                .iter()
                .position(|row| behind && row.uri() == now.uri)
                .map_or(0, |index| index + 1);
            rows.extend(
                upcoming[first..]
                    .iter()
                    .filter(|row| self.mix_can_play(row))
                    .cloned(),
            );
        }
        let context = self.playing_context_uri().unwrap_or_default();
        let mut mix = Mix::new(context, false, 0, rows, 0, false, now.repeat);
        mix.shuffle = now.shuffle;
        mix.continues = true;
        // Soloist holds its own order: the next song comes from this one.
        mix.stale = true;
        log::info!("mixing a queued local file into what Soloist plays");
        self.mix = Some(mix);
        self.mix_take_queued_songs();
        self.mix_show_queue();
    }

    /// The play that carries on with the mix's context from its last row,
    /// when the rows were only the start of it.
    fn mix_continuation(&self) -> Option<PlayRequest> {
        let mix = self.mix.as_ref().filter(|mix| mix.continues)?;
        let last = mix.rows.last()?.uri();
        if is_file(last) || mix.context.is_empty() {
            return None;
        }
        let request = PlayRequest::context(mix.context.clone()).starting_at_uri(last);
        let id = util::uri_id(&mix.context)?;
        // A recommendation that follows the end is not in the context.
        let holds = match util::uri_kind(&mix.context) {
            _ if plays_liked_songs(&request) => true,
            Some("playlist") => self.playlist_pages.get(id).is_none_or(|page| {
                !page.items.is_complete()
                    || page
                        .items
                        .items
                        .iter()
                        .filter_map(PlaylistItem::playable)
                        .any(|item| item.uri() == last)
            }),
            Some("album") => self.album_pages.get(id).is_none_or(|page| {
                !page.tracks.is_complete()
                    || page.tracks.items.iter().any(|track| track.uri == last)
            }),
            Some("show") => true,
            // Spotify starts no other kind at a chosen song.
            _ => false,
        };
        holds.then_some(request)
    }

    /// Hands the run starting at row `at` to the player that can play it.
    fn mix_send(&mut self, at: usize, position_ms: u32) {
        let continuation = self.mix_continuation();
        let Some(mix) = &mut self.mix else {
            return;
        };
        if let Some(mut request) = continuation.clone()
            && at + 1 == mix.rows.len()
        {
            let (shuffle, repeat) = (mix.shuffle, mix.repeat);
            log::info!("mix: {} carries on", mix.context);
            self.mix = None;
            if self.local.is_active() && self.local.playback == Playback::Playing {
                self.backend.player(PlayerCommand::Toggle);
            }
            self.hand_to_soloist();
            request.position_ms = position_ms;
            self.start_play(request, shuffle);
            // Soloist was told to play its part once and in order.
            if repeat != RepeatMode::Off {
                self.set_repeat(repeat);
            }
            return;
        }
        // Whether the player leaves songs of its run behind.
        let skips = mix.stale || mix.near_end.is_none();
        mix.at = at;
        mix.from = at;
        mix.until = run_end(&mix.rows, at);
        if continuation.is_some() {
            mix.until = mix.until.min(mix.rows.len() - 1);
        }
        mix.stale = false;
        mix.starting = Some(Instant::now());
        mix.near_end = None;
        mix.options_sent = None;
        let file = is_file(mix.uri());
        let uris: Vec<String> = mix.rows[at..mix.until]
            .iter()
            .map(|row| row.uri().to_owned())
            .collect();
        let context = mix.context.clone();
        let shuffle = mix.shuffle;
        let repeat = if mix.repeat == RepeatMode::Track {
            RepeatMode::Track
        } else {
            RepeatMode::Off
        };
        let was_local = matches!(self.target(), Target::Local) && self.local.is_active();
        self.shuffle_set_at = Some(Instant::now());
        if file {
            self.play_files_here(uris, 0, position_ms, Some(false), repeat);
        } else {
            // A file with more songs behind it would run into the next one
            // before Soloist takes over.
            if skips && was_local && self.local.playback == Playback::Playing {
                self.backend.player(PlayerCommand::Toggle);
            }
            self.hand_to_soloist();
            let mut request = PlayRequest::tracks(uris).starting_at_index(0);
            request.position_ms = position_ms;
            self.start_routed(request, false);
        }
        self.assumed_context = Some(AssumedContext {
            uri: context,
            shuffle: shuffle.then_some(true),
            at: Instant::now(),
        });
        self.mix_show_queue();
    }

    /// Starts the song after the current one, wherever it plays. Returns
    /// whether there was one.
    fn mix_advance(&mut self) -> bool {
        let Some(mix) = &mut self.mix else {
            return false;
        };
        let mut next = mix.at + 1;
        if next >= mix.rows.len() {
            if mix.repeat != RepeatMode::Context {
                self.mix = None;
                return false;
            }
            next = 0;
            if mix.shuffle {
                mix.rows.shuffle(&mut rand::rng());
            }
        }
        let uri = mix.rows[next].uri().to_owned();
        self.consume_manual_queue_head(&uri);
        self.mix_send(next, 0);
        true
    }

    /// Next, when another player has to take over. Returns whether it did;
    /// otherwise the player skips by itself.
    pub(super) fn mix_next(&mut self) -> bool {
        let Some(mix) = &mut self.mix else {
            return false;
        };
        if !mix.run_ends_here() {
            mix.at += 1;
            return false;
        }
        self.mix_advance()
    }

    /// Previous, when the song before is on the other player.
    pub(super) fn mix_previous(&mut self) -> bool {
        if self
            .now_playing()
            .is_none_or(|now| now.position_ms > RESTART_BEFORE_PREVIOUS)
        {
            return false;
        }
        let Some(mix) = &self.mix else {
            return false;
        };
        if mix.at == 0 || (mix.at > mix.from && !mix.stale) {
            return false;
        }
        let at = mix.at - 1;
        self.mix_send(at, 0);
        true
    }

    /// Plays a row of the queue; the rows above it go with it.
    pub(super) fn mix_play_row(&mut self, index: usize, uri: &str) -> bool {
        let Some(mix) = &self.mix else {
            return false;
        };
        let next = mix.at + 1;
        let at = if mix
            .rows
            .get(next + index)
            .is_some_and(|row| row.uri() == uri)
        {
            next + index
        } else if let Some(found) = mix.rows[next.min(mix.rows.len())..]
            .iter()
            .position(|row| row.uri() == uri)
        {
            next + found
        } else {
            return false;
        };
        let passed: Vec<String> = mix.rows[next..=at]
            .iter()
            .map(|row| row.uri().to_owned())
            .collect();
        for uri in &passed {
            if let Some(manual) = self.manual_queue.iter().position(|queued| queued == uri) {
                self.remove_manual_queue_row(manual);
            }
        }
        // Skipped rows leave the order, as they leave any queue.
        if let Some(mix) = &mut self.mix {
            mix.rows.drain(next..at);
        }
        self.mix_send(next, 0);
        true
    }

    /// Shows what the mix plays next as the queue.
    pub(super) fn mix_show_queue(&mut self) -> bool {
        let Some(mix) = &mut self.mix else {
            return false;
        };
        let upcoming = &mix.rows[mix.at + 1..];
        let shown = upcoming.len().min(QUEUE_SHOWN);
        mix.hidden = upcoming.len() - shown;
        let queue = Queue {
            currently_playing: Some(mix.rows[mix.at].clone()),
            queue: upcoming[..shown].to_vec(),
        };
        let songs = queue
            .queue
            .iter()
            .filter(|row| !is_file(row.uri()))
            .map(|row| row.uri().to_owned())
            .collect();
        self.queue = Loadable::Loaded(queue);
        // An answer still on its way describes one player's part alone.
        self.queue_seq += 1;
        self.queue_fetched_at = Some(Instant::now());
        self.request_contains(songs);
        true
    }

    /// Takes over the order the queue shows after an edit. Returns whether a
    /// mix plays, so the players' own queues are left alone.
    pub(super) fn mix_adopt_queue(&mut self) -> bool {
        let Some(mix) = &mut self.mix else {
            return false;
        };
        if let Loadable::Loaded(queue) = &self.queue
            && queue.currently_playing.as_ref().map(PlayableItem::uri) == Some(mix.uri())
        {
            let end = mix.rows.len() - mix.hidden;
            mix.rows
                .splice(mix.at + 1..end, queue.queue.iter().cloned());
            mix.stale = true;
        }
        true
    }

    /// Orders the songs still to play. Returns whether a mix plays.
    pub(super) fn mix_set_shuffle(&mut self, shuffle: bool) -> bool {
        let queued = self.manual_queue.len();
        let Some(mix) = &mut self.mix else {
            return false;
        };
        mix.shuffle = shuffle;
        mix.stale = true;
        let next = (mix.at + 1 + queued).min(mix.rows.len());
        if shuffle {
            mix.rows[next..].shuffle(&mut rand::rng());
        } else {
            let current = mix.uri().to_owned();
            let manual: Vec<PlayableItem> = mix.rows[mix.at + 1..next].to_vec();
            let mut known: HashMap<String, PlayableItem> = mix
                .rows
                .iter()
                .map(|row| (row.uri().to_owned(), row.clone()))
                .collect();
            let here = mix.original.iter().position(|uri| *uri == current);
            let mut rows: Vec<PlayableItem> = Vec::with_capacity(mix.rows.len());
            // A song added by hand has no place in the list: what the list
            // holds still follows it.
            if here.is_none()
                && let Some(row) = known.get(&current)
            {
                rows.push(row.clone());
            }
            for uri in &mix.original {
                if let Some(row) = known.remove(uri) {
                    rows.push(row);
                }
            }
            mix.at = rows
                .iter()
                .position(|row| row.uri() == current)
                .unwrap_or(0);
            mix.from = mix.at;
            mix.until = mix.at + 1;
            rows.splice(mix.at + 1..mix.at + 1, manual);
            mix.rows = rows;
        }
        self.mix_show_queue();
        true
    }

    /// Draws another order for the songs still to play, those in `passed`
    /// last. Returns whether a mix plays.
    pub(super) fn mix_reshuffle(&mut self, passed: &HashMap<String, u32>) -> bool {
        let Some(mix) = &self.mix else {
            return false;
        };
        // A mix made for a queued file only knows the songs that were coming.
        let listed: Vec<PlayableItem> = if mix.continues {
            self.mix_rows(&mix.context, 0)
                .into_iter()
                .map(|(_, row)| row)
                .collect()
        } else {
            Vec::new()
        };
        let queued = self.manual_queue.len();
        let Some(mix) = &mut self.mix else {
            return false;
        };
        let next = (mix.at + 1 + queued).min(mix.rows.len());
        if !listed.is_empty() {
            mix.original = listed.iter().map(|row| row.uri().to_owned()).collect();
            let known: std::collections::HashSet<String> =
                mix.rows.iter().map(|row| row.uri().to_owned()).collect();
            let more = listed.into_iter().filter(|row| !known.contains(row.uri()));
            mix.rows.extend(more);
        }
        let coming = &mut mix.rows[next..];
        coming.shuffle(&mut rand::rng());
        coming.sort_by_key(|row| passed.get(row.uri()).copied().unwrap_or(0));
        // The context carries on from the last row, which it must know.
        if mix.continues
            && let Some(last) = coming.iter().rposition(|row| !is_file(row.uri()))
        {
            coming[last..].rotate_left(1);
        }
        mix.stale = true;
        self.mix_show_queue();
        true
    }

    /// Keeps the repeat mode here, as a player only knows its own run.
    /// Returns the mode that player gets, when a mix plays.
    pub(super) fn mix_set_repeat(&mut self, mode: RepeatMode) -> Option<RepeatMode> {
        let mix = self.mix.as_mut()?;
        mix.repeat = mode;
        Some(match mode {
            RepeatMode::Track => RepeatMode::Track,
            RepeatMode::Off | RepeatMode::Context => RepeatMode::Off,
        })
    }

    /// Follows the players: finds where in the order the new song is, or
    /// starts what should have come instead.
    pub(super) fn mix_song_changed(&mut self, uri: &str) {
        let Some(mix) = &mut self.mix else {
            return;
        };
        if mix.uri() == uri {
            if mix.starting.take().is_some() {
                log::info!("mix: playing {uri}");
            }
            mix.near_end = None;
            return;
        }
        // The song left behind may still be reported for a moment.
        if mix.starting.is_some() {
            return;
        }
        let ended = mix.near_end.is_some_and(|at| at.elapsed() < NEAR_END * 2);
        let follows = mix.rows.get(mix.at + 1).is_some_and(|row| row.uri() == uri);
        if follows && !mix.stale {
            mix.at += 1;
        } else if ended && mix.run_ends_here() {
            self.mix_advance();
            return;
        } else if let Some(back) = (mix.from..mix.at)
            .rev()
            .find(|index| mix.rows[*index].uri() == uri)
        {
            mix.at = back;
        } else if let Some(ahead) =
            (mix.at + 1..mix.until.min(mix.rows.len())).find(|index| mix.rows[*index].uri() == uri)
        {
            // Another order than the one asked for: keep the songs between.
            let row = mix.rows.remove(ahead);
            mix.at += 1;
            mix.rows.insert(mix.at, row);
        } else {
            log::info!("mix: {uri} was started elsewhere; leaving the rest to its player");
            self.mix = None;
            return;
        }
        mix.near_end = None;
        self.mix_show_queue();
    }

    /// Whether the built-in player stopping says its run is over.
    pub(super) fn mix_run_stopped(&self, before: &LocalState, after: &LocalState) -> bool {
        self.mix.as_ref().is_some_and(|mix| {
            let near_end = before.track.as_ref().is_some_and(|track| {
                track.duration_ms > 0 && before.position_now() + 3_000 >= track.duration_ms
            });
            is_file(mix.uri())
                && mix.has_next()
                && after.connected
                && after.playback == Playback::Stopped
                && before.playback != Playback::Stopped
                && (after.error.is_some() || (mix.starting.is_none() && near_end))
        })
    }

    pub(super) fn mix_run_over(&mut self) {
        if let Some(mix) = &mut self.mix {
            mix.starting = None;
        }
        self.mix_advance();
    }

    /// How long until the next run has to be asked for.
    pub(super) fn mix_wait(&self) -> Option<Duration> {
        let mix = self.mix.as_ref()?;
        if mix.starting.is_some()
            || mix.repeat == RepeatMode::Track
            || !mix.run_ends_here()
            || !mix.has_next()
            || matches!(self.sleep_timer, Some(SleepTimer::Track { .. }))
        {
            return None;
        }
        let now = self.now_playing_live()?;
        if !now.playing || now.loading || now.duration_ms == 0 || now.uri != mix.uri() {
            return None;
        }
        let lead = if now.local {
            BUILT_IN_LEAD
        } else {
            SOLOIST_LEAD
        };
        let left =
            Duration::from_millis(u64::from(now.duration_ms.saturating_sub(now.position_ms)));
        Some(left.saturating_sub(lead))
    }

    pub(super) fn mix_tick(&mut self) {
        let Some(mix) = &self.mix else {
            self.mix_join();
            return;
        };
        if let Some(asked) = mix.starting {
            let playing = self
                .now_playing_live()
                .is_some_and(|now| now.uri == mix.uri());
            if playing {
                let uri = mix.uri().to_owned();
                self.mix_song_changed(&uri);
            } else if asked.elapsed() > START_WAIT {
                log::warn!("mix: {} did not start", mix.uri());
                self.mix = None;
            }
            return;
        }
        if !matches!(self.target(), Target::Local) && !self.targets_own_soloist() {
            log::info!("mix: playback moved to another device");
            self.mix = None;
            return;
        }
        self.mix_grow();
        self.mix_keep_options();
        if let Some(wait) = self.mix_wait() {
            if wait < NEAR_END
                && let Some(mix) = &mut self.mix
            {
                mix.near_end = Some(Instant::now());
            }
            if wait.is_zero() {
                self.mix_advance();
            }
        }
    }

    /// Soloist keeps the shuffle and repeat of what it played before. Its run
    /// is already in order and ends where the other player takes over.
    fn mix_keep_options(&mut self) {
        let Some(mix) = &self.mix else {
            return;
        };
        let Some(remote) = self
            .remote_fresh()
            .filter(|_| self.targets_own_soloist() && !is_file(mix.uri()))
        else {
            return;
        };
        if mix
            .options_sent
            .is_some_and(|sent| sent.elapsed() < OPTIONS_RETRY)
        {
            return;
        }
        let wanted = if mix.repeat == RepeatMode::Track {
            RepeatMode::Track
        } else {
            RepeatMode::Off
        };
        let unshuffle = remote.state.shuffle_state;
        let repeat = remote.state.repeat_state != wanted.api_name();
        if !unshuffle && !repeat {
            return;
        }
        let device_id = self.soloist_device_id.clone();
        let option = |action, repeat: &str| ApiRequest::Remote {
            action,
            device_id: device_id.clone(),
            play: None,
            position_ms: 0,
            percent: 0,
            flag: false,
            repeat: repeat.to_owned(),
        };
        if unshuffle {
            self.backend.api(option(RemoteAction::Shuffle, ""));
        }
        if repeat {
            self.backend
                .api(option(RemoteAction::Repeat, wanted.api_name()));
        }
        if let Some(mix) = &mut self.mix {
            mix.options_sent = Some(Instant::now());
        }
    }

    /// Lets the rows a long playlist loads later join, and asks for them.
    fn mix_grow(&mut self) {
        let Some((context, read)) = self
            .mix
            .as_ref()
            .filter(|mix| mix.grows)
            .map(|mix| (mix.context.clone(), mix.read))
        else {
            return;
        };
        let loaded = self.mix_read(&context);
        if loaded > read {
            let fresh = self.mix_rows(&context, read);
            let queued = self.manual_queue.len();
            if let Some(mix) = &mut self.mix {
                mix.read = loaded;
                let known: HashSet<String> = mix.original.iter().cloned().collect();
                for (_, row) in fresh {
                    if known.contains(row.uri()) {
                        continue;
                    }
                    mix.original.push(row.uri().to_owned());
                    let first = (mix.at + 1 + queued).min(mix.rows.len());
                    let place = if mix.shuffle {
                        rand::random_range(first..=mix.rows.len())
                    } else {
                        mix.rows.len()
                    };
                    mix.stale |= place <= mix.until;
                    mix.rows.insert(place, row);
                }
            }
            self.mix_show_queue();
        }
        self.mix_load_rest(&context);
    }

    fn mix_load_rest(&mut self, context: &str) {
        let Some(id) = context.strip_prefix("spotify:playlist:") else {
            return;
        };
        let more = self
            .playlist_pages
            .get(id)
            .is_some_and(|page| page.items.can_load_more() && page.items.error.is_none());
        if more && self.partly_loaded_len(context).is_some() {
            self.load_more(Page::Playlist(id.to_owned()));
        }
    }

    /// Turns a playlist Soloist already plays into a mix, once its rows are
    /// known to hold local files: it may have started before they loaded.
    fn mix_join(&mut self) {
        if self
            .local_files
            .as_ref()
            .is_none_or(|(_, files)| files.is_empty())
            || !self.own_soloist_plays()
            || !self.mix_possible()
            || self.queued_play.is_some()
        {
            return;
        }
        let Some(context) = self
            .playing_context_uri()
            .filter(|uri| uri.starts_with("spotify:playlist:"))
        else {
            return;
        };
        let Some(current) = self.now_playing_live().map(|now| now.uri) else {
            return;
        };
        let key = (context.clone(), current.clone(), self.mix_read(&context));
        if self.mix_checked.as_ref() == Some(&key) {
            return;
        }
        let asked_before = self
            .mix_checked
            .as_ref()
            .is_some_and(|(checked, _, _)| *checked == context);
        self.mix_checked = Some(key);
        let id = context.trim_start_matches("spotify:playlist:").to_owned();
        if !self.playlist_pages.contains_key(&id) {
            if !asked_before {
                self.ensure_loaded(Page::Playlist(id));
            }
            return;
        }
        let rows = self.mix_rows(&context, 0);
        let files = rows.iter().filter(|(_, row)| is_file(row.uri())).count();
        let start = rows.iter().position(|(_, row)| row.uri() == current);
        let (Some(start), true) = (start, files > 0) else {
            self.mix_load_rest(&context);
            return;
        };
        let shuffle = self.shuffle_wanted;
        let repeat = self
            .now_playing()
            .map_or(self.repeat_wanted, |now| now.repeat);
        let read = self.mix_read(&context);
        let mut mix = Mix::new(
            context,
            true,
            read,
            rows.into_iter().map(|(_, row)| row).collect(),
            start,
            shuffle,
            repeat,
        );
        // Soloist holds its own order: the next song comes from this one.
        mix.stale = true;
        mix.starting = None;
        log::info!("mixing {files} local files into the playing playlist");
        self.mix = Some(mix);
        self.mix_take_queued_songs();
        self.mix_show_queue();
    }
}

/// The current song's row in a new mix: shuffled, it comes first.
fn start_of(shuffle: bool, start: usize) -> usize {
    if shuffle { 0 } else { start }
}

impl Mix {
    fn new(
        context: String,
        grows: bool,
        read: usize,
        mut rows: Vec<PlayableItem>,
        start: usize,
        shuffle: bool,
        repeat: RepeatMode,
    ) -> Self {
        let original = rows.iter().map(|row| row.uri().to_owned()).collect();
        if shuffle {
            rows.swap(0, start);
            rows[1..].shuffle(&mut rand::rng());
        }
        let at = start_of(shuffle, start);
        Self {
            context,
            grows,
            read,
            original,
            until: at + 1,
            rows,
            at,
            from: at,
            stale: false,
            hidden: 0,
            continues: false,
            shuffle,
            repeat,
            starting: None,
            near_end: None,
            options_sent: None,
        }
    }
}
