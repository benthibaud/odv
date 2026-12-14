use craft_image_codecs::{
    ChannelLayout, CodecError, EncodeOptions, Format, Image, decode, decode_as, detect, encode,
    encode_avif_with_speed,
};
use qrcode::{Color, QrCode};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum MediaError {
    #[error("Invalid media identifier: {0}")]
    InvalidId(String),
    #[error("Invalid image dimensions or buffer size")]
    InvalidDimensions,
    #[error("Image codec error: {0}")]
    Codec(#[from] CodecError),
    #[error("Media asset not found: {0}")]
    NotFound(String),
    #[error("QR code generation error: {0}")]
    QrCode(String),
}

/// Encoded AVIF primary asset + static PNG fallback for paper/ODT exports.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EncodedMedia {
    pub avif_bytes: Vec<u8>,
    pub png_bytes: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

/// Square QR code module matrix for paper/print links.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaperQrMatrix {
    pub size: usize,
    pub modules: Vec<bool>,
}

/// Validate a media identifier so it is safe inside `medias/` ZIP entries and ODT `Pictures/`.
pub fn validate_media_id(id: &str) -> Result<(), MediaError> {
    if id.is_empty()
        || id == "."
        || id == ".."
        || !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        return Err(MediaError::InvalidId(id.to_string()));
    }
    Ok(())
}

/// Archive entry name (relative to `medias/`) for the AVIF primary asset.
pub fn avif_entry_name(id: &str) -> String {
    format!("{id}.avif")
}

/// Archive entry name (relative to `medias/`) for the static PNG fallback.
pub fn png_fallback_entry_name(id: &str) -> String {
    format!("{id}.png")
}

/// Sanitize an arbitrary file stem into a valid media identifier accepted by [`validate_media_id`].
pub fn sanitize_media_id_stem(stem: &str) -> String {
    let mut out = String::new();
    let mut prev_underscore = false;
    for ch in stem.chars() {
        if ch.is_ascii_alphanumeric() || ch == '-' {
            out.push(ch.to_ascii_lowercase());
            prev_underscore = false;
        } else if ch == '_' || ch.is_whitespace() || ch == '.' {
            if !out.is_empty() && !prev_underscore {
                out.push('_');
                prev_underscore = true;
            }
        } else if !out.is_empty() && !prev_underscore {
            out.push('_');
            prev_underscore = true;
        }
    }
    while out.ends_with('_') {
        out.pop();
    }
    if out.is_empty() || out == "." || out == ".." {
        "media".to_string()
    } else {
        out
    }
}

/// Encode raw RGBA8 pixels into pure-Rust AVIF + static PNG fallback.
pub fn encode_rgba8_to_avif_and_png(
    width: u32,
    height: u32,
    rgba: &[u8],
    quality: u8,
    speed: u8,
) -> Result<EncodedMedia, MediaError> {
    let expected = (width as usize)
        .checked_mul(height as usize)
        .and_then(|px| px.checked_mul(4))
        .ok_or(MediaError::InvalidDimensions)?;
    if width == 0 || height == 0 || rgba.len() != expected {
        return Err(MediaError::InvalidDimensions);
    }
    let img = Image::from_u8(width, height, ChannelLayout::Rgba, rgba.to_vec())?;
    encode_image_to_avif_and_png(&img, quality, speed)
}

/// Decode any supported raster input (PNG, JPEG, AVIF, etc.) and store as AVIF + static PNG fallback.
pub fn import_image_as_avif_and_png(
    input_bytes: &[u8],
    quality: u8,
    speed: u8,
) -> Result<EncodedMedia, MediaError> {
    let img = decode(input_bytes)?;
    encode_image_to_avif_and_png(&img, quality, speed)
}

fn encode_image_to_avif_and_png(
    img: &Image,
    quality: u8,
    speed: u8,
) -> Result<EncodedMedia, MediaError> {
    let avif_bytes = encode_avif_with_speed(img, quality, speed)?;
    let png_bytes = encode(img, Format::Png, &EncodeOptions::default())?;
    Ok(EncodedMedia {
        avif_bytes,
        png_bytes,
        width: img.width(),
        height: img.height(),
    })
}

/// Decode an AVIF payload in pure Rust and re-encode it as a static PNG fallback.
pub fn decode_avif_to_png(avif_bytes: &[u8]) -> Result<(Vec<u8>, u32, u32), MediaError> {
    let img = decode_as(Format::Avif, avif_bytes)?;
    let png_bytes = encode(&img, Format::Png, &EncodeOptions::default())?;
    Ok((png_bytes, img.width(), img.height()))
}

/// Decode a PNG payload into packed RGB8 pixels (alpha composited on white) for PDF embedding.
pub fn decode_png_to_rgb8(png_bytes: &[u8]) -> Result<(Vec<u8>, u32, u32), MediaError> {
    let img = decode_as(Format::Png, png_bytes)?;
    let w = img.width();
    let h = img.height();
    let rgba = img.to_rgba8();
    let mut rgb = Vec::with_capacity((w as usize).saturating_mul(h as usize).saturating_mul(3));
    for px in rgba.as_chunks::<4>().0 {
        let a = u16::from(px[3]);
        let inv = 255 - a;
        let r = ((u16::from(px[0]) * a + 255 * inv) / 255) as u8;
        let g = ((u16::from(px[1]) * a + 255 * inv) / 255) as u8;
        let b = ((u16::from(px[2]) * a + 255 * inv) / 255) as u8;
        rgb.push(r);
        rgb.push(g);
        rgb.push(b);
    }
    Ok((rgb, w, h))
}

/// Return `true` when `bytes` is detected as an AVIF image.
pub fn is_valid_avif(bytes: &[u8]) -> bool {
    detect(bytes) == Some(Format::Avif)
}

/// Return `true` when `bytes` is detected as a PNG image.
pub fn is_valid_png(bytes: &[u8]) -> bool {
    detect(bytes) == Some(Format::Png)
}

/// Generate a QR code boolean matrix for a paper link.
pub fn build_qr_matrix(url: &str) -> Result<PaperQrMatrix, MediaError> {
    let trimmed = url.trim();
    if trimmed.is_empty() {
        return Err(MediaError::QrCode("empty URL".to_string()));
    }
    let code = QrCode::new(trimmed.as_bytes()).map_err(|e| MediaError::QrCode(e.to_string()))?;
    let size = code.width();
    let modules = code
        .to_colors()
        .into_iter()
        .map(|c| c == Color::Dark)
        .collect();
    Ok(PaperQrMatrix { size, modules })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_hostile_media_ids() {
        assert!(validate_media_id("").is_err());
        assert!(validate_media_id(".").is_err());
        assert!(validate_media_id("..").is_err());
        assert!(validate_media_id("../evil").is_err());
        assert!(validate_media_id("a/b").is_err());
        assert!(validate_media_id("a\\b").is_err());
        assert!(validate_media_id("fig.1").is_err());
        assert!(validate_media_id("fig_01-ok").is_ok());
    }

    #[test]
    fn encodes_avif_and_png_fallback_and_generates_qr() {
        let mut rgba = Vec::with_capacity(4 * 4 * 4);
        for y in 0..4u8 {
            for x in 0..4u8 {
                rgba.extend_from_slice(&[x * 60, y * 60, 180, 255]);
            }
        }
        let encoded = encode_rgba8_to_avif_and_png(4, 4, &rgba, 75, 10)
            .expect("AVIF + PNG encoding must succeed");
        assert!(is_valid_avif(&encoded.avif_bytes));
        assert!(is_valid_png(&encoded.png_bytes));

        let (re_png, w, h) =
            decode_avif_to_png(&encoded.avif_bytes).expect("AVIF decode to PNG must succeed");
        assert_eq!((w, h), (4, 4));
        assert!(is_valid_png(&re_png));

        let (rgb, rw, rh) = decode_png_to_rgb8(&re_png).expect("PNG decode to RGB8 must succeed");
        assert_eq!((rw, rh), (4, 4));
        assert_eq!(rgb.len(), 4 * 4 * 3);

        let qr = build_qr_matrix("https://odv.example.org/doc").expect("QR matrix must succeed");
        assert!(qr.size >= 21);
        assert_eq!(qr.modules.len(), qr.size * qr.size);
        assert!(qr.modules.iter().any(|&m| m));
    }
}
