//! Password-encrypts an HWP 5.0 file in place, for tests that need a protected input.

use std::io::{Read as _, Seek as _, SeekFrom, Write as _};
use std::path::Path;

use aes::Aes128;
use aes::cipher::{Block, BlockCipherEncrypt, KeyInit};
use sha1::Digest as _;

fn encrypt_hwp5_stream(plaintext: &[u8], password: &str) -> Vec<u8> {
    let password = password.as_bytes();
    let mut source = Vec::with_capacity(password.len() * 2);
    for (index, byte) in password.iter().copied().enumerate() {
        let previous = if index == 0 {
            0xec
        } else {
            password[index - 1]
        };
        source.push(previous.rotate_left(1));
        source.push(byte);
    }
    let digest = sha1::Sha1::digest(&source);
    let cipher = Aes128::new_from_slice(&digest[..16]).expect("fixed AES key length");
    let mut register = [0u8; 16];
    let mut encrypted = plaintext.to_vec();
    for block in encrypted.chunks_mut(16) {
        let mut original = [0u8; 16];
        original[..block.len()].copy_from_slice(block);
        let mut transformed = [0u8; 16];
        for bit_index in 0..128 {
            let byte_index = bit_index / 8;
            let bit_offset = bit_index % 8;
            let mut keystream = Block::<Aes128>::from(register);
            cipher.encrypt_block(&mut keystream);
            let input_bit = (original[byte_index] >> (7 - bit_offset)) & 1;
            let result_bit = input_bit ^ (keystream[0] >> 7);
            for index in 0..15 {
                register[index] = (register[index] << 1) | (register[index + 1] >> 7);
            }
            register[15] = (register[15] << 1) | result_bit;
            transformed[byte_index] |= result_bit << (7 - bit_offset);
        }
        block.copy_from_slice(&transformed[..block.len()]);
    }
    encrypted
}

/// Encrypts `/DocInfo` and `/BodyText/Section0` of the file at `path` under `password`.
pub fn encrypt_hwp5(path: &Path, password: &str) {
    let file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(path)
        .unwrap();
    let mut cfb = cfb::CompoundFile::open(file).unwrap();
    let mut header = Vec::new();
    cfb.open_stream("/FileHeader")
        .unwrap()
        .read_to_end(&mut header)
        .unwrap();
    let attributes = u32::from_le_bytes(header[36..40].try_into().unwrap()) | (1 << 1);
    header[36..40].copy_from_slice(&attributes.to_le_bytes());
    header[44..48].copy_from_slice(&4u32.to_le_bytes());
    let mut header_stream = cfb.open_stream("/FileHeader").unwrap();
    header_stream.set_len(0).unwrap();
    header_stream.seek(SeekFrom::Start(0)).unwrap();
    header_stream.write_all(&header).unwrap();
    drop(header_stream);

    for stream_path in ["/DocInfo", "/BodyText/Section0"] {
        let mut raw = Vec::new();
        cfb.open_stream(stream_path)
            .unwrap()
            .read_to_end(&mut raw)
            .unwrap();
        let encrypted = encrypt_hwp5_stream(&raw, password);
        let mut stream = cfb.open_stream(stream_path).unwrap();
        stream.set_len(0).unwrap();
        stream.seek(SeekFrom::Start(0)).unwrap();
        stream.write_all(&encrypted).unwrap();
    }
    cfb.flush().unwrap();
}
