use std::{
    fs::{self, DirBuilder},
    io::Write,
    path::{Path, PathBuf},
    sync::OnceLock,
};

use di::Di;
use track::{Album, Artist, Cover, Genre, Id, IdKey, MusicCollection, Song};

pub mod audio;
pub mod cache;
pub mod config;
pub mod di;
pub mod indexer;
pub mod kmeans;
pub mod listening;
pub mod lyrics;
pub mod mu_thread;
pub mod scope;
pub mod session;
pub mod source;
pub mod tags;
pub mod track;

pub struct Utils;

impl Utils {
    pub fn cache_dir() -> PathBuf {
        // A test never reaches the real one: an index run deletes the covers
        // it has no use for.
        let root = if cfg!(test) {
            std::env::temp_dir().join(format!("orchestre-test-{}", std::process::id()))
        } else {
            dirs::cache_dir().unwrap()
        };
        let cache_dir = root.join("orchestre");
        if !cache_dir.exists() {
            let _ = DirBuilder::new()
                .recursive(true)
                .create(cache_dir.as_path());
        }

        cache_dir
    }

    pub fn cache_path() -> PathBuf {
        Utils::cache_dir().join("_index")
    }

    pub fn covers_dir() -> PathBuf {
        let store = Utils::cache_dir().join("__COVERS_STORE");
        if !store.exists() {
            let _ = DirBuilder::new().recursive(true).create(store.as_path());
        }

        store
    }
}

#[derive(Debug, Clone)]
pub struct Orchestra {
    pub collection: MusicCollection,
    /// Built on first use from `collection`; never cached on disk.
    search_index: OnceLock<Di<IdKey>>,

    default_cover: Cover,
}

impl Orchestra {
    pub fn new() -> Self {
        Self {
            collection: MusicCollection::new(),
            search_index: OnceLock::new(),
            default_cover: Cover::new(
                Id::Unresolved,
                &lofty::picture::MimeType::Png,
                IMAGE_FRAME_39,
            ),
        }
    }

    pub fn load_from_cache(&mut self) -> bool {
        self.save_or_load_default_cover();
        let Ok(buf) = fs::read(Utils::cache_path()) else {
            return false;
        };
        match cache::decode(&buf) {
            Ok(collection) => {
                self.collection = collection;
                self.search_index = OnceLock::new();
                true
            }
            Err(e) => {
                log::warn!("library cache not usable, a re-index is needed: {e}");
                self.collection = MusicCollection::new();
                false
            }
        }
    }

    /// Writes the collection to the cache. The data goes to a temporary file
    /// first, so a crash mid-write never leaves a truncated cache behind.
    pub fn save(&self) -> std::io::Result<()> {
        let data = cache::encode(&self.collection).map_err(std::io::Error::other)?;
        let cache_path = Utils::cache_path();
        let tmp_path = cache_path.with_extension("tmp");
        let mut f = fs::File::create(&tmp_path)?;
        f.write_all(&data)?;
        f.sync_all()?;
        fs::rename(&tmp_path, &cache_path)
    }

    /// Builds a new library from `dirs`, replacing this one's content
    /// entirely. `self` is left untouched; its covers are reused where valid.
    /// `on_progress` receives a file path every few files read.
    pub fn reindex(&self, dirs: &[PathBuf], on_progress: impl Fn(&Path) + Sync) -> Orchestra {
        let collection = indexer::build_collection(dirs, &self.collection, on_progress);
        let mut orchestra = Orchestra {
            collection,
            search_index: OnceLock::new(),
            default_cover: self.default_cover.clone(),
        };
        if orchestra.default_cover.swatches.is_empty() {
            orchestra.save_or_load_default_cover();
        }
        orchestra
    }

    /// The search index, built the first time it is asked for.
    #[allow(dead_code)] // no search UI yet
    pub fn search_index(&self) -> &Di<IdKey> {
        self.search_index
            .get_or_init(|| indexer::build_search_index(&self.collection))
    }

    pub fn get_artist_id_by_name(&self, name: &str) -> Option<Id> {
        let id = indexer::artist_id(name);
        self.collection.artists.contains_key(&id).then_some(id)
    }

    pub fn get_artist(&self, id: &Id) -> Option<&Artist> {
        self.collection.artists.get(id)
    }

    pub fn get_genre(&self, id: &Id) -> Option<&Genre> {
        self.collection.genres.get(id)
    }

    pub fn get_album(&self, id: &Id) -> Option<&Album> {
        self.collection.albums.get(id)
    }

    pub fn get_cover(&self, id: &Id) -> Option<&Cover> {
        self.collection.covers.get(id).or(Some(&self.default_cover))
    }

    pub fn get_song(&self, id: &Id) -> Option<&Song> {
        self.collection.songs.get(id)
    }

    pub fn save_or_load_default_cover(&mut self) {
        let mut cover = Cover::new(
            Id::Unresolved,
            &lofty::picture::MimeType::Png,
            IMAGE_FRAME_39,
        );
        let cover_path = cover.get_path();

        if !cover_path.exists()
            && let Err(e) = fs::write(&cover_path, IMAGE_FRAME_39)
        {
            log::error!(
                "cannot write default cover to {}: {e}",
                cover_path.display()
            );
        }

        cover.swatches = kmeans::extract_album_palette(&cover_path, 5).unwrap_or_default();
        self.default_cover = cover;
    }
}

pub const IMAGE_FRAME_39: &[u8] = include_bytes!("../assets/images/Frame 39.png");
