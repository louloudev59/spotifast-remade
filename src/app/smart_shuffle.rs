//! Smart shuffle: songs the listener does not have yet, mixed into what plays.
//!
//! Spotify keeps its own Smart Shuffle for its clients, so this one builds on
//! the radio of the playing playlist, album or artist. While it is on, one
//! song in every few, three unless Settings says otherwise, comes from that
//! radio, never one the playlist or Liked Songs already holds. Songs queued by hand go first.

use super::*;

/// How long to wait for Spotify to say which found songs are liked. After
/// that the songs known here decide.
const LIKED_WAIT: Duration = Duration::from_secs(4);
/// How many other songs' radios to try when one holds nothing new.
const OTHER_RADIOS: u32 = 5;

/// A row of Next up while smart shuffle plans ahead.
pub enum NextUp {
    /// The queue's row at this index.
    Queued(usize),
    /// A new song that joins the queue when its turn comes.
    Planned(Box<PlayableItem>),
}

#[derive(Default)]
pub(super) struct SmartShuffle {
    pub(super) on: bool,
    /// What the radio is seeded by.
    seed: Option<String>,
    /// Songs of the radio not offered yet.
    ideas: Vec<Track>,
    /// Songs already offered since the app started.
    offered: std::collections::HashSet<String>,
    /// The suggestion waiting in the queue.
    pending: Option<String>,
    songs_since: u32,
    /// Identifies the request whose answer may fill `ideas`.
    generation: u64,
    /// Whether the last request failed, so a run of failures is told once.
    failed: bool,
    /// When to offer a song even if its liked state is still unknown.
    check_at: Option<Instant>,
    /// Other radios tried since the last song started.
    tries: u32,
}

impl SmartShuffle {
    pub(super) fn restored(on: bool) -> Self {
        Self {
            on,
            ..Self::default()
        }
    }

    #[cfg(test)]
    pub(super) fn expire_wait(&mut self) {
        assert!(self.check_at.is_some());
        self.check_at = Some(Instant::now());
    }

    #[cfg(test)]
    pub(super) fn generation(&self) -> u64 {
        self.generation
    }
}

impl App {
    /// Whether new songs are being mixed into the shuffled ones.
    pub fn smart_shuffle_on(&self) -> bool {
        self.smart_shuffle.on && self.shuffle_wanted
    }

    /// How many of the context's songs play between two new ones.
    fn songs_between(&self) -> u32 {
        self.settings.smart_shuffle_every() - 1
    }

    /// Follows a new spacing from Settings: a new song may be due already.
    pub fn smart_shuffle_spacing_changed(&mut self) {
        self.offer_smart_song(true);
    }

    /// Off, shuffle, smart shuffle, and off again.
    pub(super) fn cycle_shuffle(&mut self) {
        let shuffle = self
            .now_playing()
            .map_or(self.shuffle_wanted, |now| now.shuffle);
        if !shuffle {
            self.set_shuffle(true);
        } else if self.smart_shuffle_on() {
            self.set_shuffle(false);
        } else {
            self.start_smart_shuffle();
        }
    }

    fn start_smart_shuffle(&mut self) {
        self.shuffle_wanted = true;
        self.smart_shuffle.on = true;
        // The playing song counts as the first since the last new one.
        self.smart_shuffle.songs_since = 1;
        self.smart_shuffle.tries = 0;

        self.session_dirty = true;
        self.toast(gettext(
            self.locale,
            "Smart shuffle is on. New songs will join the ones you play",
        ));
        if !self.resume_only()
            && let Some(now) = self.now_playing_live()
        {
            self.follow_smart_seed(&now.uri);
            self.offer_smart_song(true);
        }
    }

    /// Turns smart shuffle off and takes its waiting suggestion back out.
    pub(super) fn stop_smart_shuffle(&mut self) {
        if !self.smart_shuffle.on {
            return;
        }
        self.smart_shuffle.on = false;
        self.session_dirty = true;
        self.withdraw_smart_song();
    }

    /// Follows each song that starts: counts it, and offers the next new one.
    pub(super) fn smart_shuffle_song_started(&mut self, uri: &str) {
        if !self.smart_shuffle_on() {
            // Another device may have turned shuffle off.
            self.stop_smart_shuffle();
            return;
        }
        let smart = &mut self.smart_shuffle;
        smart.tries = 0;
        if smart.pending.as_deref() == Some(uri) {
            smart.pending = None;
            smart.songs_since = 0;
        } else {
            smart.songs_since = smart.songs_since.saturating_add(1);
        }
        // Removed by hand or cleared with the queue: wait for the next turn.
        if let Some(pending) = &smart.pending
            && !self.manual_queue.contains(pending)
        {
            smart.pending = None;
            smart.songs_since = 0;
        }
        self.follow_smart_seed(uri);
        self.offer_smart_song(true);
    }

    /// The radio to draw from: the context's own, or the song's when the
    /// context has none, as Liked Songs. A radio is all new songs already.
    fn smart_seed(&self, uri: &str) -> Option<String> {
        let context = self.playing_context_uri();
        if let Some(context) = &context {
            if util::station_seed(context).is_some() {
                return None;
            }
            if util::station_uri(context).is_some() {
                return Some(context.clone());
            }
        }
        let is_song = |seed: &String| util::uri_kind(seed) == Some("track");
        self.smart_shuffle
            .seed
            .clone()
            .filter(|seed| is_song(seed) && !self.smart_shuffle.ideas.is_empty())
            .or_else(|| Some(uri.to_string()).filter(is_song))
    }

    fn follow_smart_seed(&mut self, uri: &str) {
        let seed = self.smart_seed(uri);
        if seed != self.smart_shuffle.seed {
            let song =
                |seed: &Option<String>| seed.as_deref().and_then(util::uri_kind) == Some("track");
            // A suggestion made for another playlist does not follow into
            // this one. Between two songs of one list it still fits.
            if !(song(&seed) && song(&self.smart_shuffle.seed)) {
                self.withdraw_smart_song();
                // The count starts again with the new list's first song.
                self.smart_shuffle.songs_since = self.smart_shuffle.songs_since.min(1);
            }
            self.smart_shuffle.ideas.clear();
            self.smart_shuffle.seed = seed;
        }
        if !self.smart_shuffle.ideas.is_empty() {
            return;
        }
        match self.smart_shuffle.seed.clone() {
            Some(seed) => self.request_smart_songs(seed),
            // Forget any answer still on its way.
            None => {
                self.load_generation = self.load_generation.wrapping_add(1);
                self.smart_shuffle.generation = self.load_generation;
            }
        }
    }

    /// Asks for the songs of the radio of `radio`, without the playing
    /// playlist's own.
    fn request_smart_songs(&mut self, radio: String) {
        self.load_generation = self.load_generation.wrapping_add(1);
        self.smart_shuffle.generation = self.load_generation;
        log::info!("smart shuffle: asking for the radio of {radio}");
        let playlist = self
            .smart_shuffle
            .seed
            .as_deref()
            .and_then(|seed| seed.strip_prefix("spotify:playlist:"))
            .map(str::to_owned);
        self.backend.send(Command::SmartShuffle {
            seed: radio,
            playlist,
            generation: self.smart_shuffle.generation,
        });
    }

    /// Tries the radio of another upcoming song when the last one held only
    /// songs the listener has, as happens often from Liked Songs.
    fn try_another_radio(&mut self) {
        if self.smart_shuffle.tries >= OTHER_RADIOS {
            log::info!("smart shuffle: nothing new in {OTHER_RADIOS} radios, waiting for a song");
            return;
        }
        self.smart_shuffle.tries += 1;
        let songs: Vec<String> = self
            .queue
            .get()
            .into_iter()
            .flat_map(|queue| &queue.queue)
            .map(|item| item.uri().to_string())
            .filter(|uri| util::uri_kind(uri) == Some("track"))
            .collect();
        let radio = if songs.is_empty() {
            self.current_track_uri()
        } else {
            Some(songs[rand::random_range(0..songs.len())].clone())
        };
        if let Some(radio) = radio {
            self.request_smart_songs(radio);
        }
    }

    /// Offers a song once the wait for its liked state is over.
    pub(super) fn smart_shuffle_tick(&mut self, ctx: &egui::Context) {
        let Some(due) = self.smart_shuffle.check_at else {
            return;
        };
        let now = Instant::now();
        if now >= due {
            self.smart_shuffle.check_at = None;
            self.offer_smart_song(true);
        } else {
            ctx.request_repaint_after((due - now).max(Duration::from_millis(50)));
        }
    }

    pub(super) fn receive_smart_songs(
        &mut self,
        generation: u64,
        result: Result<Vec<Track>, String>,
    ) {
        if generation != self.smart_shuffle.generation || !self.smart_shuffle_on() {
            return;
        }
        match result {
            Ok(songs) => {
                self.smart_shuffle.failed = false;
                self.smart_shuffle.check_at = Some(Instant::now() + LIKED_WAIT);
                log::info!("smart shuffle: {} songs found", songs.len());
                let uris: Vec<String> = songs.iter().map(|song| song.uri.clone()).collect();
                self.smart_shuffle.ideas = songs;
                // Which of them are liked decides what may be offered.
                self.request_contains(uris);
                self.offer_smart_song(false);
            }
            Err(error) => {
                log::warn!("smart shuffle found no songs: {error}");
                if !std::mem::replace(&mut self.smart_shuffle.failed, true) {
                    self.toast(gettext(
                        self.locale,
                        "Couldn't find new songs. Trying again with the next song",
                    ));
                }
            }
        }
    }

    /// Queues the next new song when its turn has come. Songs not yet known
    /// to be liked or not are only taken with `unchecked`.
    pub(super) fn offer_smart_song(&mut self, unchecked: bool) {
        if !self.smart_shuffle_on()
            || self.smart_shuffle.ideas.is_empty()
            || self.resume_only()
            || self.now_playing_live().is_none()
        {
            return;
        }
        let ideas = std::mem::take(&mut self.smart_shuffle.ideas);
        let mut ideas: Vec<Track> = ideas
            .into_iter()
            .filter(|song| self.is_new_song(song))
            .collect();
        if ideas.is_empty() {
            self.try_another_radio();
            return;
        }
        // The queue already shows the songs planned; only the turn is missing.
        if self.smart_shuffle.pending.is_some()
            || self.smart_shuffle.songs_since < self.songs_between()
            || !self.manual_queue.is_empty()
        {
            self.smart_shuffle.ideas = ideas;
            return;
        }
        let next = ideas
            .iter()
            .position(|song| self.is_saved(&song.uri).is_some())
            .or_else(|| unchecked.then_some(0));
        let song = next.map(|index| ideas.remove(index));
        self.smart_shuffle.ideas = ideas;
        let Some(song) = song else {
            return;
        };
        if let Some(id) = &song.id {
            self.track_cache
                .entry(id.clone())
                .or_insert_with(|| song.clone());
        }
        self.smart_shuffle.offered.insert(song.uri.clone());
        self.smart_shuffle.pending = Some(song.uri.clone());

        log::info!("smart shuffle: queueing {}", song.uri);
        self.queue_one(song.uri, song.name, false);
    }

    /// Whether the queued song at `uri` was put there by smart shuffle.
    pub fn is_smart_song(&self, uri: &str) -> bool {
        self.smart_shuffle.pending.as_deref() == Some(uri)
    }

    /// The rows of Next up in the order they will play: the context's own,
    /// from `queued` to `total`, with the new songs planned between them.
    pub fn next_up_rows(&self, queued: usize, total: usize) -> Vec<NextUp> {
        let mut own = (queued..total).map(NextUp::Queued);
        let Some(queue) = self.queue.get().filter(|_| self.smart_shuffle_on()) else {
            return own.collect();
        };
        let smart = &self.smart_shuffle;
        let between = self.songs_between() as usize;
        // Known songs still to play before Next up, since the last new one.
        let before = match &smart.pending {
            Some(pending) => queue
                .queue
                .iter()
                .take(queued)
                .position(|item| item.uri() == pending)
                .map_or(queued, |at| queued - at - 1),
            None => smart.songs_since as usize + queued,
        };
        let mut gap = between.saturating_sub(before);
        let coming: std::collections::HashSet<&str> =
            queue.queue.iter().map(PlayableItem::uri).collect();
        // The same order `offer_smart_song` takes them in.
        let (known, unknown): (Vec<&Track>, Vec<&Track>) = smart
            .ideas
            .iter()
            .filter(|song| {
                self.is_saved(&song.uri) != Some(true) && !coming.contains(song.uri.as_str())
            })
            .partition(|song| self.is_saved(&song.uri).is_some());
        let unknown = unknown.into_iter().filter(|_| smart.check_at.is_none());
        let mut rows = Vec::with_capacity(total);
        for song in known.into_iter().chain(unknown) {
            let wanted = rows.len() + gap;
            rows.extend(own.by_ref().take(gap));
            if rows.len() < wanted {
                return rows;
            }
            rows.push(NextUp::Planned(Box::new(PlayableItem::Track(song.clone()))));
            gap = between;
        }
        rows.extend(own);
        rows
    }

    /// Whether a radio's song is one the listener does not already have here.
    fn is_new_song(&self, song: &Track) -> bool {
        if song.is_playable == Some(false)
            || !self.can_queue(&song.uri)
            || self.smart_shuffle.offered.contains(&song.uri)
            || self.is_saved(&song.uri) == Some(true)
            || self.current_track_uri().as_deref() == Some(song.uri.as_str())
        {
            return false;
        }
        let seed = self.smart_shuffle.seed.as_deref();
        if seed == Some(song.uri.as_str())
            || song
                .album
                .as_ref()
                .is_some_and(|album| seed == Some(album.uri.as_str()))
        {
            return false;
        }
        let same = |item: &PlayableItem| match item {
            // Another release of a song is not a new song.
            PlayableItem::Track(track) => {
                track.uri == song.uri
                    || (track.name.eq_ignore_ascii_case(&song.name)
                        && track.artists.first().map(|artist| &artist.name)
                            == song.artists.first().map(|artist| &artist.name))
            }
            PlayableItem::Episode(_) => false,
        };
        let upcoming = self
            .queue
            .get()
            .is_some_and(|queue| queue.queue.iter().any(same));
        let listed = seed
            .and_then(|seed| seed.strip_prefix("spotify:playlist:"))
            .and_then(|id| self.playlist_pages.get(id))
            .is_some_and(|page| {
                page.items
                    .items
                    .iter()
                    .filter_map(|row| row.item.as_ref().or(row.track.as_ref()))
                    .any(same)
            });
        let liked = self.library.liked.items.iter().any(|row| {
            row.track.uri == song.uri
                || (row.track.name.eq_ignore_ascii_case(&song.name)
                    && row.track.artists.first().map(|artist| &artist.name)
                        == song.artists.first().map(|artist| &artist.name))
        });
        !upcoming && !listed && !liked
    }

    /// Drops a planned song: it is not offered again until the app restarts.
    pub(super) fn dismiss_smart_song(&mut self, uri: &str) {
        let smart = &mut self.smart_shuffle;
        smart.ideas.retain(|song| song.uri != uri);
        smart.offered.insert(uri.to_string());
    }

    /// Plans other new songs than the ones on show.
    pub(super) fn replace_smart_songs(&mut self) {
        let total = self.queue.get().map_or(0, |queue| queue.queue.len());
        if !self.smart_shuffle_on() {
            return;
        }
        for row in self.next_up_rows(self.queued_rows_len(), total) {
            if let NextUp::Planned(item) = row {
                self.dismiss_smart_song(item.uri());
            }
        }
        self.withdraw_smart_song();
        if self.smart_shuffle.ideas.is_empty() {
            self.smart_shuffle.tries = 0;
            self.try_another_radio();
        }
    }

    /// Takes the waiting suggestion out of the queue, where it can be edited.
    fn withdraw_smart_song(&mut self) {
        let Some(uri) = self.smart_shuffle.pending.take() else {
            return;
        };
        self.smart_shuffle.songs_since = 1;
        let row = self.queue.get().and_then(|queue| {
            queue
                .queue
                .iter()
                .take(self.queued_rows_len())
                .position(|item| item.uri() == uri)
        });
        if let Some(row) = row {
            self.remove_from_queue(vec![(row, uri)]);
        }
    }
}
