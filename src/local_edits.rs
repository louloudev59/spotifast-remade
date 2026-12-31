//! Titles, artists and covers the listener gave their local files.
//!
//! A playlist knows a local file only by the artist, album, title and length
//! in its tags, so rewriting those would take the file out of every playlist
//! that lists it, here and in Spotify's own apps. What is typed here is kept
//! beside the settings instead, and only shown over the file's own tags.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::api::models::{ArtistRef, PlayableItem};

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
pub struct Edit {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artist: Option<String>,
    /// The name of the picture's file in the folder of edits.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cover: Option<String>,
}

impl Edit {
    fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    pub fn artists(&self) -> Option<Vec<ArtistRef>> {
        let name = self.artist.clone()?;
        Some(vec![ArtistRef {
            name,
            ..ArtistRef::default()
        }])
    }

    /// Shows the edit in a row of a list.
    pub fn dress(&self, item: &mut PlayableItem) {
        let PlayableItem::Track(track) = item else {
            return;
        };
        if let Some(title) = &self.title {
            track.name.clone_from(title);
        }
        if let Some(artists) = self.artists() {
            track.artists = artists;
        }
    }
}

/// Every edit, by the path of the file it is about.
#[derive(Default)]
pub struct LocalEdits {
    folder: PathBuf,
    edits: BTreeMap<String, Edit>,
}

impl LocalEdits {
    pub fn load(folder: PathBuf) -> Self {
        let file = folder.join("edits.json");
        let edits = match std::fs::read(&file) {
            Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_else(|error| {
                log::warn!("couldn't read {}: {error}", file.display());
                // Kept aside, so the next save does not erase it.
                let _ = std::fs::rename(&file, folder.join("edits.unreadable.json"));
                BTreeMap::new()
            }),
            Err(_) => BTreeMap::new(),
        };
        Self { folder, edits }
    }

    pub fn get(&self, file: &Path) -> Option<&Edit> {
        if self.edits.is_empty() {
            return None;
        }
        self.edits.get(file.to_string_lossy().as_ref())
    }

    pub fn cover(&self, file: &Path) -> Option<PathBuf> {
        Some(self.folder.join(self.get(file)?.cover.as_ref()?))
    }

    /// Keeps `edit` for `file`, with `cover`, a JPEG, as its new picture.
    pub fn set(
        &mut self,
        file: &Path,
        mut edit: Edit,
        cover: Option<&[u8]>,
    ) -> std::io::Result<()> {
        std::fs::create_dir_all(&self.folder)?;
        if let Some(jpeg) = cover {
            // Named by its content: another picture is another address, so no
            // cache shows the old one.
            let name = format!("{:x}.jpg", Sha256::digest(jpeg));
            std::fs::write(self.folder.join(&name), jpeg)?;
            edit.cover = Some(name);
        }
        let key = file.to_string_lossy().into_owned();
        let old = if edit.is_empty() {
            self.edits.remove(&key)
        } else {
            self.edits.insert(key, edit)
        };
        let file = self.folder.join("edits.json");
        let draft = self.folder.join("edits.json.new");
        std::fs::write(&draft, serde_json::to_vec_pretty(&self.edits)?)?;
        std::fs::rename(&draft, &file)?;
        if let Some(cover) = old.and_then(|old| old.cover)
            && !self
                .edits
                .values()
                .any(|edit| edit.cover.as_ref() == Some(&cover))
        {
            let _ = std::fs::remove_file(self.folder.join(cover));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An edit outlives a restart, gives way to a newer one with its
    /// picture, and leaves nothing behind once undone.
    #[test]
    fn edits_are_kept_and_undone() {
        let folder =
            std::env::temp_dir().join(format!("spotifast-local-edits-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        let song = Path::new("/music/song.mp3");
        let mut edits = LocalEdits::load(folder.clone());
        let edit = Edit {
            title: Some("Title".into()),
            artist: Some("Artist".into()),
            cover: None,
        };
        edits.set(song, edit, Some(b"one")).unwrap();
        let mut edits = LocalEdits::load(folder.clone());
        let first = edits.cover(song).unwrap();
        assert_eq!(std::fs::read(&first).unwrap(), b"one");
        assert_eq!(
            crate::local_tags::picture(&first).as_deref(),
            Some(&b"one"[..])
        );
        let kept = edits.get(song).unwrap().clone();
        edits.set(song, kept, Some(b"two")).unwrap();
        assert!(!first.exists());
        assert_eq!(edits.get(song).unwrap().title.as_deref(), Some("Title"));
        let second = edits.cover(song).unwrap();
        edits.set(song, Edit::default(), None).unwrap();
        assert!(edits.get(song).is_none());
        assert!(!second.exists());
        let _ = std::fs::remove_dir_all(folder);
    }
}
