//! T27: photos sent without their metadata (EXIF, XMP, IPTC, comments, text chunks: location, camera,
//! dates, names). Only metadata segments are dropped; the compressed image data is kept byte for byte,
//! so the pixels are identical. The EXIF orientation is kept, or phone photos would arrive sideways.

use anyhow::Context;
use img_parts::{Bytes, DynImage, ImageEXIF, jpeg::markers};

/// `data` without its metadata, or `None` when it isn't a JPEG, PNG or WebP (sent as it is).
/// A file that claims one of those formats but doesn't parse is an error: sending it with its
/// metadata would break the promise.
pub fn strip(data: Bytes) -> anyhow::Result<Option<Bytes>> {
    let Some(mut image) = DynImage::from_bytes(data)? else { return Ok(None) };
    let orientation = image.exif().and_then(|e| orientation(&e)).map(orientation_exif);
    match &mut image {
        DynImage::Jpeg(jpeg) => jpeg.segments_mut().retain(|s| match s.marker() {
            // JFIF header, ICC colour profile, Adobe colour transform: needed to show the colours right.
            markers::APP0 | markers::APP14 => true,
            markers::APP2 => s.contents().starts_with(b"ICC_PROFILE\0"),
            markers::APP1..=markers::APP15 | markers::COM => false,
            _ => true,
        }),
        // Allowlists: critical chunks plus the ones that change how the image looks; text, EXIF, C2PA,
        // private and unknown chunks all go.
        DynImage::Png(png) => png.chunks_mut().retain(|c| {
            c.kind()[0].is_ascii_uppercase()
                || matches!(&c.kind(), b"tRNS" | b"gAMA" | b"cHRM" | b"sRGB" | b"iCCP" | b"sBIT" | b"pHYs" | b"bKGD"
                    | b"cICP" | b"mDCV" | b"cLLI" | b"acTL" | b"fcTL" | b"fdAT")
        }),
        DynImage::WebP(webp) => {
            webp.chunks_mut().retain(|c| matches!(&c.id(), b"VP8 " | b"VP8L" | b"VP8X" | b"ALPH" | b"ANIM" | b"ANMF" | b"ICCP"))
        }
    }
    // Also updates the WebP header's flags for the chunks removed above.
    image.set_exif(orientation);
    let scans_at = match &image {
        DynImage::Jpeg(jpeg) => Some(2 + jpeg.segments().iter().take_while(|s| !s.has_entropy()).map(|s| s.len()).sum::<usize>()),
        _ => None,
    };
    let mut out = Vec::with_capacity(image.len());
    image.encoder().write_to(&mut out)?;
    if let Some(at) = scans_at {
        let scans = clean_scans(&out[at..])?;
        out.truncate(at);
        out.extend_from_slice(&scans);
    }
    Ok(Some(out.into()))
}

/// A JPEG from its first scan on, which img-parts keeps as one opaque tail: without the APPn and COM
/// segments between scans, and without anything after the end marker (MPF previews, motion-photo
/// videos, each with their own EXIF).
fn clean_scans(data: &[u8]) -> anyhow::Result<Vec<u8>> {
    let mut out = Vec::with_capacity(data.len());
    let mut i = 0;
    while i < data.len() {
        if data[i] != 0xFF {
            out.push(data[i]);
            i += 1;
            continue;
        }
        let Some(&marker) = data.get(i + 1) else { break };
        match marker {
            // Stuffed zero, fill byte, restart marker, TEM: scan data, no length. The next byte is copied next turn.
            0x00 | 0xFF | 0xD0..=0xD7 | 0x01 => {
                out.push(0xFF);
                i += 1;
            }
            0xD9 => {
                out.extend_from_slice(&[0xFF, 0xD9]);
                return Ok(out);
            }
            0xD8 => anyhow::bail!("a JPEG start marker inside the image"),
            _ => {
                let len = data.get(i + 2..i + 4).map(|b| u16::from_be_bytes([b[0], b[1]]) as usize).context("JPEG cut short")?;
                let end = i + 2 + len;
                anyhow::ensure!(len >= 2 && end <= data.len(), "JPEG cut short");
                if !matches!(marker, markers::APP0..=markers::APP15 | markers::COM) {
                    out.extend_from_slice(&data[i..end]);
                }
                i = end;
            }
        }
    }
    // shortcut: a photo cut off before its end marker is sent as it is; nothing follows it to leak.
    Ok(out)
}

/// `path` without its metadata if it's a photo (by content, not name), else `None`. Blocking.
/// shortcut: a photo is read whole into memory to strip it; stream it if huge images become common.
pub fn strip_file(path: &std::path::Path) -> anyhow::Result<Option<Bytes>> {
    use std::io::Read;
    let mut head = [0; 12];
    let n = std::fs::File::open(path)?.read(&mut head)?;
    let head = &head[..n];
    let photo = head.starts_with(b"\xFF\xD8\xFF")
        || head.starts_with(b"\x89PNG\r\n\x1a\n")
        || (head.starts_with(b"RIFF") && head.get(8..12) == Some(b"WEBP"));
    if !photo {
        return Ok(None);
    }
    strip(std::fs::read(path)?.into())
}

/// The EXIF orientation (2-8; 1, the default, needs nothing) from raw TIFF-format EXIF.
fn orientation(tiff: &[u8]) -> Option<u16> {
    let le = match tiff.get(..2)? {
        b"II" => true,
        b"MM" => false,
        _ => return None,
    };
    let u16_at = |i: usize| tiff.get(i..i + 2).map(|b| if le { u16::from_le_bytes([b[0], b[1]]) } else { u16::from_be_bytes([b[0], b[1]]) });
    let ifd = tiff.get(4..8).map(|b| if le { u32::from_le_bytes(b.try_into().unwrap()) } else { u32::from_be_bytes(b.try_into().unwrap()) })? as usize;
    (0..u16_at(ifd)? as usize)
        .map(|k| ifd + 2 + 12 * k)
        .find(|&entry| u16_at(entry) == Some(0x0112))
        .and_then(|entry| u16_at(entry + 8))
        .filter(|o| (2..=8).contains(o))
}

/// EXIF holding only the orientation: little-endian TIFF, one IFD with one SHORT entry.
fn orientation_exif(o: u16) -> Bytes {
    let mut t = b"II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0".to_vec();
    t.extend_from_slice(&o.to_le_bytes());
    t.extend_from_slice(&[0; 6]); // value padding, then no next IFD
    t.into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use img_parts::{jpeg::Jpeg, png::{Png, PngChunk}, riff::{RiffChunk, RiffContent}, webp::{CHUNK_XMP, WebP}};

    /// EXIF with orientation 6 (big-endian, like many cameras) and a fake GPS tag pointer.
    fn camera_exif() -> Bytes {
        let mut t = b"MM\0*\0\0\0\x08\0\x02".to_vec();
        t.extend_from_slice(b"\x01\x12\0\x03\0\0\0\x01\0\x06\0\0"); // orientation = 6
        t.extend_from_slice(b"\x88\x25\0\x04\0\0\0\x01\0\0\0\x26"); // GPS IFD pointer
        t.extend_from_slice(b"\0\0\0\0GPS 45.50N 73.56W");
        t.into()
    }
    const SECRET: &[u8] = b"GPS 45.50N 73.56W";
    fn leaks(data: &[u8]) -> bool {
        data.windows(SECRET.len()).any(|w| w == SECRET) || data.windows(6).any(|w| w == b"Alice!")
    }

    #[test]
    fn jpeg_loses_its_metadata_and_keeps_its_pixels_and_orientation() {
        let original = Bytes::from_static(include_bytes!("../tests/fixtures/photo.jpg"));
        let mut jpeg = Jpeg::from_bytes(original.clone()).unwrap();
        jpeg.set_exif(Some(camera_exif()));
        let seg = img_parts::jpeg::JpegSegment::new_with_contents;
        jpeg.segments_mut().insert(1, seg(markers::APP1, Bytes::from_static(b"http://ns.adobe.com/xap/1.0/\0<x>Alice!</x>")));
        jpeg.segments_mut().insert(1, seg(markers::APP13, Bytes::from_static(b"Photoshop 3.0\0Alice!")));
        jpeg.segments_mut().insert(1, seg(markers::COM, Bytes::from_static(b"Alice!")));
        let tagged = jpeg.encoder().bytes();
        assert!(leaks(&tagged));

        let out = strip(tagged).unwrap().unwrap();
        assert!(!leaks(&out), "metadata left");
        let out = Jpeg::from_bytes(out).unwrap();
        assert_eq!(orientation(&out.exif().unwrap()), Some(6));
        // Everything but the orientation-only EXIF is the original, byte for byte.
        let mut rest = out.segments().clone();
        rest.retain(|s| s.marker() != markers::APP1);
        assert_eq!(rest, *Jpeg::from_bytes(original).unwrap().segments());
    }

    /// Metadata after the first scan: img-parts keeps it all as scan data, so it needs its own pass.
    /// A comment between scans (progressive JPEGs have several), and an image appended after EOI as
    /// phones do (MPF previews, motion photos), carrying its own EXIF.
    #[test]
    fn jpeg_loses_metadata_hidden_after_the_scan() {
        let original = include_bytes!("../tests/fixtures/photo.jpg");
        let (body, eoi) = original.split_at(original.len() - 2);
        assert_eq!(eoi, b"\xFF\xD9");
        let mut tagged = body.to_vec();
        tagged.extend_from_slice(b"\xFF\xFE\x00\x08Alice!");
        tagged.extend_from_slice(eoi);
        tagged.extend_from_slice(b"\xFF\xD8\xFF\xE1\x00\x19Exif\0\0GPS 45.50N 73.56W\xFF\xD9");
        assert!(leaks(&tagged));

        let out = strip(tagged.into()).unwrap().unwrap();
        assert!(!leaks(&out), "metadata left");
        assert_eq!(&out[..], &original[..], "the clean image is all that's left");
    }

    #[test]
    fn png_loses_its_metadata_and_keeps_its_pixels() {
        let original = Bytes::from_static(include_bytes!("../tests/fixtures/photo.png"));
        let mut png = Png::from_bytes(original.clone()).unwrap();
        png.chunks_mut().insert(1, PngChunk::new(*b"tEXt", Bytes::from_static(b"Author\0Alice!")));
        png.chunks_mut().insert(1, PngChunk::new(*b"iTXt", Bytes::from_static(b"XML:com.adobe.xmp\0\0\0\0\0<x>Alice!</x>")));
        png.chunks_mut().insert(1, PngChunk::new(*b"caBX", Bytes::from_static(b"c2pa Alice!"))); // unknown to the list
        png.set_exif(Some(camera_exif()));
        let tagged = png.encoder().bytes();
        assert!(leaks(&tagged));

        let out = strip(tagged).unwrap().unwrap();
        assert!(!leaks(&out), "metadata left");
        let out = Png::from_bytes(out).unwrap();
        let mut rest = out.chunks().clone();
        rest.retain(|c| c.kind() != *b"eXIf");
        assert_eq!(rest, *Png::from_bytes(original).unwrap().chunks());
    }

    #[test]
    fn webp_loses_its_metadata_and_keeps_its_pixels() {
        let original = Bytes::from_static(include_bytes!("../tests/fixtures/photo.webp"));
        let mut webp = WebP::from_bytes(original.clone()).unwrap();
        webp.chunks_mut().push(RiffChunk::new(CHUNK_XMP, RiffContent::Data(Bytes::from_static(b"<x>Alice!</x>"))));
        webp.chunks_mut().push(RiffChunk::new(*b"C2PA", RiffContent::Data(Bytes::from_static(b"Alice!"))));
        webp.set_exif(Some(camera_exif()));
        let tagged = webp.encoder().bytes();
        assert!(leaks(&tagged));

        let out = strip(tagged).unwrap().unwrap();
        assert!(!leaks(&out), "metadata left");
        let out = WebP::from_bytes(out).unwrap();
        assert_eq!(orientation(&out.exif().unwrap()), Some(6));
        let image = |w: &WebP| w.chunks().iter().filter(|c| c.id() == *b"VP8 ").cloned().collect::<Vec<_>>();
        assert_eq!(image(&out), image(&WebP::from_bytes(original).unwrap()));
    }

    #[test]
    fn other_files_are_left_alone_and_broken_photos_refused() {
        assert!(strip(Bytes::from_static(b"just text")).unwrap().is_none());
        assert!(strip(Bytes::from_static(b"\xFF\xD8\xFF\xE1\xFF")).is_err(), "a truncated JPEG must not be sent as is");
    }

    #[test]
    fn orientation_exif_reads_back() {
        for o in 2..=8 {
            assert_eq!(orientation(&orientation_exif(o)), Some(o));
        }
        assert_eq!(orientation(&camera_exif()), Some(6));
        assert_eq!(orientation(b"II*\0\xFF\xFF\0\0"), None, "a bad offset is no orientation, not a panic");
    }
}
