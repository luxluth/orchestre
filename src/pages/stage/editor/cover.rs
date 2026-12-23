//! A picture picked to be the cover.

use std::{error::Error, io::Cursor, path::Path, sync::Arc};

use image::{DynamicImage, ImageFormat, codecs::jpeg::JpegEncoder};
use lofty::picture::{MimeType, Picture, PictureType};
use mtk::ImageData;

/// Past one of these it is made smaller: every track of the album holds it.
const MAX_SIDE: u32 = 2000;
const MAX_BYTES: usize = 4 * 1024 * 1024;
/// The side it is then given.
const SIDE: u32 = 1400;

#[derive(Clone, Debug)]
pub struct NewCover {
    pub picture: Arc<Picture>,
    pub preview: ImageData,
}

/// Asks for a picture. `None` if the dialog was closed.
pub fn pick() -> Option<Result<NewCover, String>> {
    let path = rfd::FileDialog::new()
        .set_title("Choose a cover")
        .add_filter("Pictures", &["jpg", "jpeg", "png", "webp", "gif", "bmp"])
        .pick_file()?;
    Some(open(&path).map_err(|e| {
        log::warn!("cannot use {} as a cover: {e}", path.display());
        "This picture could not be read".to_string()
    }))
}

fn open(path: &Path) -> Result<NewCover, Box<dyn Error>> {
    let data = std::fs::read(path)?;
    // By what it holds: its name can be wrong.
    let format = image::guess_format(&data)?;
    let image = image::load_from_memory_with_format(&data, format)?;

    let small = image.thumbnail(256, 256).to_rgba8();
    let preview = ImageData::from_rgba8(small.width(), small.height(), small.into_raw())?;

    let fits = data.len() <= MAX_BYTES && image.width().max(image.height()) <= MAX_SIDE;
    // The two that every player shows are kept as they are.
    let (data, kind) = match format {
        ImageFormat::Jpeg if fits => (data, MimeType::Jpeg),
        ImageFormat::Png if fits => (data, MimeType::Png),
        _ => (to_jpeg(image)?, MimeType::Jpeg),
    };
    let picture = Picture::unchecked(data)
        .pic_type(PictureType::CoverFront)
        .mime_type(kind)
        .build();
    Ok(NewCover {
        picture: Arc::new(picture),
        preview,
    })
}

fn to_jpeg(image: DynamicImage) -> Result<Vec<u8>, image::ImageError> {
    let image = if image.width().max(image.height()) > SIDE {
        image.thumbnail(SIDE, SIDE)
    } else {
        image
    };
    let mut data = Cursor::new(Vec::new());
    image
        .to_rgb8()
        .write_with_encoder(JpegEncoder::new_with_quality(&mut data, 90))?;
    Ok(data.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn opened(name: &str, side: u32, format: ImageFormat) -> (Vec<u8>, NewCover) {
        let path = std::env::temp_dir().join(format!("orchestre-{}-{name}", uuid::Uuid::new_v4()));
        DynamicImage::new_rgba8(side, side)
            .save_with_format(&path, format)
            .unwrap();
        let cover = open(&path);
        let data = std::fs::read(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        (data, cover.unwrap())
    }

    #[test]
    fn a_picture_is_kept_unless_it_is_too_big() {
        // Named as what it is not.
        let (data, cover) = opened("a.jpg", 300, ImageFormat::Png);
        assert_eq!(cover.picture.data(), data);
        assert_eq!(cover.picture.mime_type(), Some(&MimeType::Png));
        assert_eq!(cover.preview.width, 256);

        for (side, format) in [(MAX_SIDE + 1, ImageFormat::Png), (300, ImageFormat::Bmp)] {
            let (_, cover) = opened("b", side, format);
            assert_eq!(cover.picture.mime_type(), Some(&MimeType::Jpeg));
            let image = image::load_from_memory(cover.picture.data()).unwrap();
            assert_eq!(image.width(), side.min(SIDE));
        }
    }
}
