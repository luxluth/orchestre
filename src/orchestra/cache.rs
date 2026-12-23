//! On-disk format of the library cache: a fixed header, then the
//! bincode-encoded [`MusicCollection`].
//!
//! ```text
//! b"ORCH" | version: u32 little-endian | bincode payload
//! ```
//!
//! Bump [`VERSION`] whenever an encoded type changes shape (a field added,
//! removed or reordered, an enum variant added or removed). An outdated cache
//! is then rejected cleanly and the library is re-indexed, instead of failing
//! to decode or, worse, decoding into garbage.

use std::fmt;

use super::track::MusicCollection;

const MAGIC: &[u8; 4] = b"ORCH";

/// Current cache format version.
///
/// - 1: first versioned format (no search index, no `Id::Number`).
/// - 2: genres have ids, and songs have genres.
pub const VERSION: u32 = 2;

const HEADER_LEN: usize = MAGIC.len() + size_of::<u32>();

#[derive(Debug)]
pub enum CacheError {
    /// Not a cache file, or one written before the format was versioned.
    NoHeader,
    /// Written by another version of the format.
    Version(u32),
    /// Right version, but the payload does not decode.
    Corrupt(String),
}

impl fmt::Display for CacheError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CacheError::NoHeader => write!(f, "no cache header (unversioned or foreign file)"),
            CacheError::Version(v) => {
                write!(f, "cache format version {v}, expected {VERSION}")
            }
            CacheError::Corrupt(e) => write!(f, "corrupt cache: {e}"),
        }
    }
}

impl std::error::Error for CacheError {}

pub fn encode(collection: &MusicCollection) -> Result<Vec<u8>, bincode::error::EncodeError> {
    let mut out = Vec::with_capacity(HEADER_LEN);
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&VERSION.to_le_bytes());
    bincode::encode_into_std_write(collection, &mut out, bincode::config::standard())?;
    Ok(out)
}

pub fn decode(bytes: &[u8]) -> Result<MusicCollection, CacheError> {
    if bytes.len() < HEADER_LEN || &bytes[..MAGIC.len()] != MAGIC {
        return Err(CacheError::NoHeader);
    }
    let version = u32::from_le_bytes(bytes[MAGIC.len()..HEADER_LEN].try_into().unwrap());
    if version != VERSION {
        return Err(CacheError::Version(version));
    }

    let payload = &bytes[HEADER_LEN..];
    let (collection, read) = bincode::decode_from_slice(payload, bincode::config::standard())
        .map_err(|e| CacheError::Corrupt(e.to_string()))?;
    if read != payload.len() {
        return Err(CacheError::Corrupt(format!(
            "{} trailing bytes",
            payload.len() - read
        )));
    }
    Ok(collection)
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::orchestra::track::{Id, Song};

    fn sample() -> MusicCollection {
        let mut collection = MusicCollection::new();
        let id = Id::from_bytes("/music/a.flac");
        let mut song = Song::new(id, PathBuf::from("/music/a.flac"));
        song.title = "A".into();
        collection.songs.insert(id, song);
        collection
    }

    #[test]
    fn round_trip() {
        let bytes = encode(&sample()).unwrap();
        let decoded = decode(&bytes).unwrap();
        assert!(decoded.same_library(&sample()));
    }

    #[test]
    fn rejects_unversioned_cache() {
        let old = bincode::encode_to_vec(sample(), bincode::config::standard()).unwrap();
        assert!(matches!(decode(&old), Err(CacheError::NoHeader)));
        assert!(matches!(decode(b""), Err(CacheError::NoHeader)));
    }

    #[test]
    fn rejects_other_versions() {
        let mut bytes = encode(&sample()).unwrap();
        bytes[4..8].copy_from_slice(&(VERSION + 1).to_le_bytes());
        assert!(matches!(decode(&bytes), Err(CacheError::Version(v)) if v == VERSION + 1));
    }

    #[test]
    fn rejects_corrupt_payload() {
        let mut bytes = encode(&sample()).unwrap();
        bytes.truncate(bytes.len() - 3);
        assert!(matches!(decode(&bytes), Err(CacheError::Corrupt(_))));

        let mut bytes = encode(&sample()).unwrap();
        bytes.push(0);
        assert!(matches!(decode(&bytes), Err(CacheError::Corrupt(_))));
    }
}
