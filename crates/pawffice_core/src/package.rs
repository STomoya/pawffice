use std::collections::HashMap;
use std::io::{self, Read, Seek, SeekFrom};

use sha2::{Digest, Sha256};
use zip::ZipReadOptions;
use zip::read::{Config, OwnedZipFileEntry};
use zip::result::ZipError;
use zip::unstable::read::ZipIterable;

use crate::{Error, Limits, Warning, WarningCode};

const OLE_MAGIC: &[u8] = b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1";

/// The ZIP container of an Office file.
pub struct Package<R> {
    reader: R,
    /// Never iterated, so its order cannot reach the output.
    entries: HashMap<String, OwnedZipFileEntry>,
    unzipped_bytes_left: u64,
    xml_part_bytes: u64,
}

impl<R: Read + Seek> Package<R> {
    pub fn open(mut reader: R, limits: &Limits) -> Result<Self, Error> {
        let input_bytes = reader.seek(SeekFrom::End(0))?;
        if input_bytes > limits.input_bytes {
            return Err(Error::InputTooLarge {
                size: input_bytes,
                limit: limits.input_bytes,
            });
        }
        if is_encrypted(&mut reader)? {
            return Err(Error::Encrypted);
        }

        // `ZipArchive` would load every entry before they could be counted.
        let mut directory =
            ZipIterable::try_new(&mut reader, Config::default()).map_err(invalid_zip)?;
        if directory.len() > limits.zip_entries {
            return Err(Error::TooManyEntries {
                count: directory.len(),
                limit: limits.zip_entries,
            });
        }
        let mut entries = HashMap::new();
        for entry in directory.files().map_err(invalid_zip)? {
            let entry = entry.map_err(invalid_zip)?;
            let name = String::from_utf8_lossy(entry.name_raw()).into_owned();
            entries.insert(name, entry.into());
        }

        Ok(Self {
            reader,
            entries,
            unzipped_bytes_left: limits.total_unzipped_bytes,
            xml_part_bytes: limits.xml_part_bytes,
        })
    }

    /// Unzips an XML part. An error means that the part should be skipped.
    ///
    /// `name` has no leading slash. Every call counts towards the limit for all parts together, so
    /// keep the result of a part that is needed again.
    pub fn read_xml(&mut self, name: &str) -> Result<String, Warning> {
        let mut content = Vec::new();
        self.unzip(name, self.xml_part_bytes, |bytes| {
            content.extend_from_slice(bytes)
        })?;
        let mut text = String::from_utf8(content).map_err(|_| Warning {
            code: WarningCode::XmlMalformed,
            message: "the part is not UTF-8".to_owned(),
            part: Some(name.to_owned()),
        })?;
        if text.starts_with('\u{feff}') {
            text.remove(0);
        }
        Ok(text)
    }

    /// SHA-256 of a part of any type, in lowercase hex. The part is never in memory as a whole, so
    /// only the limit for all parts together applies.
    pub fn hash(&mut self, name: &str) -> Result<String, Warning> {
        let mut hash = Sha256::new();
        self.unzip(name, u64::MAX, |bytes| hash.update(bytes))?;
        let hash = hash.finalize();
        Ok(hash.iter().map(|byte| format!("{byte:02x}")).collect())
    }

    fn unzip(
        &mut self,
        name: &str,
        part_bytes: u64,
        mut use_bytes: impl FnMut(&[u8]),
    ) -> Result<(), Warning> {
        let warning = |code, message| Warning {
            code,
            message,
            part: Some(name.to_owned()),
        };
        let total_exceeded = || {
            let message = "skipped, because the file unzips to more than the limit".to_owned();
            warning(WarningCode::TotalSizeExceeded, message)
        };

        let Some(entry) = self.entries.get(name) else {
            let message = "the part is not in the file".to_owned();
            return Err(warning(WarningCode::PartMissing, message));
        };
        if self.unzipped_bytes_left == 0 {
            return Err(total_exceeded());
        }

        let limit = part_bytes.min(self.unzipped_bytes_left);
        let mut unzipped_bytes = 0;
        let mut reader = CountingReader {
            inner: &mut self.reader,
            bytes_since_seek: 0,
        };
        let result = entry
            .as_ref()
            .with_reader(&mut reader, ZipReadOptions::new())
            .and_then(|file| {
                let mut file = file.take(limit.saturating_add(1));
                let mut buffer = [0; 8 * 1024];
                loop {
                    let count = match file.read(&mut buffer) {
                        Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                        count => count?,
                    };
                    match buffer.get(..count) {
                        Some(bytes) if count > 0 => use_bytes(bytes),
                        _ => return Ok(()),
                    }
                    unzipped_bytes += count as u64;
                }
            });

        // The sizes in the header can lie, so count what came out. Compressed data can also take
        // long to read and yield nothing, so it counts when more of it was read.
        self.unzipped_bytes_left = self
            .unzipped_bytes_left
            .saturating_sub(unzipped_bytes.max(reader.bytes_since_seek));

        if unzipped_bytes > part_bytes {
            let message = format!("the part has more than {part_bytes} bytes");
            return Err(warning(WarningCode::PartTooLarge, message));
        }
        if unzipped_bytes > limit {
            return Err(total_exceeded());
        }
        result.map_err(|error| {
            let message = format!("cannot unzip the part: {error}");
            warning(WarningCode::PartUnreadable, message)
        })
    }
}

/// zip seeks to the content of a part right before it reads it, so this counts only the content.
struct CountingReader<R> {
    inner: R,
    bytes_since_seek: u64,
}

impl<R: Read> Read for CountingReader<R> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let count = self.inner.read(buffer)?;
        self.bytes_since_seek = self.bytes_since_seek.saturating_add(count as u64);
        Ok(count)
    }
}

impl<R: Seek> Seek for CountingReader<R> {
    fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
        self.bytes_since_seek = 0;
        self.inner.seek(position)
    }
}

fn invalid_zip(error: ZipError) -> Error {
    Error::InvalidZip(error.to_string())
}

/// Office stores a password-protected file as a stream in an OLE container. The formats from before
/// 2007 are OLE containers too, but have no such stream.
fn is_encrypted(reader: &mut (impl Read + Seek)) -> io::Result<bool> {
    const CHUNK_BYTES: u64 = 8 * 1024;

    reader.seek(SeekFrom::Start(0))?;
    let mut data = Vec::new();
    reader
        .by_ref()
        .take(OLE_MAGIC.len() as u64)
        .read_to_end(&mut data)?;
    if data != OLE_MAGIC {
        return Ok(false);
    }
    let stream_name: Vec<u8> = "EncryptedPackage"
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    while reader.by_ref().take(CHUNK_BYTES).read_to_end(&mut data)? > 0 {
        if data
            .windows(stream_name.len())
            .any(|window| window == stream_name)
        {
            return Ok(true);
        }
        // The name can continue in the next chunk.
        data.drain(..data.len().saturating_sub(stream_name.len()));
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    use std::io::{Cursor, Write};

    use zip::write::SimpleFileOptions;
    use zip::{CompressionMethod, ZipWriter};

    use super::*;
    use crate::WarningCode;

    fn zip_with(method: CompressionMethod, parts: &[(&str, &[u8])]) -> Vec<u8> {
        let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
        for (name, content) in parts {
            let options = SimpleFileOptions::default().compression_method(method);
            writer.start_file(*name, options).unwrap();
            writer.write_all(content).unwrap();
        }
        writer.finish().unwrap().into_inner()
    }

    fn zip(parts: &[(&str, &[u8])]) -> Vec<u8> {
        zip_with(CompressionMethod::Deflated, parts)
    }

    fn open(data: &[u8], limits: &Limits) -> Result<Package<Cursor<Vec<u8>>>, Error> {
        Package::open(Cursor::new(data.to_vec()), limits)
    }

    /// Replaces every occurrence, and checks that there are as many as expected.
    fn patch(data: &mut [u8], from: &[u8], to: &[u8], count: usize) {
        assert_eq!(from.len(), to.len());
        let mut found = 0;
        for start in 0..=data.len() - from.len() {
            if data[start..].starts_with(from) {
                data[start..start + to.len()].copy_from_slice(to);
                found += 1;
            }
        }
        assert_eq!(found, count);
    }

    #[test]
    fn reads_parts_by_name() {
        let data = zip(&[("a.xml", b"<a/>"), ("ppt/b.xml", "<b>図</b>".as_bytes())]);
        let mut package = open(&data, &Limits::default()).unwrap();
        assert_eq!(package.read_xml("ppt/b.xml").unwrap(), "<b>図</b>");
        assert_eq!(package.read_xml("a.xml").unwrap(), "<a/>");
        assert_eq!(package.read_xml("a.xml").unwrap(), "<a/>");
    }

    #[test]
    fn strips_the_byte_order_mark() {
        let data = zip(&[("a.xml", b"\xef\xbb\xbf<a/>")]);
        let mut package = open(&data, &Limits::default()).unwrap();
        assert_eq!(package.read_xml("a.xml").unwrap(), "<a/>");
    }

    #[test]
    fn input_size_limit() {
        let data = zip(&[("a.xml", b"<a/>")]);
        let size = data.len() as u64;
        let at = |input_bytes| Limits {
            input_bytes,
            ..Limits::default()
        };
        assert!(open(&data, &at(size)).is_ok());
        assert!(matches!(
            open(&data, &at(size - 1)),
            Err(Error::InputTooLarge { size: s, limit }) if s == size && limit == size - 1
        ));
    }

    #[test]
    fn entry_count_limit() {
        let data = zip(&[("a", b""), ("b", b""), ("c", b"")]);
        let at = |zip_entries| Limits {
            zip_entries,
            ..Limits::default()
        };
        assert!(open(&data, &at(3)).is_ok());
        assert!(matches!(
            open(&data, &at(2)),
            Err(Error::TooManyEntries { count: 3, limit: 2 })
        ));
    }

    #[test]
    fn part_size_limit_skips_only_that_part() {
        let data = zip(&[("big.xml", &[b' '; 101]), ("ok.xml", &[b' '; 100])]);
        let limits = Limits {
            xml_part_bytes: 100,
            ..Limits::default()
        };
        let mut package = open(&data, &limits).unwrap();
        let warning = package.read_xml("big.xml").unwrap_err();
        assert_eq!(warning.code, WarningCode::PartTooLarge);
        assert_eq!(warning.part.as_deref(), Some("big.xml"));
        assert_eq!(package.read_xml("ok.xml").unwrap().len(), 100);
    }

    #[test]
    fn sizes_in_the_header_are_not_trusted() {
        let limits = Limits {
            xml_part_bytes: 100,
            ..Limits::default()
        };
        let read_declared_as = |size: usize, declared: u32| {
            let mut data = zip(&[("a", &b" ".repeat(size))]);
            let size = u32::try_from(size).unwrap();
            patch(&mut data, &size.to_le_bytes(), &declared.to_le_bytes(), 2);
            open(&data, &limits).unwrap().read_xml("a")
        };
        let warning = read_declared_as(1000, 77).unwrap_err();
        assert_eq!(warning.code, WarningCode::PartUnreadable);
        assert_eq!(read_declared_as(77, 1000).unwrap().len(), 77);
    }

    #[test]
    fn total_size_limit_stops_reading() {
        let data = zip_with(
            CompressionMethod::Stored,
            &[("a", &[b' '; 60]), ("b", &[b' '; 40]), ("c", b" ")],
        );
        let limits = Limits {
            total_unzipped_bytes: 100,
            ..Limits::default()
        };
        let mut package = open(&data, &limits).unwrap();
        assert!(package.read_xml("a").is_ok());
        assert!(package.read_xml("b").is_ok());
        let warning = package.read_xml("c").unwrap_err();
        assert_eq!(warning.code, WarningCode::TotalSizeExceeded);
        assert_eq!(warning.part.as_deref(), Some("c"));
    }

    #[test]
    fn total_size_limit_applies_within_a_part() {
        let data = zip(&[("a", &[b' '; 101]), ("b", b" ")]);
        let limits = Limits {
            total_unzipped_bytes: 100,
            ..Limits::default()
        };
        let mut package = open(&data, &limits).unwrap();
        for part in ["a", "b"] {
            let warning = package.read_xml(part).unwrap_err();
            assert_eq!(warning.code, WarningCode::TotalSizeExceeded);
        }
    }

    /// Deflate can hold any number of empty blocks, which take time to read but yield nothing.
    #[test]
    fn total_size_limit_counts_compressed_bytes_that_yield_nothing() {
        let mut blocks = b"\x00\x00\x00\xff\xff".repeat(200);
        blocks.extend(b"\x01\x00\x00\xff\xff");
        let mut data = zip_with(CompressionMethod::Stored, &[("a", &blocks), ("b", b"")]);
        let size = u32::try_from(blocks.len()).unwrap().to_le_bytes();
        // Turns the stored entry into a deflated one: method 8, no content, CRC 0.
        let crc = flate2::Crc::new();
        let mut filled = flate2::Crc::new();
        filled.update(&blocks);
        let old = [&filled.sum().to_le_bytes()[..], &size, &size].concat();
        let new = [&crc.sum().to_le_bytes()[..], &size, &[0; 4]].concat();
        patch(&mut data, &old, &new, 2);
        for (signature, offset) in [(b"PK\x03\x04", 8), (b"PK\x01\x02", 10)] {
            let start = data.windows(4).position(|w| w == signature).unwrap();
            data[start + offset] = 8;
        }

        assert_eq!(
            open(&data, &Limits::default())
                .unwrap()
                .read_xml("a")
                .unwrap(),
            ""
        );
        let limits = Limits {
            total_unzipped_bytes: 1000,
            ..Limits::default()
        };
        let mut package = open(&data, &limits).unwrap();
        assert!(package.read_xml("a").is_ok());
        let warning = package.read_xml("b").unwrap_err();
        assert_eq!(warning.code, WarningCode::TotalSizeExceeded);
    }

    #[test]
    fn a_skipped_part_only_uses_up_what_was_read_of_it() {
        let big = vec![b' '; 1_000_000];
        let data = zip_with(CompressionMethod::Stored, &[("big", &big), ("ok", b"<a/>")]);
        let limits = Limits {
            xml_part_bytes: 100,
            total_unzipped_bytes: 100_000,
            ..Limits::default()
        };
        let mut package = open(&data, &limits).unwrap();
        let warning = package.read_xml("big").unwrap_err();
        assert_eq!(warning.code, WarningCode::PartTooLarge);
        assert_eq!(package.read_xml("ok").unwrap(), "<a/>");
    }

    #[test]
    fn hashes_a_part_of_any_type() {
        let large = vec![b'a'; 1_000_000];
        let data = zip_with(
            CompressionMethod::Stored,
            &[
                ("abc", b"abc"),
                ("large", &large),
                ("empty", b""),
                ("x", b"\xff"),
            ],
        );
        let limits = Limits {
            xml_part_bytes: 10,
            total_unzipped_bytes: 1_000_010,
            ..Limits::default()
        };
        let mut package = open(&data, &limits).unwrap();
        // The examples of the standard, FIPS 180.
        for (name, expected) in [
            (
                "abc",
                "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
            ),
            (
                "large",
                "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0",
            ),
            (
                "empty",
                "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
            ),
        ] {
            assert_eq!(package.hash(name).unwrap(), expected);
        }
        assert_eq!(
            package.hash("none").unwrap_err().code,
            WarningCode::PartMissing
        );
        // 7 bytes are left.
        assert!(package.hash("abc").is_ok());
        assert!(package.hash("abc").is_ok());
        let warning = package.hash("abc").unwrap_err();
        assert_eq!(warning.code, WarningCode::TotalSizeExceeded);
        assert_eq!(
            package.read_xml("abc").unwrap_err().code,
            WarningCode::TotalSizeExceeded
        );
    }

    #[test]
    fn missing_part() {
        let mut package = open(&zip(&[("a", b"")]), &Limits::default()).unwrap();
        let warning = package.read_xml("b").unwrap_err();
        assert_eq!(warning.code, WarningCode::PartMissing);
        assert_eq!(warning.part.as_deref(), Some("b"));
    }

    #[test]
    fn damaged_part_leaves_the_others_readable() {
        let mut data = zip_with(
            CompressionMethod::Stored,
            &[("a", b"<aaaa/>"), ("b", b"<b/>")],
        );
        patch(&mut data, b"<aaaa/>", b"<aaXa/>", 1);
        let mut package = open(&data, &Limits::default()).unwrap();
        let warning = package.read_xml("a").unwrap_err();
        assert_eq!(warning.code, WarningCode::PartUnreadable);
        assert_eq!(package.read_xml("b").unwrap(), "<b/>");
    }

    #[test]
    fn part_that_is_not_utf8() {
        let mut package = open(&zip(&[("a", b"<a>\xff</a>")]), &Limits::default()).unwrap();
        let warning = package.read_xml("a").unwrap_err();
        assert_eq!(warning.code, WarningCode::XmlMalformed);
    }

    #[test]
    fn not_a_zip() {
        for data in [&b""[..], b"PK", b"hello, this is not a ZIP file at all"] {
            assert!(matches!(
                open(data, &Limits::default()),
                Err(Error::InvalidZip(_))
            ));
        }
    }

    #[test]
    fn damaged_directory() {
        let mut data = zip(&[("a", b""), ("b", b"")]);
        let second = data.windows(4).rposition(|w| w == b"PK\x01\x02").unwrap();
        data[second] = b'X';
        assert!(matches!(
            open(&data, &Limits::default()),
            Err(Error::InvalidZip(_))
        ));
    }

    #[test]
    fn tells_password_protected_files_from_other_ole_files() {
        let mut ole = b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1".to_vec();
        ole.resize(2048, 0);
        assert!(matches!(
            open(&ole, &Limits::default()),
            Err(Error::InvalidZip(_))
        ));
        ole.extend("EncryptedPackage".encode_utf16().flat_map(u16::to_le_bytes));
        assert!(matches!(
            open(&ole, &Limits::default()),
            Err(Error::Encrypted)
        ));
    }

    #[test]
    fn a_zip_that_mentions_encrypted_package_is_not_encrypted() {
        let name: Vec<u8> = "EncryptedPackage"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        let data = zip_with(CompressionMethod::Stored, &[("a", &name)]);
        assert!(open(&data, &Limits::default()).is_ok());
    }

    /// The search reads the file in chunks, and the name can lie across two of them.
    #[test]
    fn finds_the_encrypted_stream_anywhere_without_reading_on() {
        let name: Vec<u8> = "EncryptedPackage"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        for start in (8160..8210).chain([8, 99_968]) {
            let mut ole = OLE_MAGIC.to_vec();
            ole.resize(100_000, 0);
            ole[start..start + name.len()].copy_from_slice(&name);
            let mut reader = Cursor::new(ole);
            assert!(is_encrypted(&mut reader).unwrap(), "{start}");
            assert!(reader.position() < start as u64 + 20_000, "{start}");
        }
    }
}
