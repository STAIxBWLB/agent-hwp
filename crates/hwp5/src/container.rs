//! CFB container wrapper.
//!
//! Opens an HWP 5.0 file, validates FileHeader, then lists, reads and (record streams only)
//! decompresses streams.

use std::fs::File;
use std::io::Read;
use std::path::Path;

use crate::codec;
use crate::error::{Hwp5Error, Result};
use crate::file_header::{FILE_HEADER_SIZE, FileHeader};

/// Stream metadata (for `hwp info`).
#[derive(Debug, Clone)]
pub struct StreamInfo {
    /// Path inside the CFB, such as `/BodyText/Section0`.
    pub path: String,
    pub size: u64,
}

pub struct Hwp5Container {
    cfb: cfb::CompoundFile<File>,
    header: FileHeader,
}

impl Hwp5Container {
    /// Opens the file and validates FileHeader.
    ///
    /// [`Hwp5Error::NotHwp5`] if it is not a CFB or has no FileHeader stream.
    pub fn open(path: &Path) -> Result<Self> {
        let file = File::open(path)?;
        let mut cfb = cfb::CompoundFile::open(file).map_err(|_| Hwp5Error::NotHwp5)?;
        let entry = cfb.entry("/FileHeader").map_err(|_| Hwp5Error::NotHwp5)?;
        if !entry.is_stream() {
            return Err(Hwp5Error::NotHwp5);
        }
        if entry.len() != FILE_HEADER_SIZE as u64 {
            return Err(Hwp5Error::BadFileHeaderSize(
                usize::try_from(entry.len()).unwrap_or(usize::MAX),
            ));
        }

        // FileHeader is specified as exactly 256 bytes. Check the directory
        // length before allocating and use a fixed buffer so malformed CFB
        // metadata cannot make opening an encrypted file allocate unchecked
        // memory before its password limits apply.
        let mut raw = [0u8; FILE_HEADER_SIZE];
        let mut stream = cfb
            .open_stream("/FileHeader")
            .map_err(|_| Hwp5Error::NotHwp5)?;
        stream.read_exact(&mut raw)?;
        let mut trailing = [0u8; 1];
        if stream.read(&mut trailing)? != 0 {
            return Err(Hwp5Error::BadFileHeaderSize(FILE_HEADER_SIZE + 1));
        }
        let header = FileHeader::parse(&raw)?;
        Ok(Self { cfb, header })
    }

    pub fn file_header(&self) -> &FileHeader {
        &self.header
    }

    /// Lists every stream in path order.
    pub fn list_streams(&self) -> Vec<StreamInfo> {
        let mut v: Vec<StreamInfo> = self
            .cfb
            .walk()
            .filter(|e| e.is_stream())
            .map(|e| StreamInfo {
                // cfb builds Entry::path() with Path::join, so on Windows the separator is `\`.
                // The stream path filters (`/BodyText/Section`) and open_stream expect `/`, so
                // always normalize to it. A CFB entry name cannot contain a separator.
                path: e.path().to_string_lossy().replace('\\', "/"),
                size: e.len(),
            })
            .collect();
        v.sort_by(|a, b| a.path.cmp(&b.path));
        v
    }

    /// Lists every storage in path order, excluding the root storage (`/`).
    ///
    /// Preservation checks must detect removal of empty opaque storages as well
    /// as streams. Paths are used only for private aggregation and never appear
    /// in the public report.
    pub fn list_storages(&self) -> Vec<String> {
        let mut storages: Vec<String> = self
            .cfb
            .walk()
            .filter(|entry| entry.is_storage())
            .map(|entry| entry.path().to_string_lossy().replace('\\', "/"))
            .filter(|path| path != "/")
            .collect();
        storages.sort();
        storages
    }

    /// Certification-oriented stream enumeration. The entry and normalized
    /// name budgets are enforced while walking the CFB directory, before a
    /// caller can clone all paths into a stream cache.
    pub fn list_streams_bounded(
        &self,
        max_streams: usize,
        max_total_name_bytes: u64,
    ) -> Result<Vec<StreamInfo>> {
        let mut streams = Vec::new();
        let mut total_name_bytes = 0u64;
        for entry in self.cfb.walk().filter(|entry| entry.is_stream()) {
            if streams.len() >= max_streams {
                return Err(Hwp5Error::StructureLimitExceeded {
                    resource: "CFB stream count".to_string(),
                    limit: max_streams,
                });
            }
            let path = entry.path().to_string_lossy().replace('\\', "/");
            total_name_bytes =
                total_name_bytes
                    .checked_add(path.len() as u64)
                    .ok_or_else(|| Hwp5Error::ResourceLimitExceeded {
                        resource: "aggregate CFB stream names".to_string(),
                        limit: max_total_name_bytes,
                    })?;
            if total_name_bytes > max_total_name_bytes {
                return Err(Hwp5Error::ResourceLimitExceeded {
                    resource: "aggregate CFB stream names".to_string(),
                    limit: max_total_name_bytes,
                });
            }
            streams.push(StreamInfo {
                path,
                size: entry.len(),
            });
        }
        streams.sort_by(|left, right| left.path.cmp(&right.path));
        Ok(streams)
    }

    /// Body section stream paths (`/BodyText/Section0`, `/BodyText/Section1`, ...).
    pub fn body_sections(&self) -> Vec<String> {
        let mut v: Vec<String> = self
            .list_streams()
            .into_iter()
            .map(|s| s.path)
            .filter(|p| p.starts_with("/BodyText/Section"))
            .collect();
        // Sort by number, so Section10 comes after Section2
        v.sort_by_key(|p| {
            p.trim_start_matches("/BodyText/Section")
                .parse::<u32>()
                .unwrap_or(u32::MAX)
        });
        v
    }

    /// Distribution document body-section stream paths (`/ViewText/Section0`,
    /// `/ViewText/Section1`, …), the ViewText counterpart to [`body_sections`](Self::body_sections)
    /// used when the DISTRIBUTION attribute bit is set (GATE-01).
    pub fn view_text_sections(&self) -> Vec<String> {
        let mut v: Vec<String> = self
            .list_streams()
            .into_iter()
            .map(|s| s.path)
            .filter(|p| p.starts_with("/ViewText/Section"))
            .collect();
        // Keep Section10 after Section2 by sorting on the numeric suffix.
        v.sort_by_key(|p| {
            p.trim_start_matches("/ViewText/Section")
                .parse::<u32>()
                .unwrap_or(u32::MAX)
        });
        v
    }

    /// Reads a stream's bytes as stored, without decompressing them.
    pub fn read_stream_raw(&mut self, path: &str) -> Result<Vec<u8>> {
        let mut stream = self
            .cfb
            .open_stream(path)
            .map_err(|_| Hwp5Error::StreamNotFound(path.to_string()))?;
        let mut buf = Vec::new();
        stream.read_to_end(&mut buf)?;
        Ok(buf)
    }

    /// Reads an uncompressed CFB stream only after its directory-declared size
    /// fits the caller's allocation budget.
    pub fn read_stream_raw_bounded(&mut self, path: &str, limit: u64) -> Result<Vec<u8>> {
        let info = self
            .list_streams()
            .into_iter()
            .find(|info| info.path == path)
            .ok_or_else(|| Hwp5Error::StreamNotFound(path.to_string()))?;
        if info.size > limit {
            return Err(Hwp5Error::ResourceLimitExceeded {
                resource: format!("{path} stored stream"),
                limit,
            });
        }
        let raw = self.read_stream_raw(path)?;
        if raw.len() as u64 > limit {
            return Err(Hwp5Error::ResourceLimitExceeded {
                resource: format!("{path} stored stream"),
                limit,
            });
        }
        Ok(raw)
    }

    /// Reads a record stream (DocInfo/BodyText/Scripts). Inflates raw deflate when FileHeader's
    /// compression flag is set.
    pub fn read_record_stream(&mut self, path: &str) -> Result<Vec<u8>> {
        let raw = self.read_stream_raw(path)?;
        if self.header.is_compressed() && is_record_stream(path) {
            codec::decompress(&raw, path)
        } else {
            Ok(raw)
        }
    }

    /// Certification-oriented record read that bounds both the stored stream and
    /// the raw-deflate output before allocating the semantic record tree.
    pub fn read_record_stream_bounded(&mut self, path: &str, limit: u64) -> Result<Vec<u8>> {
        let raw = self.read_stream_raw_bounded(path, limit)?;
        if self.header.is_compressed() && is_record_stream(path) {
            codec::decompress_bounded(&raw, path, limit)
        } else if raw.len() as u64 > limit {
            Err(Hwp5Error::ResourceLimitExceeded {
                resource: format!("{path} record stream"),
                limit,
            })
        } else {
            Ok(raw)
        }
    }

    /// Body access is refused before parsing when the header reports an
    /// unsupported version, password encryption, certificate encryption,
    /// certificate DRM, DRM or a digital signature (GATE-02). Distribution
    /// documents (DISTRIBUTION attribute bit) are body-readable:
    /// `read_document` decrypts `/ViewText/` before parsing instead of
    /// refusing here (GATE-01). The ordered chain lives on
    /// `FileHeader::check_body_readable` so it can be unit-tested against a
    /// synthetic header, without a CFB container.
    pub fn check_body_readable(&self) -> Result<()> {
        self.header.check_body_readable()
    }
}

/// Whether the compression flag applies to this stream, i.e. it is a record stream.
/// (The flag doesn't apply to FileHeader, PrvText, PrvImage, BinData, the summary and others.)
pub fn is_record_stream(path: &str) -> bool {
    path == "/DocInfo"
        || path.starts_with("/BodyText/")
        || path.starts_with("/ViewText/")
        // Scripts streams are compressed too (measured in genuine samples; see the write
        // asymmetry in document 10 §1).
        || path.starts_with("/Scripts/")
}

/// Replaces the bytes of one stream in the compound file at `path`. Old bytes can remain in free
/// sectors until [`compact_in_place`] runs.
pub fn replace_stream(path: &Path, stream: &str, bytes: &[u8]) -> Result<()> {
    use std::io::Write as _;
    let mut cfb = cfb::open_rw(path)?;
    cfb.create_stream(stream)?.write_all(bytes)?;
    cfb.flush()?;
    Ok(())
}

/// Rewrites the compound file at `path` as a compacted copy: the same storages, streams, CLSIDs,
/// state bits and timestamps, with no free sector left over. An in-place stream rewrite frees the
/// old sectors of a shrunk or replaced stream without clearing them, so bytes the new content no
/// longer holds (an unmasked section, an old preview) stay readable in the file. `ahwp redact`
/// compacts its output so none of them survive.
pub fn compact_in_place(path: &Path) -> Result<()> {
    let compacted = path.with_extension("compact.tmp");
    let result = (|| -> Result<()> {
        let mut source = cfb::CompoundFile::open(File::open(path)?)?;
        let target = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(&compacted)?;
        let copy = source.copy_to(target)?;
        copy.into_inner().sync_all()?;
        drop(source);
        std::fs::rename(&compacted, path)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&compacted);
    }
    result
}

/// Every stream of the container as `(path, bytes)`: the stored bytes and, when they inflate as
/// raw deflate, the inflated bytes too (record streams, compressed BinData). For a final
/// content sweep; each stream is bounded by `limit` before and after inflation.
pub fn all_stream_bytes(path: &Path, limit: u64) -> Result<Vec<(String, Vec<u8>)>> {
    let mut container = cfb::CompoundFile::open(File::open(path)?)?;
    let streams: Vec<(String, u64)> = container
        .walk()
        .filter(|entry| entry.is_stream())
        .map(|entry| {
            (
                entry.path().to_string_lossy().replace('\\', "/"),
                entry.len(),
            )
        })
        .collect();
    let mut out = Vec::new();
    for (name, size) in streams {
        if size > limit {
            return Err(Hwp5Error::ResourceLimitExceeded {
                resource: format!("{name} stored stream"),
                limit,
            });
        }
        let mut raw = Vec::new();
        container.open_stream(&name)?.read_to_end(&mut raw)?;
        if let Ok(inflated) = codec::decompress_bounded(&raw, &name, limit)
            && !inflated.is_empty()
        {
            out.push((name.clone(), inflated));
        }
        out.push((name, raw));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use std::io::Write as _;
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::*;

    fn temporary_hwp(label: &str) -> std::path::PathBuf {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system clock after Unix epoch")
            .as_nanos();
        std::env::temp_dir().join(format!(
            "hwp5-container-{label}-{}-{nonce}.hwp",
            std::process::id()
        ))
    }

    #[test]
    fn oversized_file_header_is_refused_from_its_directory_length() {
        let path = temporary_hwp("oversized-file-header");
        let mut cfb = cfb::create(&path).expect("create test CFB");
        let mut header = cfb
            .create_new_stream("/FileHeader")
            .expect("create FileHeader stream");
        header
            .write_all(&[0u8; FILE_HEADER_SIZE + 1])
            .expect("write oversized FileHeader");
        drop(header);
        cfb.flush().expect("flush test CFB");
        drop(cfb);

        assert!(matches!(
            Hwp5Container::open(&path),
            Err(Hwp5Error::BadFileHeaderSize(size)) if size == FILE_HEADER_SIZE + 1
        ));
        std::fs::remove_file(path).expect("remove test CFB");
    }
}
