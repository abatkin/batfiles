//! Compressed streams: their decoders, and what a body declared `decompress` turns out to be.

use std::io;

use bzip2::read::MultiBzDecoder;
use flate2::read::MultiGzDecoder;
use lzma_rust2::XzReader;
use ruzstd::decoding::errors::{FrameDecoderError, ReadFrameHeaderError};
use ruzstd::decoding::{BlockDecodingStrategy, FrameDecoder};
use thiserror::Error;

use super::detect::{self, Format};

/// How a stream is compressed.
#[derive(Debug, Clone, Copy)]
pub(super) enum Compression {
    None,
    Gzip,
    Bzip2,
    Xz,
    Zstd,
}

impl Compression {
    /// `reader`, decompressed. Concatenated streams are read as one.
    pub(super) fn decoder<'r>(self, reader: impl io::Read + 'r) -> Box<dyn io::Read + 'r> {
        match self {
            Self::None => Box::new(reader),
            Self::Gzip => Box::new(MultiGzDecoder::new(reader)),
            Self::Bzip2 => Box::new(MultiBzDecoder::new(reader)),
            // Unlike the gzip and bzip2 decoders, these two read their input unbuffered.
            Self::Xz => Box::new(XzReader::new(io::BufReader::new(reader), true)),
            Self::Zstd => Box::new(ZstdFrames::new(io::BufReader::new(reader))),
        }
    }

    /// A tar archive compressed this way, in the words a diagnostic uses.
    fn tar(self) -> &'static str {
        match self {
            Self::None => "a tar archive",
            Self::Gzip => "a gzip-compressed tar archive",
            Self::Bzip2 => "a bzip2-compressed tar archive",
            Self::Xz => "an xz-compressed tar archive",
            Self::Zstd => "a zstd-compressed tar archive",
        }
    }
}

/// A zstd stream of any number of frames, decoded as one. Skippable frames are passed over,
/// and each frame's content checksum, where it carries one, is verified.
struct ZstdFrames<R> {
    source: R,
    decoder: FrameDecoder,
    /// Whether `decoder` holds a frame not yet read to its end.
    in_frame: bool,
}

impl<R: io::Read> ZstdFrames<R> {
    fn new(source: R) -> Self {
        Self {
            source,
            decoder: FrameDecoder::new(),
            in_frame: false,
        }
    }

    /// Begin the next frame, passing over skippable ones; `false` at the end of the stream.
    fn next_frame(&mut self) -> io::Result<bool> {
        loop {
            let Some(first) = io::Read::bytes(&mut self.source).next().transpose()? else {
                return Ok(false);
            };
            let first = [first];
            match self
                .decoder
                .reset(io::Read::chain(&first[..], &mut self.source))
            {
                Ok(()) => {
                    self.in_frame = true;
                    return Ok(true);
                }
                Err(FrameDecoderError::ReadFrameHeaderError(ReadFrameHeaderError::SkipFrame {
                    length,
                    ..
                })) => {
                    let length = u64::from(length);
                    let skipped = io::copy(
                        &mut io::Read::take(&mut self.source, length),
                        &mut io::sink(),
                    )?;
                    if skipped != length {
                        return Err(io::Error::new(
                            io::ErrorKind::UnexpectedEof,
                            "a skippable zstd frame is cut short",
                        ));
                    }
                }
                Err(error) => return Err(io::Error::new(io::ErrorKind::InvalidData, error)),
            }
        }
    }

    /// Refuse a finished frame whose content does not match the checksum it carries.
    fn verify_checksum(&self) -> io::Result<()> {
        match self.decoder.get_checksum_from_data() {
            Some(declared) if Some(declared) != self.decoder.get_calculated_checksum() => {
                Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "a zstd frame does not match its checksum",
                ))
            }
            _ => Ok(()),
        }
    }
}

impl<R: io::Read> io::Read for ZstdFrames<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        loop {
            if !self.in_frame && !self.next_frame()? {
                return Ok(0);
            }
            while self.decoder.can_collect() == 0 && !self.decoder.is_finished() {
                self.decoder
                    .decode_blocks(&mut self.source, BlockDecodingStrategy::UptoBlocks(1))
                    .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
            }
            let read = io::Read::read(&mut self.decoder, buf)?;
            if read > 0 {
                return Ok(read);
            }
            // Finished, and read to its end.
            self.verify_checksum()?;
            self.in_frame = false;
        }
    }
}

/// Why a body declared `decompress` was not decompressed.
#[derive(Debug, Error)]
pub(crate) enum DecompressError {
    /// A body that is not a compressed file, named where it is recognizable.
    #[error("is {saw}, and `decompress` reads a file compressed with gzip, bzip2, xz, or zstd")]
    NotCompressed { saw: &'static str },

    /// An archive, which `fetch-archive` unpacks rather than `decompress` reading it whole.
    #[error("is {saw}, which `fetch-archive` unpacks")]
    Archive { saw: &'static str },

    /// A compressed stream that could not be read to its end.
    #[error("could not be decompressed: {source}")]
    Unreadable { source: io::Error },
}

/// How the body beginning with `head` is compressed, or why it is not a compressed file.
pub(super) fn compression_of(head: &[u8]) -> Result<Compression, DecompressError> {
    match detect::identify(head) {
        Ok(Format::Tar(Compression::None)) => Err(DecompressError::Archive {
            saw: Compression::None.tar(),
        }),
        // Whether a compressed body holds a tar is known only once it is decompressed.
        Ok(Format::Tar(compression)) => Ok(compression),
        Ok(Format::Zip) => Err(DecompressError::Archive {
            saw: "a zip archive",
        }),
        Err(_) => Err(DecompressError::NotCompressed {
            saw: detect::looks_like(head).unwrap_or("not compressed"),
        }),
    }
}

/// Refuse a decompressed body whose first block, `head`, is a tar header.
pub(super) fn not_a_tar(head: &[u8], compression: Compression) -> Result<(), DecompressError> {
    if detect::is_tar_header(head) {
        Err(DecompressError::Archive {
            saw: compression.tar(),
        })
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Read as _, Write as _};

    use super::*;

    #[test]
    fn a_gzip_bzip2_xz_or_zstd_body_is_a_compressed_file() {
        for (body, expected) in [
            (&b"\x1f\x8b\x08"[..], "Gzip"),
            (b"BZh91AY&SY", "Bzip2"),
            (b"\xfd7zXZ\x00", "Xz"),
            (b"\x28\xb5\x2f\xfd", "Zstd"),
        ] {
            let compression = compression_of(body).expect("a compressed file");
            assert_eq!(format!("{compression:?}"), expected);
        }
        for (body, said) in [
            (&b"#!/bin/sh\n"[..], "is not compressed,"),
            (b"7z\xbc\xaf\x27\x1c", "is a 7-zip archive,"),
            (
                b"PK\x03\x04",
                "is a zip archive, which `fetch-archive` unpacks",
            ),
        ] {
            let error = compression_of(body).expect_err("not a compressed file");
            assert!(error.to_string().contains(said), "{error}");
        }
    }

    /// `bytes` as one xz stream.
    fn xz(bytes: &[u8]) -> Vec<u8> {
        let mut writer = lzma_rust2::XzWriter::new(Vec::new(), lzma_rust2::XzOptions::default())
            .expect("an xz writer");
        writer.write_all(bytes).expect("an xz stream");
        writer.finish().expect("a finished xz stream")
    }

    /// `bytes` as one zstd frame, which carries a content checksum.
    fn zstd(bytes: &[u8]) -> Vec<u8> {
        ruzstd::encoding::compress_to_vec(bytes, ruzstd::encoding::CompressionLevel::Fastest)
    }

    /// A skippable zstd frame holding `length` bytes.
    fn skippable(length: u8) -> Vec<u8> {
        let mut frame = vec![0x5e, 0x2a, 0x4d, 0x18, length, 0, 0, 0];
        frame.resize(frame.len() + usize::from(length), 0xaa);
        frame
    }

    /// What `body` decodes to, read in small pieces to cross frame boundaries mid-read.
    fn decoded(compression: Compression, body: &[u8]) -> io::Result<Vec<u8>> {
        let mut decoder = compression.decoder(body);
        let mut out = Vec::new();
        let mut piece = [0u8; 7];
        loop {
            let read = decoder.read(&mut piece)?;
            if read == 0 {
                return Ok(out);
            }
            out.extend_from_slice(&piece[..read]);
        }
    }

    #[test]
    fn concatenated_xz_streams_are_read_as_one() {
        let mut body = xz(b"first half, ");
        // Stream padding between streams is a multiple of four zero bytes.
        body.extend([0; 4]);
        body.extend(xz(b"second half"));

        assert_eq!(
            decoded(Compression::Xz, &body).expect("both streams"),
            b"first half, second half"
        );
    }

    #[test]
    fn concatenated_zstd_frames_are_read_as_one_passing_over_skippable_ones() {
        let first = "one ".repeat(1000);
        let mut body = zstd(first.as_bytes());
        body.extend(skippable(5));
        body.extend(zstd(b"two"));
        body.extend(skippable(0));

        assert_eq!(
            decoded(Compression::Zstd, &body).expect("every frame"),
            format!("{first}two").as_bytes()
        );
    }

    #[test]
    fn a_zstd_frame_that_does_not_match_its_checksum_is_refused() {
        let mut body = zstd(b"content");
        let last = body.len() - 1;
        body[last] ^= 0xff;

        let error = decoded(Compression::Zstd, &body).expect_err("a checksum mismatch");
        assert!(error.to_string().contains("checksum"), "{error}");
    }

    #[test]
    fn a_stream_cut_short_or_followed_by_garbage_is_refused() {
        for compression in [Compression::Xz, Compression::Zstd] {
            let whole = match compression {
                Compression::Xz => xz(b"content"),
                _ => zstd(b"content"),
            };
            decoded(compression, &whole[..whole.len() - 2]).expect_err("cut short");
            let mut trailed = whole.clone();
            trailed.extend(b"garbage");
            decoded(compression, &trailed).expect_err("followed by garbage");
        }
        decoded(Compression::Zstd, &skippable(5)[..10]).expect_err("a skippable frame cut short");
    }
}
