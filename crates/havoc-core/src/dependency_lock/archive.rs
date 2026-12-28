//! Strict single-disk ZIP subset. Require a contiguous sequence of local
//! records in directory order. Never allocate from a ZIP length before bounds checks.
use super::{
    CapturedInputs,
    LockError::{self, Archive},
    bundle::{ExpectedFile, validate_inventory},
};
use flate2::{Decompress, FlushDecompress, Status};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

fn field<const N: usize>(bytes: &[u8], pos: usize) -> Result<[u8; N], LockError> {
    bytes
        .get(pos..pos + N)
        .and_then(|b| b.try_into().ok())
        .ok_or(Archive)
}
fn short(bytes: &[u8], pos: usize) -> Result<usize, LockError> {
    Ok(u16::from_le_bytes(field(bytes, pos)?) as usize)
}
fn long(bytes: &[u8], pos: usize) -> Result<usize, LockError> {
    Ok(u32::from_le_bytes(field(bytes, pos)?) as usize)
}

impl CapturedInputs {
    pub(crate) fn inventory(
        &self,
        cancelled: impl Fn() -> bool,
    ) -> Result<BTreeMap<String, ExpectedFile>, LockError> {
        let mut files = BTreeMap::new();
        let mut remaining = super::MAX_BUNDLE;
        for wheel in self.lock.wheels.values() {
            let bytes = self
                .artifacts
                .get(&wheel.filename)
                .ok_or(Archive)?
                .as_slice();
            let end = bytes.len().checked_sub(22).ok_or(Archive)?;
            let footer = &bytes[end..];
            let count = short(footer, 10)?;
            let mut directory = long(footer, 16)?;
            if long(footer, 0)? != 0x06054b50
                || long(footer, 4)? != 0
                || short(footer, 20)? != 0
                || count != short(footer, 8)?
                || !(1..=512).contains(&count)
                || directory + long(footer, 12)? != end
            {
                return Err(Archive);
            }
            let mut local = bytes.get(..directory).ok_or(Archive)?;
            let info = format!(
                "{}-{}.dist-info",
                wheel.name.replace('-', "_"),
                wheel.version
            );
            let mut required = ["METADATA", "WHEEL", "RECORD"]
                .map(|leaf| format!("{info}/{leaf}"))
                .into_iter()
                .collect::<std::collections::BTreeSet<_>>();
            for _ in 0..count {
                if cancelled() {
                    return Err(LockError::Cancelled);
                }
                let entry = bytes.get(directory..end).ok_or(Archive)?;
                let size = long(entry, 24)?;
                let packed = long(entry, 20)?;
                let len = short(entry, 28)?;
                let mode = short(entry, 40)? & 0o170000;
                if long(entry, 0)? != 0x02014b50
                    || long(local, 0)? != 0x04034b50
                    || long(entry, 42)? != long(footer, 16)? - local.len()
                    || short(entry, 8)? & !0x800 != 0
                    || short(entry, 34)? != 0
                    || !matches!(mode, 0 | 0o100000)
                    || short(entry, 38)? & 0x410 != 0
                    || field::<24>(entry, 6)? != field::<24>(local, 4)?
                    || short(entry, 30)? != 0
                    || short(local, 28)? != 0
                    || len > 512
                    || size > super::MAX_WHEEL
                    || size > remaining
                    || files.len() >= 2048
                {
                    return Err(Archive);
                }
                let name = entry.get(46..46 + len).ok_or(Archive)?;
                let path = std::str::from_utf8(name).map_err(|_| Archive)?;
                if local.get(30..30 + len) != Some(name)
                    || path.ends_with('/')
                    || path.split('/').any(|part| {
                        part.to_ascii_lowercase().ends_with(".dist-info") && part != info
                    })
                    || (required.remove(path) && size > 128 * 1024)
                {
                    return Err(Archive);
                }
                let data = local.get(30 + len..30 + len + packed).ok_or(Archive)?;
                let mut expanded;
                let raw = match short(entry, 10)? {
                    0 if packed == size => data,
                    8 => {
                        expanded = vec![0; size + 1];
                        let mut decoder = Decompress::new(false);
                        if decoder
                            .decompress(data, &mut expanded, FlushDecompress::Finish)
                            .map_err(|_| Archive)?
                            != Status::StreamEnd
                            || decoder.total_in() != packed as u64
                            || decoder.total_out() != size as u64
                        {
                            return Err(Archive);
                        }
                        &expanded[..size]
                    }
                    _ => return Err(Archive),
                };
                if crc32fast::hash(raw) as usize != long(entry, 16)?
                    || files
                        .insert(
                            path.to_owned(),
                            ExpectedFile {
                                size: size as u64,
                                sha256: Sha256::digest(raw).into(),
                            },
                        )
                        .is_some()
                {
                    return Err(Archive);
                }
                remaining -= size;
                local = &local[30 + len + packed..];
                directory += 46 + len + short(entry, 32)?;
            }
            if !required.is_empty() || directory != end || !local.is_empty() {
                return Err(Archive);
            }
        }
        validate_inventory(&files).map_err(|_| Archive)?;
        Ok(files)
    }
}
