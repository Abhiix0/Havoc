use std::{
    collections::BTreeMap,
    fs::{self, OpenOptions},
    io::{self, Read, Write},
    path::Path,
};

use sha2::{Digest, Sha256};

// Wire format: magic, 32-byte approved input identity, then exactly one file
// record per expected path in sorted order. A record is a LE u16 path length,
// path bytes, a LE u64 file length, and raw file bytes. EOF must follow.
const MAGIC: &[u8; 8] = b"HAVDEP01";
const MAX_FILES: usize = 2048;
const MAX_PATH_BYTES: usize = 512;
const MAX_EXPANDED_BYTES: u64 = 32 * 1024 * 1024;
const MAX_FILE_BYTES: u64 = 8 * 1024 * 1024;

pub(crate) fn published_digest(
    directory: &cap_std::fs::Dir,
    input_digest: &str,
) -> Result<String, BundleError> {
    let input = decode_digest(input_digest)?;
    let inventory =
        crate::snapshot::scan(directory, None, false).map_err(|_| BundleError::UnsafePath)?;
    let files = inventory
        .files
        .into_iter()
        .map(|file| {
            let sha256 = decode_digest(&file.sha256)?;
            Ok((
                file.path,
                ExpectedFile {
                    size: file.bytes,
                    sha256,
                },
            ))
        })
        .collect::<Result<BTreeMap<_, _>, BundleError>>()?;
    validate_inventory(&files)?;
    let parents: std::collections::BTreeSet<_> = files
        .keys()
        .flat_map(|path| path.match_indices('/').map(move |(end, _)| &path[..end]))
        .collect();
    if !inventory
        .directories
        .iter()
        .map(String::as_str)
        .collect::<std::collections::BTreeSet<_>>()
        .eq(&parents)
    {
        return Err(BundleError::IdentityMismatch);
    }
    let mut digest = Sha256::new();
    digest.update(MAGIC);
    digest.update(input);
    for (path, file) in files {
        hash_record(&mut digest, path.as_bytes(), &file);
    }
    Ok(format!("{:x}", digest.finalize()))
}

fn decode_digest(digest: &str) -> Result<[u8; 32], BundleError> {
    if !crate::safety::valid_digest(digest) {
        return Err(BundleError::IdentityMismatch);
    }
    let mut output = [0; 32];
    for (index, byte) in output.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&digest[index * 2..index * 2 + 2], 16)
            .map_err(|_| BundleError::IdentityMismatch)?;
    }
    Ok(output)
}

fn hash_record(digest: &mut Sha256, path: &[u8], file: &ExpectedFile) {
    digest.update((path.len() as u16).to_le_bytes());
    digest.update(path);
    digest.update(file.size.to_le_bytes());
    digest.update(file.sha256);
}

pub(crate) struct ExpectedFile {
    pub(crate) size: u64,
    pub(crate) sha256: [u8; 32],
}

pub(crate) struct VerifiedBundle {
    directory: tempfile::TempDir,
    input_digest: String,
    payload_digest: String,
}

impl VerifiedBundle {
    pub(crate) fn into_parts(self) -> (tempfile::TempDir, String, String) {
        (self.directory, self.input_digest, self.payload_digest)
    }
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum BundleError {
    #[error("The dependency bundle is malformed or incomplete.")]
    Invalid,
    #[error("The dependency bundle differs from the approved input identity or wheel contents.")]
    IdentityMismatch,
    #[error("An expected dependency path is unsafe or collides on Windows.")]
    UnsafePath,
    #[error("The dependency bundle exceeds the extraction limits.")]
    Limit,
    #[error("The private dependency staging directory could not be written.")]
    Staging(#[source] io::Error),
}

/// The file inventory must be derived from inspected, hash-verified wheels on
/// the trusted side. The producer's bundle supplies bytes, not the inventory.
pub(crate) fn verify_into_staging(
    mut bundle: impl Read,
    input_identity: &[u8; 32],
    expected: &BTreeMap<String, ExpectedFile>,
    private_parent: &Path,
) -> Result<VerifiedBundle, BundleError> {
    validate_inventory(expected)?;
    if &read_exact::<8>(&mut bundle)? != MAGIC {
        return Err(BundleError::Invalid);
    }
    if &read_exact::<32>(&mut bundle)? != input_identity {
        return Err(BundleError::IdentityMismatch);
    }
    let staging = tempfile::Builder::new()
        .prefix("dependency-")
        .tempdir_in(private_parent)
        .map_err(BundleError::Staging)?;
    let mut payload_digest = Sha256::new();
    payload_digest.update(MAGIC);
    payload_digest.update(input_identity);
    for (path, file) in expected {
        let path_len = usize::from(u16::from_le_bytes(read_exact(&mut bundle)?));
        if path_len != path.len() {
            return Err(BundleError::IdentityMismatch);
        }
        let mut name = [0; MAX_PATH_BYTES];
        let name = &mut name[..path_len];
        bundle.read_exact(name).map_err(|_| BundleError::Invalid)?;
        if name != path.as_bytes() || u64::from_le_bytes(read_exact(&mut bundle)?) != file.size {
            return Err(BundleError::IdentityMismatch);
        }
        let destination = staging.path().join(path);
        if let Some(parent) = destination.parent() {
            fs::create_dir_all(parent).map_err(BundleError::Staging)?;
        }
        let mut output = OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(destination)
            .map_err(BundleError::Staging)?;
        let mut digest = Sha256::new();
        let mut remaining = file.size;
        let mut buffer = [0; 8192];
        while remaining != 0 {
            let count = remaining.min(buffer.len() as u64) as usize;
            let chunk = &mut buffer[..count];
            bundle.read_exact(chunk).map_err(|_| BundleError::Invalid)?;
            digest.update(&*chunk);
            output.write_all(chunk).map_err(BundleError::Staging)?;
            remaining -= count as u64;
        }
        if <[u8; 32]>::from(digest.finalize()) != file.sha256 {
            return Err(BundleError::IdentityMismatch);
        }
        hash_record(&mut payload_digest, name, file);
        output.sync_all().map_err(BundleError::Staging)?;
    }
    if bundle.read(&mut [0]).map_err(|_| BundleError::Invalid)? != 0 {
        return Err(BundleError::Invalid);
    }
    Ok(VerifiedBundle {
        directory: staging,
        input_digest: format!(
            "{:x}",
            sha2::digest::Output::<Sha256>::from(*input_identity)
        ),
        payload_digest: format!("{:x}", payload_digest.finalize()),
    })
}

fn read_exact<const N: usize>(input: &mut impl Read) -> Result<[u8; N], BundleError> {
    let mut bytes = [0; N];
    input
        .read_exact(&mut bytes)
        .map_err(|_| BundleError::Invalid)?;
    Ok(bytes)
}

pub(super) fn validate_inventory(
    expected: &BTreeMap<String, ExpectedFile>,
) -> Result<(), BundleError> {
    if !(1..=MAX_FILES).contains(&expected.len()) {
        return Err(BundleError::Limit);
    }
    let mut bytes = 0;
    let mut spellings = BTreeMap::new();
    for (path, file) in expected {
        if file.size > MAX_FILE_BYTES {
            return Err(BundleError::Limit);
        }
        bytes += file.size;
        if bytes > MAX_EXPANDED_BYTES {
            return Err(BundleError::Limit);
        }
        if path.len() > MAX_PATH_BYTES || path.split('/').count() > 16 {
            return Err(BundleError::UnsafePath);
        }
        for (end, part) in path
            .match_indices('/')
            .map(|(end, _)| end)
            .chain(std::iter::once(path.len()))
            .zip(path.split('/'))
        {
            let basename = part.split('.').next().unwrap_or_default().trim_end();
            let basename = basename.to_ascii_lowercase();
            let is_device = matches!(basename.as_str(), "aux" | "con" | "nul" | "prn")
                || (basename.len() == 4
                    && (basename.starts_with("com") || basename.starts_with("lpt"))
                    && basename.as_bytes()[3].is_ascii_digit());
            if !(1..=120).contains(&part.len())
                || part.ends_with(['.', ' '])
                || is_device
                || !part
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || b"_. -".contains(&byte))
            {
                return Err(BundleError::UnsafePath);
            }
            let prefix = &path[..end];
            let is_file = end == path.len();
            let known = spellings
                .entry(prefix.to_ascii_lowercase())
                .or_insert((prefix, is_file));
            if *known != (prefix, is_file) {
                return Err(BundleError::UnsafePath);
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const IDENTITY: [u8; 32] = [9; 32];

    fn fixture(path: &str, bytes: &[u8]) -> (Vec<u8>, BTreeMap<String, ExpectedFile>) {
        let mut bundle = MAGIC.to_vec();
        bundle.extend(IDENTITY);
        bundle.extend((path.len() as u16).to_le_bytes());
        bundle.extend(path.as_bytes());
        bundle.extend((bytes.len() as u64).to_le_bytes());
        bundle.extend(bytes);
        let file = ExpectedFile {
            size: bytes.len() as u64,
            sha256: Sha256::digest(bytes).into(),
        };
        (bundle, BTreeMap::from([(path.to_owned(), file)]))
    }

    #[test]
    fn extracts_only_verified_bundle_bytes() {
        let data = b"\x00\xff\r\n";
        let (wire, expected) = fixture("package/data.txt", data);
        let root = tempfile::tempdir().unwrap();
        let staged = verify_into_staging(&wire[..], &IDENTITY, &expected, root.path()).unwrap();
        assert_eq!(
            fs::read(staged.directory.path().join("package/data.txt")).unwrap(),
            data
        );
    }

    #[test]
    fn rejects_tampering_truncation_trailing_data_and_incompatible_identity() {
        let (wire, expected) = fixture("package/module.py", b"contents");
        let root = tempfile::tempdir().unwrap();
        let mut tampered = wire.clone();
        *tampered.last_mut().unwrap() ^= 1;
        let mut trailing = wire.clone();
        trailing.push(0);
        for wire in [&tampered[..], &wire[..wire.len() - 1], &trailing[..]] {
            assert!(verify_into_staging(wire, &IDENTITY, &expected, root.path()).is_err());
            assert_eq!(fs::read_dir(root.path()).unwrap().count(), 0);
        }
        assert!(matches!(
            verify_into_staging(&wire[..], &[0; 32], &expected, root.path()),
            Err(BundleError::IdentityMismatch)
        ));
    }

    #[test]
    fn rejects_traversal_case_collisions_and_file_directory_collisions() {
        for path in [
            "../escape",
            "package\\file",
            "package/nul.txt",
            "package/file.",
        ] {
            let (_, expected) = fixture(path, b"x");
            assert!(matches!(
                validate_inventory(&expected),
                Err(BundleError::UnsafePath)
            ));
        }
        for second in ["Package/b", "package/A", "package/a/b"] {
            let (_, mut expected) = fixture("package/a", b"x");
            let (_, additional) = fixture(second, b"x");
            expected.extend(additional);
            assert!(matches!(
                validate_inventory(&expected),
                Err(BundleError::UnsafePath)
            ));
        }
    }

    #[test]
    fn rejects_excess_file_count_and_expanded_bytes_before_extraction() {
        let expected = (0..=MAX_FILES)
            .map(|index| {
                (
                    format!("package/{index}"),
                    ExpectedFile {
                        size: 0,
                        sha256: [0; 32],
                    },
                )
            })
            .collect();
        assert!(matches!(
            validate_inventory(&expected),
            Err(BundleError::Limit)
        ));
        let expected = (0..5)
            .map(|index| {
                (
                    format!("package/{index}"),
                    ExpectedFile {
                        size: MAX_FILE_BYTES,
                        sha256: [0; 32],
                    },
                )
            })
            .collect();
        assert!(matches!(
            validate_inventory(&expected),
            Err(BundleError::Limit)
        ));
    }
}
