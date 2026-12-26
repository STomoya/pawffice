use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};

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
    input_bytes: u64,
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
            input_bytes,
            unzipped_bytes_left: limits.total_unzipped_bytes,
            xml_part_bytes: limits.xml_part_bytes,
        })
    }

    /// Unzips an XML part. An error means that the part should be skipped.
    ///
    /// `name` has no leading slash. Every call counts towards the limit for all parts together, so
    /// keep the result of a part that is needed again.
    pub fn read_xml(&mut self, name: &str) -> Result<String, Warning> {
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

        let compressed_bytes = entry.compressed_size().min(self.input_bytes);
        let limit = self.xml_part_bytes.min(self.unzipped_bytes_left);
        let mut content = Vec::new();
        let result = entry
            .as_ref()
            .with_reader(&mut self.reader, ZipReadOptions::new())
            .and_then(|file| {
                let mut file = file.take(limit.saturating_add(1));
                Ok(file.read_to_end(&mut content)?)
            });

        // The sizes in the header can lie, so count what came out. Compressed data can also take
        // long to read and yield nothing, so it counts when there is more of it.
        let unzipped_bytes = content.len() as u64;
        self.unzipped_bytes_left = self
            .unzipped_bytes_left
            .saturating_sub(unzipped_bytes.max(compressed_bytes));

        if unzipped_bytes > self.xml_part_bytes {
            let message = format!("the part has more than {} bytes", self.xml_part_bytes);
            return Err(warning(WarningCode::PartTooLarge, message));
        }
        if unzipped_bytes > limit {
            return Err(total_exceeded());
        }
        if let Err(error) = result {
            let message = format!("cannot unzip the part: {error}");
            return Err(warning(WarningCode::PartUnreadable, message));
        }

        let mut text = String::from_utf8(content).map_err(|_| {
            let message = "the part is not UTF-8".to_owned();
            warning(WarningCode::XmlMalformed, message)
        })?;
        if text.starts_with('\u{feff}') {
            text.remove(0);
        }
        Ok(text)
    }
}

fn invalid_zip(error: ZipError) -> Error {
    Error::InvalidZip(error.to_string())
}

/// Office stores a password-protected file as a stream in an OLE container. The formats from before
/// 2007 are OLE containers too, but have no such stream.
fn is_encrypted(reader: &mut (impl Read + Seek)) -> std::io::Result<bool> {
    reader.seek(SeekFrom::Start(0))?;
    let mut data = Vec::new();
    reader
        .by_ref()
        .take(OLE_MAGIC.len() as u64)
        .read_to_end(&mut data)?;
    if data != OLE_MAGIC {
        return Ok(false);
    }
    reader.read_to_end(&mut data)?;
    let stream_name: Vec<u8> = "EncryptedPackage"
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    Ok(data
        .windows(stream_name.len())
        .any(|window| window == stream_name))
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
        let data = zip(&[("a", &[b' '; 60]), ("b", &[b' '; 40]), ("c", b" ")]);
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
}
