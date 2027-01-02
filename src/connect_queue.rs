//! Edits the queue of another Connect device, Soloist included.
//!
//! The Web API and Soloist's own API can only add to a queue. Spotify's apps
//! change one by sending the playing device its whole list back, edited, as a
//! `set_queue` command. The list comes from the state Spotify pushes to every
//! device of the account, so its rows keep the ids the device gave them.

use std::{collections::HashMap, time::Duration};

use librespot_core::Session;
use librespot_protocol::{connect::Cluster, player::ProvidedTrack};
use serde_json::{Value, json};
use tokio::sync::watch;

const TIMEOUT: Duration = Duration::from_secs(10);
/// How long to wait for the device to publish the edited list. A second edit
/// starts from that list, so sending it sooner could undo the first one.
const CONFIRM: Duration = Duration::from_secs(3);

/// A change to the upcoming rows. Indexes count the rows as shown.
#[derive(Clone, Debug, PartialEq)]
pub enum QueueEdit {
    Remove {
        rows: Vec<(usize, String)>,
    },
    /// Puts the row at `from` before the one at `to`. `queued` makes it one
    /// of the songs queued by hand, which play before the context's.
    Move {
        from: usize,
        uri: String,
        to: usize,
        queued: bool,
    },
    /// Draws another order for the context's songs. The ones passed over go
    /// last, each with the last time it was.
    Reshuffle {
        passed: HashMap<String, u32>,
    },
}

/// The upcoming rows as an edit left them, down to the last one it touched,
/// and the song that played: an answer from before the edit differs.
pub struct PendingEdit {
    pub at: std::time::Instant,
    pub current: Option<String>,
    pub rows: Vec<String>,
}

fn hidden(track: &ProvidedTrack) -> bool {
    track.uri.is_empty()
        || track.uri == "spotify:delimiter"
        || track
            .metadata
            .get("hidden")
            .is_some_and(|value| value == "true")
}

/// The place in `tracks` of each row on show.
fn shown(tracks: &[ProvidedTrack]) -> Vec<usize> {
    (0..tracks.len())
        .filter(|at| !hidden(&tracks[*at]))
        .collect()
}

/// The row holding `uri` at `row`, or the nearest: a song may have started
/// since the rows were drawn.
fn find(tracks: &[ProvidedTrack], shown: &[usize], row: usize, uri: &str) -> Option<usize> {
    (0..shown.len())
        .filter(|at| tracks[shown[*at]].uri == uri)
        .min_by_key(|at| at.abs_diff(row))
}

/// `tracks` after `edit`, or nothing when its songs are not there.
fn edited(tracks: &[ProvidedTrack], edit: &QueueEdit) -> Option<Vec<ProvidedTrack>> {
    let mut tracks = tracks.to_vec();
    match edit {
        QueueEdit::Remove { rows } => {
            let before = tracks.len();
            let mut rows = rows.clone();
            rows.sort_unstable_by_key(|(row, _)| std::cmp::Reverse(*row));
            for (row, uri) in rows {
                let shown = shown(&tracks);
                if let Some(at) = find(&tracks, &shown, row, &uri) {
                    tracks.remove(shown[at]);
                }
            }
            (tracks.len() < before).then_some(tracks)
        }
        QueueEdit::Move {
            from,
            uri,
            to,
            queued,
        } => {
            let shown = shown(&tracks);
            let found = find(&tracks, &shown, *from, uri)?;
            let to = (to + found).saturating_sub(*from).min(shown.len());
            let source = shown[found];
            let target = match shown.get(to) {
                Some(at) => *at,
                None => shown.last()? + 1,
            };
            let next_id = tracks
                .iter()
                .filter_map(|track| track.uid.strip_prefix('q')?.parse::<u64>().ok())
                .max()
                .map_or(0, |id| id + 1);
            let mut track = tracks.remove(source);
            if *queued && track.provider != "queue" {
                track.provider = "queue".into();
                track.uid = format!("q{next_id}");
                track.metadata.insert("is_queued".into(), "true".into());
            }
            tracks.insert(if target > source { target - 1 } else { target }, track);
            Some(tracks)
        }
        QueueEdit::Reshuffle { passed } => {
            let own = |track: &ProvidedTrack| track.provider == "context" && !hidden(track);
            if let Some(from) = tracks.iter().position(own) {
                // Past a delimiter the list goes round again.
                let len = tracks[from..].iter().take_while(|track| own(track)).count();
                tracks[from..from + len]
                    .sort_by_key(|track| passed.get(&track.uri).copied().unwrap_or(0));
            }
            Some(tracks)
        }
    }
}

fn track_json(track: &ProvidedTrack) -> Value {
    json!({
           "uri": track.uri,
           "uid": track.uid,
           "provider": track.provider,
           "metadata": track.metadata,
    "removed": track.removed,
           "blocked": track.blocked,
       })
}

fn command(cluster: &Cluster, next: &[ProvidedTrack], id: &str) -> Value {
    let state = &cluster.player_state;
    json!({
        "command": {
            "endpoint": "set_queue",
            "next_tracks": next.iter().map(track_json).collect::<Vec<_>>(),
     "prev_tracks": state.prev_tracks.iter().map(track_json).collect::<Vec<_>>(),
     "queue_revision": state.queue_revision,
     "logging_params": { "command_id": id },
        }
    })
}

fn shuffle_command(on: bool, id: &str) -> Value {
    json!({
        "command": {
     "endpoint": "set_shuffling_context",
     "value": on,
     "logging_params": { "command_id": id },
        }
    })
}

fn command_id() -> String {
    format!("{:032x}", rand::random::<u128>())
}

/// Sends one command to the device that plays.
async fn post(
    session: &Session,
    own_device: &str,
    device: &str,
    body: &Value,
) -> Result<(), String> {
    let body = body.to_string();
    let mut headers = reqwest::header::HeaderMap::new();
    headers.insert(
        reqwest::header::CONTENT_TYPE,
        reqwest::header::HeaderValue::from_static("application/json"),
    );
    let endpoint = format!("/connect-state/v1/player/command/from/{own_device}/to/{device}");
    let spclient = session.spclient();
    let request = spclient.request(
        &reqwest::Method::POST,
        &endpoint,
        Some(headers),
        Some(body.as_bytes()),
    );
    tokio::time::timeout(TIMEOUT, request)
        .await
        .map_err(|_| "Spotify took too long to answer".to_string())?
        .map_err(|error| error.to_string())?;
    Ok(())
}

/// Turns shuffle off and on again, as a device only draws a new order when
/// shuffle comes on, and waits for it to publish that order.
async fn shuffle_again(
    session: &Session,
    own_device: &str,
    device: &str,
    clusters: &watch::Sender<Option<Cluster>>,
) -> Result<(), String> {
    for on in [false, true] {
        let mut updates = clusters.subscribe();
        updates.mark_unchanged();
        let before = clusters
            .borrow()
            .as_ref()
            .map(|cluster| cluster.player_state.next_tracks.clone())
            .unwrap_or_default();
        let body = shuffle_command(on, &command_id());
        if let Err(error) = post(session, own_device, device, &body).await {
            if !on {
                return Err(error);
            }
            // Shuffle must not stay off.
            log::warn!("connect queue: turning shuffle on again: {error}");
            post(session, own_device, device, &body).await?;
        }
        let seen = tokio::time::timeout(
            CONFIRM,
            updates.wait_for(|now| {
                now.as_ref().is_some_and(|now| {
                    now.player_state.options.shuffling_context == on
                        && !same_songs(&now.player_state.next_tracks, &before)
                })
            }),
        )
        .await
        .is_ok_and(|seen| seen.is_ok());
        log::info!("connect queue: shuffle {on}, new order seen: {seen}");
    }
    Ok(())
}

fn same_songs(one: &[ProvidedTrack], other: &[ProvidedTrack]) -> bool {
    let songs = |tracks: &[ProvidedTrack]| -> Vec<String> {
        // The end of the list fills up again on its own.
        shown(tracks)
            .into_iter()
            .take(20)
            .map(|at| tracks[at].uri.clone())
            .collect()
    };
    let (one, other) = (songs(one), songs(other));
    let len = one.len().min(other.len());
    one[..len] == other[..len]
}

/// Sends the playing device its list with `edit` made, and waits for it to
/// publish the result. `clusters` holds the last state Spotify pushed.
pub async fn send(
    session: &Session,
    own_device: &str,
    clusters: &watch::Sender<Option<Cluster>>,
    edit: &QueueEdit,
) -> Result<(), String> {
    let cluster = clusters
        .borrow()
        .clone()
        .ok_or("Spotify has not shared this device's queue yet")?;
    let device = cluster.active_device_id.clone();
    if device.is_empty() || device == own_device {
        return Err("no other device is playing".into());
    }
    if matches!(edit, QueueEdit::Reshuffle { .. }) {
        shuffle_again(session, own_device, &device, clusters).await?;
        // The order is new already: this only puts the songs passed over last.
        if let Err(error) = send_list(session, own_device, &device, clusters, edit).await {
            log::warn!("connect queue: songs passed over stay in place: {error}");
        }
        return Ok(());
    }
    send_list(session, own_device, &device, clusters, edit).await
}

async fn send_list(
    session: &Session,
    own_device: &str,
    device: &str,
    clusters: &watch::Sender<Option<Cluster>>,
    edit: &QueueEdit,
) -> Result<(), String> {
    let cluster = clusters
        .borrow()
        .clone()
        .filter(|cluster| cluster.active_device_id == device)
        .ok_or("another device started playing")?;
    let next = edited(&cluster.player_state.next_tracks, edit)
        .ok_or("the song is no longer in the queue")?;
    let body = command(&cluster, &next, &command_id());
    let mut updates = clusters.subscribe();
    updates.mark_unchanged();
    post(session, own_device, device, &body).await?;
    let confirmed = tokio::time::timeout(
        CONFIRM,
        updates.wait_for(|now| {
            now.as_ref()
                .is_some_and(|now| same_songs(&now.player_state.next_tracks, &next))
        }),
    )
    .await
    .is_ok_and(|seen| seen.is_ok());
    log::info!(
        "connect queue: sent {} rows, confirmed: {confirmed}",
        next.len()
    );
    if confirmed {
        Ok(())
    } else {
        Err("the device did not apply the change".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(uri: &str, provider: &str) -> ProvidedTrack {
        ProvidedTrack {
            uri: uri.into(),
            uid: format!("{provider}-{uri}"),
            provider: provider.into(),
            ..Default::default()
        }
    }

    fn list() -> Vec<ProvidedTrack> {
        let mut queued = track("a", "queue");
        queued.uid = "q4".into();
        vec![
            queued,
            track("b", "context"),
            track("spotify:delimiter", "context"),
            track("c", "context"),
            track("d", "context"),
        ]
    }

    fn uris(tracks: &[ProvidedTrack]) -> Vec<&str> {
        tracks.iter().map(|track| track.uri.as_str()).collect()
    }

    fn moved(from: usize, uri: &str, to: usize, queued: bool) -> Vec<ProvidedTrack> {
        let edit = QueueEdit::Move {
            from,
            uri: uri.into(),
            to,
            queued,
        };
        edited(&list(), &edit).expect("a move")
    }

    #[test]
    fn removing_rows_skips_hidden_ones() {
        let edit = QueueEdit::Remove {
            rows: vec![(0, "a".into()), (2, "c".into())],
        };
        let after = edited(&list(), &edit).unwrap();
        assert_eq!(uris(&after), ["b", "spotify:delimiter", "d"]);
    }

    #[test]
    fn songs_passed_over_go_behind_the_new_ones() {
        let mut list = vec![track("mine", "queue")];
        list.extend(["old", "new1", "older", "new2"].map(|uri| track(uri, "context")));
        list.push(track("spotify:delimiter", "context"));
        list.push(track("new3", "context"));
        let edit = QueueEdit::Reshuffle {
            passed: HashMap::from([("old".into(), 2), ("older".into(), 1), ("mine".into(), 1)]),
        };
        let after = edited(&list, &edit).unwrap();
        assert_eq!(
            uris(&after),
            [
                "mine",
                "new1",
                "new2",
                "older",
                "old",
                "spotify:delimiter",
                "new3"
            ]
        );
    }

    #[test]
    fn the_shuffle_command_is_one_a_device_understands() {
        use librespot_core::dealer::protocol::Command;
        let body = shuffle_command(true, "id");
        let read: Command = serde_json::from_value(body["command"].clone()).unwrap();
        assert!(matches!(read, Command::SetShufflingContext(read) if read.value));
    }

    #[test]
    fn a_song_that_left_changes_nothing() {
        let edit = QueueEdit::Remove {
            rows: vec![(0, "gone".into())],
        };
        assert!(edited(&list(), &edit).is_none());
    }

    #[test]
    fn rows_move_both_ways_and_to_the_end() {
        assert_eq!(
            uris(&moved(3, "d", 1, false)),
            ["a", "d", "b", "spotify:delimiter", "c"]
        );
        assert_eq!(
            uris(&moved(1, "b", 3, false)),
            ["a", "spotify:delimiter", "c", "b", "d"]
        );
        assert_eq!(
            uris(&moved(1, "b", 4, false)),
            ["a", "spotify:delimiter", "c", "d", "b"]
        );
    }

    #[test]
    fn a_row_found_one_place_up_lands_one_place_up() {
        // Drawn before the song above it started: d was row 4, c row 3.
        assert_eq!(
            uris(&moved(4, "d", 3, false)),
            ["a", "b", "spotify:delimiter", "d", "c"]
        );
    }

    #[test]
    fn a_context_song_moved_up_joins_the_queued_ones() {
        let after = moved(2, "c", 0, true);
        assert_eq!(uris(&after), ["c", "a", "b", "spotify:delimiter", "d"]);
        assert_eq!(
            (after[0].provider.as_str(), after[0].uid.as_str()),
            ("queue", "q5")
        );
        assert_eq!(after[0].metadata["is_queued"], "true");
    }

    /// librespot reads the command Spotify's apps send; it must read ours.
    #[test]
    fn the_command_is_one_a_device_understands() {
        use librespot_core::dealer::protocol::Command;
        let mut cluster = Cluster::new();
        let state = cluster.player_state.mut_or_insert_default();
        state.queue_revision = "7".into();
        state.prev_tracks = vec![track("before", "context")];
        let body = command(&cluster, &list(), "id");
        let read: Command = serde_json::from_value(body["command"].clone()).unwrap();
        let Command::SetQueue(read) = read else {
            panic!("not set_queue")
        };
        assert_eq!(uris(&read.next_tracks), uris(&list()));
        assert_eq!(read.next_tracks[0].uid, "q4");
        assert_eq!(read.prev_tracks[0].uri, "before");
        assert_eq!(read.queue_revision, "7");
    }
}
