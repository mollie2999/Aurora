//! Depot manifests: the list of files in one depot version, with the chunks
//! that make up each file. CDN manifests arrive zipped and (usually) with
//! encrypted filenames.

use crate::{Error, Result, crypto};
use prost::Message;
use std::collections::HashSet;
use std::io::Read;

const PAYLOAD: u32 = 0x71F6_17D0;
const METADATA: u32 = 0x1F48_12BE;
const SIGNATURE: u32 = 0x1B81_B817;
const END: u32 = 0x32C4_15AB;

const FLAG_DIRECTORY: u32 = 64;
/// EDepotFileFlag::Executable: a Linux or macOS program (needs the x bit).
const FLAG_EXECUTABLE: u32 = 32;
/// EDepotFileFlag::InstallScript: what Steam runs once before the first start.
const FLAG_INSTALL_SCRIPT: u32 = 256;
const FLAG_SYMLINK: u32 = 512;
/// Those that [`FileEntry`] has a field for.
const KNOWN_FLAGS: u32 = FLAG_DIRECTORY | FLAG_EXECUTABLE | FLAG_INSTALL_SCRIPT | FLAG_SYMLINK;
const MAX_MANIFEST_SIZE: usize = 256 * 1024 * 1024;
const MAX_MANIFEST_PREALLOC: usize = 1024 * 1024;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Chunk {
    pub sha: Vec<u8>,
    pub offset: u64,
    pub size: u32,
    pub compressed: u32,
    /// Steam's own checksum, only kept for [`Manifest::to_bytes`].
    pub crc: Option<u32>,
}

#[derive(Debug, Clone, Default)]
pub struct FileEntry {
    /// Relative path with `/` separators.
    pub name: String,
    pub size: u64,
    pub sha: Vec<u8>,
    /// In Steam's order, which is not always the one of the offsets.
    pub chunks: Vec<Chunk>,
    pub directory: bool,
    /// A program to mark executable (Linux builds).
    pub executable: bool,
    pub install_script: bool,
    /// Where a symbolic link leads, from its own folder.
    pub link: Option<String>,
    /// Steam's flags without a field here, only kept for [`Manifest::to_bytes`]:
    /// a file the player may change, say (1), a read-only (8) or a hidden one (16).
    pub other_flags: u32,
    /// Steam's checksum of the name, only kept for [`Manifest::to_bytes`].
    pub name_sha: Vec<u8>,
}

#[derive(Debug, Clone, Default)]
pub struct Manifest {
    pub depot: u32,
    pub gid: u64,
    pub encrypted_names: bool,
    pub files: Vec<FileEntry>,
    /// Size on disk when installed.
    pub original_size: u64,
    /// Bytes to download.
    pub compressed_size: u64,
    /// When Steam made it, and the checksum it had with encrypted names. Both
    /// are 0 in the copies that older versions of Aurora wrote.
    pub created: u32,
    pub crc_encrypted: u32,
}

impl Manifest {
    /// Parse a manifest exactly as it is stored in `depotcache` (not zipped).
    pub fn parse(data: &[u8]) -> Result<Manifest> {
        let mut pos = 0;
        let mut m = Manifest::default();
        let mut payload = None;
        let u32_at = |p: usize| p.checked_add(4).and_then(|end| data.get(p..end)).map(|b| u32::from_le_bytes(b.try_into().unwrap()));
        while let Some(magic) = u32_at(pos) {
            pos += 4;
            if magic == END {
                break;
            }
            let len = u32_at(pos).ok_or_else(|| Error::Format("truncated manifest".into()))? as usize;
            pos += 4;
            let end = pos.checked_add(len).ok_or_else(|| Error::Format("truncated manifest section".into()))?;
            let body = data.get(pos..end).ok_or_else(|| Error::Format("truncated manifest section".into()))?;
            pos = end;
            match magic {
                PAYLOAD => payload = Some(proto::ContentManifestPayload::decode(body)?),
                METADATA => {
                    let meta = proto::ContentManifestMetadata::decode(body)?;
                    m.depot = meta.depot_id();
                    m.gid = meta.gid_manifest();
                    m.encrypted_names = meta.filenames_encrypted();
                    m.original_size = meta.cb_disk_original();
                    m.compressed_size = meta.cb_disk_compressed();
                    m.created = meta.creation_time();
                    m.crc_encrypted = meta.crc_encrypted();
                }
                SIGNATURE => {}
                other => return Err(Error::Format(format!("unknown manifest section {other:#x}"))),
            }
        }
        let payload = payload.ok_or_else(|| Error::Format("manifest has no file list".into()))?;
        m.files = payload
            .mappings
            .into_iter()
            .map(|f| {
                let chunks = f
                    .chunks
                    .iter()
                    .map(|c| Chunk { sha: c.sha().to_vec(), offset: c.offset(), size: c.cb_original(), compressed: c.cb_compressed(), crc: c.crc })
                    .collect();
                FileEntry {
                    name: f.filename().replace('\\', "/"),
                    size: f.size(),
                    sha: f.sha_content().to_vec(),
                    chunks,
                    directory: f.flags() & FLAG_DIRECTORY != 0,
                    executable: f.flags() & FLAG_EXECUTABLE != 0,
                    install_script: f.flags() & FLAG_INSTALL_SCRIPT != 0,
                    link: Some(f.linktarget().to_string()).filter(|l| !l.is_empty()),
                    other_flags: f.flags() & !KNOWN_FLAGS,
                    name_sha: f.sha_filename().to_vec(),
                }
            })
            .collect();
        if m.compressed_size == 0 {
            m.compressed_size = m.files.iter().flat_map(|f| &f.chunks).map(|c| c.compressed as u64).sum();
        }
        if m.original_size == 0 {
            m.original_size = m.files.iter().map(|f| f.size).sum();
        }
        Ok(m)
    }

    /// Parse a manifest downloaded from the CDN (a zip with one entry).
    pub fn from_cdn(zipped: &[u8]) -> Result<Manifest> {
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(zipped)).map_err(|e| Error::Format(format!("manifest zip: {e}")))?;
        let file = archive.by_index(0).map_err(|e| Error::Format(format!("manifest zip: {e}")))?;
        if file.size() > MAX_MANIFEST_SIZE as u64 {
            return Err(Error::Format("manifest exceeds 256 MiB limit".into()));
        }
        let mut raw = Vec::with_capacity((file.size() as usize).min(MAX_MANIFEST_PREALLOC));
        file.take(MAX_MANIFEST_SIZE as u64 + 1).read_to_end(&mut raw)?;
        if raw.len() > MAX_MANIFEST_SIZE {
            return Err(Error::Format("manifest exceeds 256 MiB limit".into()));
        }
        Manifest::parse(&raw)
    }

    /// Encode in `depotcache` format (plain filenames), so local verification
    /// and the official client can read it. Everything that Steam's own copies
    /// have is in it. Whether Steam minds a part that is missing isn't known.
    pub fn to_bytes(&self) -> Vec<u8> {
        use proto::content_manifest_payload::{FileMapping, file_mapping::ChunkData};
        let payload = proto::ContentManifestPayload {
            mappings: self
                .files
                .iter()
                .map(|f| FileMapping {
                    filename: Some(f.name.replace('/', "\\")),
                    size: Some(f.size),
                    flags: Some(
                        [(f.directory, FLAG_DIRECTORY), (f.executable, FLAG_EXECUTABLE), (f.install_script, FLAG_INSTALL_SCRIPT), (f.link.is_some(), FLAG_SYMLINK)]
                            .iter()
                            .map(|(set, flag)| if *set { *flag } else { 0 })
                            .sum::<u32>()
                            | f.other_flags,
                    ),
                    sha_filename: Some(f.name_sha.clone()).filter(|s| !s.is_empty()),
                    sha_content: Some(f.sha.clone()),
                    linktarget: f.link.clone(),
                    chunks: f
                        .chunks
                        .iter()
                        .map(|c| ChunkData { sha: Some(c.sha.clone()), offset: Some(c.offset), cb_original: Some(c.size), cb_compressed: Some(c.compressed), crc: c.crc })
                        .collect(),
                })
                .collect(),
        };
        let payload = payload.encode_to_vec();
        let mut crc = flate2::Crc::new();
        crc.update(&(payload.len() as u32).to_le_bytes());
        crc.update(&payload);
        let known = |n: u32| Some(n).filter(|n| *n != 0);
        let meta = proto::ContentManifestMetadata {
            depot_id: Some(self.depot),
            gid_manifest: Some(self.gid),
            creation_time: known(self.created),
            filenames_encrypted: Some(false),
            cb_disk_original: Some(self.original_size),
            cb_disk_compressed: Some(self.compressed_size),
            unique_chunks: Some(self.files.iter().flat_map(|f| &f.chunks).map(|c| &c.sha).collect::<HashSet<_>>().len() as u32),
            crc_encrypted: known(self.crc_encrypted),
            crc_clear: Some(crc.sum()),
        };
        let mut out = Vec::new();
        // Steam leaves the signature empty in its copies too.
        for (magic, body) in [(PAYLOAD, payload), (METADATA, meta.encode_to_vec()), (SIGNATURE, Vec::new())] {
            out.extend(magic.to_le_bytes());
            out.extend((body.len() as u32).to_le_bytes());
            out.extend(body);
        }
        out.extend(END.to_le_bytes());
        out
    }

    /// Decrypt filenames with the depot key (no-op if they're plain).
    pub fn decrypt_names(&mut self, key: &[u8]) -> Result<()> {
        if !self.encrypted_names {
            return Ok(());
        }
        let dk = crypto::DepotKey::new(key)?;
        let mut raw_buf = Vec::with_capacity(256);
        let mut plain_buf = Vec::with_capacity(256);
        for f in &mut self.files {
            f.name = dk.decrypt_filename_with(&f.name, &mut raw_buf, &mut plain_buf)?.replace('\\', "/");
            if let Some(l) = &f.link {
                f.link = Some(dk.decrypt_filename_with(l, &mut raw_buf, &mut plain_buf)?);
            }
        }
        // Steam's copies are in the order of the plain names: without regard to
        // case, and with other letters than those of ASCII first.
        self.files.sort_by_cached_key(|f| f.name.bytes().map(|b| if b == b'/' { b'\\' } else { b.to_ascii_uppercase() } as i8).collect::<Vec<_>>());
        self.encrypted_names = false;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Our cached copy keeps which files are programs, scripts and links.
    #[test]
    fn keeps_the_flags() {
        let file = |name: &str| FileEntry { name: name.into(), sha: vec![0; 20], ..Default::default() };
        let files = vec![
            FileEntry { executable: true, ..file("Crab Game.x86_64") },
            FileEntry { install_script: true, ..file("installscript.vdf") },
            FileEntry { link: Some("../lib/libfoo.so.1".into()), ..file("bin/libfoo.so") },
            file("UnityPlayer.so"),
        ];
        let m = Manifest { depot: 1, gid: 2, encrypted_names: false, files, ..Default::default() };
        let back = Manifest::parse(&m.to_bytes()).unwrap();
        let flags: Vec<_> = back.files.iter().map(|f| (f.name.as_str(), f.executable, f.install_script, f.link.as_deref())).collect();
        assert_eq!(flags, vec![
            ("Crab Game.x86_64", true, false, None),
            ("installscript.vdf", false, true, None),
            ("bin/libfoo.so", false, false, Some("../lib/libfoo.so.1")),
            ("UnityPlayer.so", false, false, None),
        ]);
    }

    /// Also those that mean nothing to us: Steam reads them in our copy.
    #[test]
    fn keeps_all_of_steams_flags() {
        use proto::content_manifest_payload::FileMapping;
        // UserConfig, VersionedUserConfig, Encrypted, ReadOnly, Hidden, Executable, Directory, CustomExecutable, InstallScript, Symlink.
        let flags: Vec<u32> = (0..10).map(|bit| 1 << bit).chain([0, 1 | 32, 8 | 16 | 256]).collect();
        let mappings = flags.iter().map(|&f| FileMapping { filename: Some("a".into()), flags: Some(f), linktarget: (f & FLAG_SYMLINK != 0).then(|| "b".into()), ..Default::default() }).collect();
        let payload = proto::ContentManifestPayload { mappings }.encode_to_vec();
        let steams = [&PAYLOAD.to_le_bytes()[..], &(payload.len() as u32).to_le_bytes(), &payload, &END.to_le_bytes()].concat();
        let ours = Manifest::parse(&steams).unwrap().to_bytes();
        let len = u32::from_le_bytes(ours[4..8].try_into().unwrap()) as usize;
        let back = proto::ContentManifestPayload::decode(&ours[8..8 + len]).unwrap();
        assert_eq!(back.mappings.iter().map(|m| m.flags()).collect::<Vec<_>>(), flags);
    }

    /// As in the files that Steam writes to `depotcache`.
    #[test]
    fn has_all_that_steams_copy_has() {
        let chunk = |sha: u8, offset| Chunk { sha: vec![sha; 20], offset, size: 10, compressed: 7, crc: Some(sha as u32) };
        let file = FileEntry { name: "data/a.pak".into(), size: 30, sha: vec![9; 20], chunks: vec![chunk(1, 0), chunk(2, 10), chunk(1, 20)], name_sha: vec![8; 20], ..Default::default() };
        let m = Manifest { depot: 1, gid: 2, files: vec![file], original_size: 30, compressed_size: 14, created: 1700000000, crc_encrypted: 77, ..Default::default() };
        let bytes = m.to_bytes();
        // Payload, metadata, a signature of no bytes, the end.
        let u32_at = |p: usize| u32::from_le_bytes(bytes[p..p + 4].try_into().unwrap());
        let payload = 8 + u32_at(4) as usize;
        let meta = payload + 8 + u32_at(payload + 4) as usize;
        assert_eq!([0, payload, meta, meta + 4, meta + 8].map(u32_at), [PAYLOAD, METADATA, SIGNATURE, 0, END]);
        assert_eq!(bytes.len(), meta + 12);
        let meta = proto::ContentManifestMetadata::decode(&bytes[payload + 8..meta]).unwrap();
        assert_eq!((meta.creation_time(), meta.unique_chunks(), meta.crc_encrypted()), (1700000000, 2, 77));
        // Over the length of the payload and the payload, which is what stands after the first magic.
        let mut crc = flate2::Crc::new();
        crc.update(&bytes[4..payload]);
        assert_eq!(meta.crc_clear(), crc.sum());
        let back = Manifest::parse(&bytes).unwrap();
        assert_eq!((back.files[0].name_sha.as_slice(), &back.files[0].chunks), ([8; 20].as_slice(), &m.files[0].chunks));
        assert_eq!(back.to_bytes(), bytes);
    }

    #[test]
    fn decrypted_names_are_in_steams_order() {
        use base64::Engine;
        let key = [7u8; 32];
        let secret = |name: &str| base64::engine::general_purpose::STANDARD.encode(crypto::symmetric_encrypt_for_tests(name.as_bytes(), &key, [3; 16]));
        let files = ["lib\\b", "_x", "readme", "lib2", "Data", "\u{e9}t\u{e9}", "lib"].map(|n| FileEntry { name: secret(n), ..Default::default() });
        let mut m = Manifest { encrypted_names: true, files: files.to_vec(), ..Default::default() };
        m.decrypt_names(&key).unwrap();
        assert_eq!(m.files.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["\u{e9}t\u{e9}", "Data", "lib", "lib2", "lib/b", "readme", "_x"]);
    }

    #[test]
    fn rejects_oversized_cdn_manifest() {
        use std::io::Write;
        let mut buf = std::io::Cursor::new(Vec::new());
        {
            let mut z = zip::ZipWriter::new(&mut buf);
            z.start_file("m", zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated)).unwrap();
            let block = vec![0u8; 1024 * 1024];
            for _ in 0..257 {
                z.write_all(&block).unwrap();
            }
            z.finish().unwrap();
        }
        let err = Manifest::from_cdn(buf.get_ref()).unwrap_err().to_string();
        assert!(err.contains("256 MiB") || err.contains("limit"), "expected size limit error, got {err}");
    }
}
