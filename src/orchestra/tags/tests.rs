use super::*;
use lofty::picture::{MimeType, PictureType};

/// A folder of its own for one test.
struct Folder(PathBuf);

impl Folder {
    fn new() -> Folder {
        let path = std::env::temp_dir().join(format!("orchestre-tags-{}", Uuid::new_v4()));
        fs::create_dir(&path).unwrap();
        Folder(path)
    }

    /// One file of each format, all tagged alike.
    fn songs(&self) -> Vec<PathBuf> {
        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/orchestra/tags/fixtures");
        ["tone.flac", "tone.mp3", "tone.m4a"]
            .map(|name| {
                let song = self.0.join(name);
                fs::copy(fixtures.join(name), &song).unwrap();
                song
            })
            .to_vec()
    }

    fn files(&self) -> usize {
        fs::read_dir(&self.0).unwrap().count()
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn tag_of(path: &Path) -> Tag {
    open_tagged(path).unwrap().primary_tag().unwrap().clone()
}

fn strings(values: &[&str]) -> Vec<String> {
    values.iter().map(|v| v.to_string()).collect()
}

fn sound(path: &Path) -> Vec<f32> {
    rodio::Decoder::try_from(File::open(path).unwrap())
        .unwrap()
        .collect()
}

/// All that `tag` holds but for these keys, in a set order.
fn others(tag: &Tag, but: &[ItemKey]) -> Vec<String> {
    let mut items: Vec<String> = tag
        .items()
        .filter(|i| !but.contains(&i.key()))
        .map(|i| format!("{:?} {:?}", i.key(), i.value()))
        .collect();
    items.sort();
    items
}

#[test]
fn every_field_can_change() {
    let folder = Folder::new();
    let edit = Edit {
        title: Some("Été".into()),
        artists: Some(strings(&["Tyler, The Creator", "米津玄師"])),
        album: Some("New album".into()),
        album_artist: Some("AC/DC".into()),
        genres: Some(strings(&["Hip-Hop", "R&B", "City Pop"])),
        year: Some(2026),
        track: Some(7),
        disc: Some(2),
        cover: None,
        lyrics: None,
    };
    for song in folder.songs() {
        let sound_before = sound(&song);
        write(&song, &edit).unwrap();
        let tag = tag_of(&song);
        assert_eq!(edit.missing_from(&tag), None, "{}", song.display());
        assert_eq!(
            tag.get_string(ItemKey::TrackArtist),
            Some("Tyler, The Creator, 米津玄師")
        );
        assert_eq!((tag.track_total(), tag.disk_total()), (Some(12), Some(2)));
        assert_eq!(sound(&song), sound_before, "{}", song.display());
    }
    assert_eq!(folder.files(), 3, "no copy is left behind");
}

#[test]
fn what_is_not_asked_stays() {
    let folder = Folder::new();
    let edit = Edit {
        genres: Some(strings(&["Jazz"])),
        ..Default::default()
    };
    for song in folder.songs() {
        let before = tag_of(&song);
        write(&song, &edit).unwrap();
        let after = tag_of(&song);
        let genre = [ItemKey::Genre];
        assert_eq!(others(&after, &genre), others(&before, &genre));
        assert_eq!(after.pictures(), before.pictures());
        assert_eq!(after.pictures().len(), 1);
        assert_eq!(
            after.date().map(|d| (d.year, d.month)),
            Some((2001, Some(2)))
        );
    }
    // What no other player knows of is kept as well.
    for name in ["tone.flac", "tone.mp3"] {
        let bytes = fs::read(folder.0.join(name)).unwrap();
        assert!(bytes.windows(6).any(|w| w == b"MY_OWN"), "{name}");
    }
    let bytes = fs::read(folder.0.join("tone.mp3")).unwrap();
    assert!(bytes.windows(6).any(|w| w == b"secret"));
}

#[test]
fn the_cover_is_replaced_and_the_other_pictures_stay() {
    let folder = Folder::new();
    let picture = |kind, data: &[u8]| {
        let picture = Picture::unchecked(data.to_vec());
        picture.pic_type(kind).mime_type(MimeType::Png).build()
    };
    let png = crate::orchestra::IMAGE_FRAME_39;
    for song in folder.songs() {
        // As it came, then with another picture beside the cover.
        for back in [false, true] {
            if back {
                let mut tag = tag_of(&song);
                tag.push_picture(picture(PictureType::CoverBack, png));
                tag.save_to_path(&song, WriteOptions::default()).unwrap();
            }
            let before = tag_of(&song);
            let mut data = png.to_vec();
            data.extend([back as u8]);
            let edit = Edit {
                cover: Some(CoverEdit::Put(Arc::new(picture(
                    PictureType::CoverFront,
                    &data,
                )))),
                ..Default::default()
            };
            write(&song, &edit).unwrap();
            let after = tag_of(&song);
            let shown = &after.pictures()[cover_among(after.pictures()).unwrap()];
            assert_eq!(shown.data(), data, "{}", song.display());
            assert_eq!(after.pictures().len(), before.pictures().len());
            assert_eq!(others(&after, &[]), others(&before, &[]));
        }
    }
}

#[test]
fn no_picture_takes_the_place_of_a_removed_cover() {
    let folder = Folder::new();
    let png = crate::orchestra::IMAGE_FRAME_39;
    let picture = |kind| {
        let picture = Picture::unchecked(png.to_vec());
        picture.pic_type(kind).mime_type(MimeType::Png).build()
    };
    for song in folder.songs() {
        let mut tag = tag_of(&song);
        tag.push_picture(picture(PictureType::CoverBack));
        tag.push_picture(picture(PictureType::Artist));
        tag.save_to_path(&song, WriteOptions::default()).unwrap();
        let (before, sound_before) = (tag_of(&song), sound(&song));
        assert!(read(&song).unwrap().has_cover);

        let edit = Edit {
            cover: Some(CoverEdit::Remove),
            ..Default::default()
        };
        write(&song, &edit).unwrap();
        let after = tag_of(&song);
        assert!(!read(&song).unwrap().has_cover, "{}", song.display());
        // An M4A does not say what a picture is of.
        let left = usize::from(song.extension().unwrap() != "m4a");
        assert_eq!(after.pictures().len(), left, "{}", song.display());
        assert_eq!(others(&after, &[]), others(&before, &[]));
        assert_eq!(sound(&song), sound_before);
    }
}

#[test]
fn a_file_without_a_cover_gets_one() {
    let folder = Folder::new();
    let png = crate::orchestra::IMAGE_FRAME_39;
    let cover = Picture::unchecked(png.to_vec());
    let cover = cover
        .pic_type(PictureType::CoverFront)
        .mime_type(MimeType::Png)
        .build();
    for song in folder.songs() {
        let mut tag = tag_of(&song);
        while !tag.pictures().is_empty() {
            tag.remove_picture(0);
        }
        tag.save_to_path(&song, WriteOptions::default()).unwrap();
        assert!(tag_of(&song).pictures().is_empty());
        let edit = Edit {
            cover: Some(CoverEdit::Put(Arc::new(cover.clone()))),
            ..Default::default()
        };
        write(&song, &edit).unwrap();
        assert_eq!(tag_of(&song).pictures()[0].data(), png);
    }
}

#[test]
fn an_empty_field_is_taken_out() {
    let folder = Folder::new();
    let edit = Edit {
        title: Some(String::new()),
        artists: Some(vec![]),
        album: Some(String::new()),
        album_artist: Some(String::new()),
        genres: Some(vec![]),
        year: Some(0),
        track: Some(0),
        disc: Some(0),
        cover: None,
        lyrics: None,
    };
    for song in folder.songs() {
        let before = tag_of(&song);
        write(&song, &edit).unwrap();
        let tag = tag_of(&song);
        assert_eq!(edit.missing_from(&tag), None, "{}", song.display());
        assert_eq!(tag.get_string(ItemKey::TrackArtist), None);
        let emptied = [
            ItemKey::TrackTitle,
            ItemKey::TrackArtist,
            ItemKey::AlbumTitle,
            ItemKey::AlbumArtist,
            ItemKey::Genre,
            ItemKey::RecordingDate,
            // A total means little without its number, and M4A leaves "0/12".
            ItemKey::TrackNumber,
            ItemKey::TrackTotal,
            ItemKey::DiscNumber,
            ItemKey::DiscTotal,
        ];
        assert_eq!(others(&tag, &emptied), others(&before, &emptied));
    }
}

#[test]
fn a_file_that_cannot_be_written_is_left_as_it_was() {
    let folder = Folder::new();
    let song = folder.songs().remove(0);
    let edit = Edit {
        title: Some("New".into()),
        ..Default::default()
    };

    let mut locked = fs::metadata(&song).unwrap().permissions();
    locked.set_readonly(true);
    fs::set_permissions(&song, locked).unwrap();
    let before = fs::read(&song).unwrap();
    assert!(write(&song, &edit).is_err());
    assert_eq!(fs::read(&song).unwrap(), before);

    let noise = folder.0.join("noise.flac");
    fs::write(&noise, b"not music").unwrap();
    assert!(write(&noise, &edit).is_err());
    assert_eq!(fs::read(&noise).unwrap(), b"not music");
    assert_eq!(folder.files(), 4, "no copy is left behind");
}

#[test]
#[cfg(unix)]
fn a_link_still_leads_to_its_file() {
    let folder = Folder::new();
    let song = folder.songs().remove(0);
    let link = folder.0.join("link.flac");
    std::os::unix::fs::symlink(&song, &link).unwrap();
    let edit = Edit {
        title: Some("New".into()),
        ..Default::default()
    };
    write(&link, &edit).unwrap();
    assert!(fs::symlink_metadata(&link).unwrap().is_symlink());
    assert_eq!(tag_of(&song).title().as_deref(), Some("New"));
}

#[test]
fn an_mp3_keeps_what_only_it_can_hold() {
    let folder = Folder::new();
    let song = folder.songs().remove(1);
    let source = "https://example.com/track";

    // As some tools leave it: lyrics in no language, an advisory that is not a
    // number, and a link.
    let mut bytes = fs::read(&song).unwrap();
    let lyrics = bytes.windows(4).position(|w| w == b"USLT").unwrap();
    bytes[lyrics + 11..lyrics + 14].copy_from_slice(b"   ");
    let mut frames = Vec::new();
    for (id, content) in [
        ("TXXX", b"\0ITUNESADVISORY\0False".to_vec()),
        ("WOAS", source.as_bytes().to_vec()),
    ] {
        frames.extend(id.as_bytes());
        frames.extend((content.len() as u32).to_be_bytes());
        frames.extend([0, 0]);
        frames.extend(content);
    }
    let size = bytes[6..10].iter().fold(0, |n, b| n << 7 | *b as usize) + frames.len();
    for (i, byte) in bytes[6..10].iter_mut().enumerate() {
        *byte = (size >> (7 * (3 - i)) & 0x7f) as u8;
    }
    bytes.splice(10..10, frames);
    fs::write(&song, bytes).unwrap();

    let before = tag_of(&song);
    let genres = Edit {
        genres: Some(strings(&["Jazz"])),
        ..Default::default()
    };
    write(&song, &genres).unwrap();
    let after = tag_of(&song);
    assert_eq!(
        others(&after, &genres.keys()),
        others(&before, &genres.keys())
    );
    assert!(others(&after, &[]).iter().any(|item| item.contains(source)));
    assert_eq!(after.get_string(ItemKey::ParentalAdvisory), Some("False"));
    assert!(
        others(&after, &[])
            .iter()
            .any(|item| item.contains("La la la"))
    );
}

#[test]
fn lyrics_go_where_they_are_read_from() {
    let folder = Folder::new();
    let words = "[00:01.00]Première ligne\n[00:02.50]米津玄師\n";
    let edit = |file: Option<&Path>, text: &str| Edit {
        lyrics: Some(NewLyrics {
            file: file.map(Path::to_path_buf),
            text: text.into(),
        }),
        ..Default::default()
    };
    for song in folder.songs() {
        let keys = edit(None, "").keys();
        let before = tag_of(&song);
        write(&song, &edit(None, words)).unwrap();
        assert_eq!(read(&song).unwrap().lyrics, words, "{}", song.display());
        assert_eq!(others(&tag_of(&song), &keys), others(&before, &keys));
        write(&song, &edit(None, "")).unwrap();
        assert_eq!(read(&song).unwrap().lyrics, "", "{}", song.display());
    }

    // With a file beside it, the song itself is not touched.
    let song = folder.0.join("tone.mp3");
    let file = folder.0.join("tone.lrc");
    fs::write(&file, "[00:01.00]Old").unwrap();
    let before = fs::read(&song).unwrap();
    write(&song, &edit(Some(&file), words)).unwrap();
    assert_eq!(fs::read_to_string(&file).unwrap(), words);
    assert_eq!(fs::read(&song).unwrap(), before);
    assert_eq!(folder.files(), 4, "no copy is left behind");
}
