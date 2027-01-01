//! Reading the JPEG XL files this crate writes.
//!
//! Only what [`super`] writes, in this version or an earlier one, is read:
//! a few of the format's many tools. Everything else is
//! [`Unsupported`](crate::Error::Unsupported), never guessed at, as
//! nothing in a file would show a wrong guess.

pub(super) mod bits;
mod entropy;
pub(super) mod frame;
mod modular;

use super::recon::unbox::{jpeg, unbox};
use crate::{Error, Limits};

/// Get the original JPEG back, byte for byte, from a JPEG XL file that
/// [`jpeg_to_jxl`](crate::jpeg_to_jxl) wrote, in this version or any
/// since 0.16.0.
///
/// It needs the reconstruction data, which
/// [`JxlOutput::reconstruction`](crate::JxlOutput::reconstruction) says a
/// file has. A file without it is [`Error::Unsupported`], and so are most
/// JPEG XL files from other programs, even ones made from a JPEG: this is
/// not a general JPEG XL decoder, but reads only the parts of the format
/// that this crate writes.
///
/// The file has no checksum for the JPEG. Most damage gives an error, but
/// some changes the JPEG unnoticed.
///
/// It uses one thread, and memory for the image's coefficients (3 bytes
/// per pixel at 4:2:0, 6 at 4:4:4) and the JPEG.
///
/// ```
/// # let rgb = [128u8; 16 * 16 * 3];
/// # let jpeg = smallpeg::Encoder::new(80).encode_rgb(&rgb, 16, 16);
/// let jxl = smallpeg::jpeg_to_jxl(&jpeg)?;
/// if jxl.reconstruction {
///     assert_eq!(smallpeg::jxl_to_jpeg(&jxl.data)?, jpeg);
/// }
/// # Ok::<(), smallpeg::Error>(())
/// ```
///
/// Needs the `jxl` feature.
pub fn jxl_to_jpeg(data: &[u8]) -> Result<Vec<u8>, Error> {
    jxl_to_jpeg_with(data, &Limits::default())
}

/// [`jxl_to_jpeg`] with limits on the frame and the JPEG's scans.
pub fn jxl_to_jpeg_with(data: &[u8], limits: &Limits) -> Result<Vec<u8>, Error> {
    const SIGNATURE: &[u8] = b"\0\0\0\x0CJXL \x0D\x0A\x87\x0A";
    if data.starts_with(&[0xFF, 0x0A]) {
        // A codestream alone, without the data for the JPEG.
        return Err(Error::Unsupported);
    }
    let mut d = data.strip_prefix(SIGNATURE).ok_or(Error::NotJxl)?;
    let (mut codestream, mut recon, mut exif, mut xmp) = (None, None, None, None);
    while !d.is_empty() {
        let (head, rest) = d.split_at_checked(8).ok_or(Error::Damaged)?;
        let body = match u32::from_be_bytes([head[0], head[1], head[2], head[3]]) {
            1 => return Err(Error::Unsupported), // a 64-bit size
            n => (n as usize).checked_sub(8).ok_or(Error::Damaged)?,
        };
        let (body, rest) = rest.split_at_checked(body).ok_or(Error::Damaged)?;
        d = rest;
        let to = match &head[4..] {
            b"jxlc" => &mut codestream,
            b"jbrd" => &mut recon,
            b"Exif" => &mut exif,
            b"xml " => &mut xmp,
            b"ftyp" | b"jxll" => continue,
            _ => return Err(Error::Unsupported),
        };
        if to.replace(body).is_some() {
            return Err(Error::Unsupported);
        }
    }
    // (The image comes last, so without it the file was cut short.)
    let codestream = codestream.ok_or(Error::Damaged)?;
    let recon = unbox(recon.ok_or(Error::Unsupported)?, limits.max_scans)?;
    let exif = match exif {
        Some(e) => Some(e.strip_prefix(&[0; 4]).ok_or(Error::Unsupported)?),
        None => None,
    };
    let image = frame::read_codestream(codestream, limits)?;
    // A photo's JPEG is about a quarter larger.
    jpeg(recon, image, exif, xmp, data.len() + data.len() / 4)
}
