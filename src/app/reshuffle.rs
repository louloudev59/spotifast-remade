//! Shuffle again: another order for the songs still to come.
//!
//! The player draws the new order from the whole playlist. The songs the
//! listener passed over are remembered while that playlist plays and go
//! behind the others, so the ones that come up next are new.

use super::*;

/// How long Next up waits for the new order before showing the old one.
const WAIT: Duration = Duration::from_secs(20);
/// The fewest new songs that must be left to drop the passed over ones.
const ENOUGH: usize = 5;

#[derive(Default)]
pub(super) struct Reshuffle {
    /// Where the songs passed over came from.
    context: Option<String>,
    /// Each song passed over, with the last time it was.
    passed: HashMap<String, u32>,
    times: u32,
    /// When the order shown was given up, until the new one is known.
    started: Option<Instant>,
    /// Whether another device is still being given its new order.
    sending: bool,
}

impl App {
    /// Whether the new order is not known yet.
    pub fn reshuffling(&self) -> bool {
        self.reshuffle
            .started
            .is_some_and(|started| started.elapsed() < WAIT)
    }

    /// Whether the songs coming up are shuffled and can be drawn again.
    pub fn can_reshuffle(&self) -> bool {
        !self.reshuffling()
            && !self.resume_only()
            && self.queue_editable()
            && self.now_playing().is_some_and(|now| now.shuffle)
            && self
                .queue
                .get()
                .is_some_and(|queue| queue.queue.len() > self.queued_rows_len() + 1)
    }

    /// Draws another order for what follows the songs queued by hand.
    pub(super) fn reshuffle_queue(&mut self) {
        if !self.can_reshuffle() {
            return;
        }
        let context = self.playing_context_uri();
        if self.reshuffle.context != context {
            self.reshuffle.context = context;
            self.reshuffle.passed.clear();
        }
        self.reshuffle.times += 1;
        let times = self.reshuffle.times;
        let queued = self.queued_rows_len();
        if let Loadable::Loaded(queue) = &self.queue {
            let coming = queue.queue[queued..].iter();
            self.reshuffle
                .passed
                .extend(coming.map(|item| (item.uri().to_owned(), times)));
        }
        self.replace_smart_songs();
        self.session_dirty = true;
        let passed = self.reshuffle.passed.clone();
        if self.mix_reshuffle(&passed) {
            return;
        }
        self.shuffle_set_at = Some(Instant::now());
        self.reshuffle.started = Some(Instant::now());
        // What is on its way describes the order given up.
        self.queue_seq += 1;
        self.queue_stale_retries = 0;
        self.queue_edit_pending = None;
        if self.queue_locally_reorderable() {
            self.note_shuffle_pending();
            self.backend.player(PlayerCommand::Shuffle(true));
            self.queue_recheck_at = Some(Instant::now() + QUEUE_RECHECK);
        } else {
            self.queue_shuffle_pending = None;
            self.reshuffle.sending = true;
            self.backend.edit_queue(QueueEdit::Reshuffle { passed });
        }
    }

    /// Whether a queue read now could show an order still being replaced.
    pub(super) fn reshuffle_unsettled(&self) -> bool {
        self.reshuffle.sending && self.reshuffling()
    }

    /// Another device answered: the next queue read shows its new order.
    pub(super) fn reshuffle_answered(&mut self) {
        // Shuffle was off for a moment, which a late read may still say.
        self.shuffle_set_at = Some(Instant::now());
        self.reshuffle.sending = false;
        self.queue_stale_retries = 0;
    }

    /// Gives up waiting, as something else plays now.
    pub(super) fn forget_reshuffle(&mut self) {
        self.reshuffle.started = None;
        self.reshuffle.sending = false;
    }

    /// Follows the first queue read since. The built-in player draws from
    /// every song, so the ones just passed over are taken out here.
    pub(super) fn finish_reshuffle(&mut self) {
        let waited = self.reshuffle.started.take().is_some();
        self.reshuffle.sending = false;
        if !waited || self.mix.is_some() || !self.queue_locally_reorderable() {
            return;
        }
        let queued = self.queued_rows_len();
        let Loadable::Loaded(queue) = &self.queue else {
            return;
        };
        let coming = queue.queue.len() - queued;
        let passed: Vec<(usize, String)> = queue
            .queue
            .iter()
            .enumerate()
            .skip(queued)
            .filter(|(_, item)| self.reshuffle.passed.contains_key(item.uri()))
            .map(|(index, item)| (index, item.uri().to_owned()))
            .collect();
        if !passed.is_empty() && coming - passed.len() >= ENOUGH {
            self.remove_from_queue(passed);
        }
    }
}
