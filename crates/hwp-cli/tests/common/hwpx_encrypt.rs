//! Password-encrypts an HWPX package the way the ODF manifest encryption reader expects (AES-256
//! CBC, PBKDF2-SHA1 over a SHA-256 start key, deflated parts), for tests that need a protected
//! input. Same construction as `password_input.rs`.

use std::io::{Read as _, Write as _};
use std::path::Path;

use aes::Aes256;
use aes::cipher::{BlockModeEncrypt, KeyIvInit, block_padding::NoPadding};
use base64::Engine as _;
use flate2::{Compression, write::DeflateEncoder};
use sha2::Digest as _;

/// Writes `protected` from `plain` with `Contents/header.xml` and `Contents/section0.xml`
/// encrypted under `password`.
pub fn encrypt_hwpx(plain: &Path, protected: &Path, password: &str) {
    let mut archive = zip::ZipArchive::new(std::fs::File::open(plain).unwrap()).unwrap();
    let mut writer = zip::ZipWriter::new(std::fs::File::create(protected).unwrap());
    writer
        .start_file(
            "mimetype",
            zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Stored),
        )
        .unwrap();
    writer
        .write_all(hwpx::package::MIMETYPE.as_bytes())
        .unwrap();
    let mut manifest_entries = Vec::new();
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index).unwrap();
        let name = entry.name().unwrap().into_owned();
        if name == "mimetype" || name == "META-INF/manifest.xml" {
            continue;
        }
        let mut data = Vec::new();
        entry.read_to_end(&mut data).unwrap();
        if name == "Contents/header.xml" || name == "Contents/section0.xml" {
            let (ciphertext, manifest_entry) = encrypt_part(&name, &data, password);
            manifest_entries.push(manifest_entry);
            writer
                .start_file(
                    &name,
                    zip::write::SimpleFileOptions::default()
                        .compression_method(zip::CompressionMethod::Stored),
                )
                .unwrap();
            writer.write_all(&ciphertext).unwrap();
        } else {
            writer
                .start_file(
                    &name,
                    zip::write::SimpleFileOptions::default()
                        .compression_method(zip::CompressionMethod::Deflated),
                )
                .unwrap();
            writer.write_all(&data).unwrap();
        }
    }
    let manifest = format!(
        r#"<?xml version="1.0"?><odf:manifest xmlns:odf="urn:oasis:names:tc:opendocument:xmlns:manifest:1.0">{}</odf:manifest>"#,
        manifest_entries.join("")
    );
    writer
        .start_file(
            "META-INF/manifest.xml",
            zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Deflated),
        )
        .unwrap();
    writer.write_all(manifest.as_bytes()).unwrap();
    writer.finish().unwrap();
}

fn encrypt_part(name: &str, plaintext: &[u8], password: &str) -> (Vec<u8>, String) {
    const SALT: [u8; 16] = [7; 16];
    const IV: [u8; 16] = [9; 16];
    let mut compressed = Vec::new();
    let mut deflater = DeflateEncoder::new(&mut compressed, Compression::default());
    deflater.write_all(plaintext).unwrap();
    deflater.finish().unwrap();
    compressed.extend(std::iter::repeat_n(0, (16 - compressed.len() % 16) % 16));
    let start_key = sha2::Sha256::digest(password.as_bytes()).to_vec();
    let mut key = [0u8; 32];
    pbkdf2::pbkdf2_hmac::<sha1::Sha1>(&start_key, &SALT, 1024, &mut key);
    let length = compressed.len();
    let ciphertext = cbc::Encryptor::<Aes256>::new_from_slices(&key, &IV)
        .unwrap()
        .encrypt_padded::<NoPadding>(&mut compressed, length)
        .unwrap()
        .to_vec();
    let checksum = sha2::Sha256::digest(&plaintext[..plaintext.len().min(1024)]);
    let manifest_entry = format!(
        r#"<odf:file-entry full-path="{name}" size="{}"><odf:encryption-data checksum-type="urn:oasis:names:tc:opendocument:xmlns:manifest:1.0#sha256-1k" checksum="{}"><odf:algorithm algorithm-name="http://www.w3.org/2001/04/xmlenc#aes256-cbc" initialisation-vector="{}"/><odf:key-derivation key-derivation-name="urn:oasis:names:tc:opendocument:xmlns:manifest:1.0#pbkdf2" key-size="32" iteration-count="1024" salt="{}"/><odf:start-key-generation start-key-generation-name="http://www.w3.org/2000/09/xmldsig#sha256"/></odf:encryption-data></odf:file-entry>"#,
        plaintext.len(),
        base64::engine::general_purpose::STANDARD.encode(checksum),
        base64::engine::general_purpose::STANDARD.encode(IV),
        base64::engine::general_purpose::STANDARD.encode(SALT),
    );
    (ciphertext, manifest_entry)
}
