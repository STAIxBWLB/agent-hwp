// A 400-byte outline font from ttf-parser's public test corpus. The test
// builds two named faces from it, changing only the family name and OS/2
// weight, so no host font directory is consulted.
const DEMO_TTF_HEX: &str = "000100000007004000020030636d617000090076000001000000002c676c7966f1cb6698000001340000005c68656164f235ddf80000007c0000003668686561066100ca000000b400000024686d74780474006a000000f8000000086c6f6361002e00140000012c000000066d6178700005000b000000d8000000200001000000010000f59c29445f0f3cf5000203e800000000b492f40000000000dc2fa65c00060000025802bc000000030002000000000000000100000400fe70000002580006ffff0258000100000000000000000000000000000002000100000002000b00020000000000000000000000000000000000000000000002580064021c000600000001000000030000000c00040020000000040004000100000041ffff00000041ffffffc000010000000000000014002e0000000200640000025802bc00030007000033112111252111216401f4fe3401a4fe5c02bcfd4428026c000200060000021d02900002000a00001333030113331323272307adc463fef8da60dd593eef42010b0140fdb50290fd70c8c800";

fn hex_bytes(hex: &str) -> Vec<u8> {
    assert_eq!(hex.len() % 2, 0);
    (0..hex.len())
        .step_by(2)
        .map(|offset| u8::from_str_radix(&hex[offset..offset + 2], 16).unwrap())
        .collect()
}

fn be_u16(bytes: &[u8], offset: usize) -> u16 {
    u16::from_be_bytes([bytes[offset], bytes[offset + 1]])
}

fn be_u32(bytes: &[u8], offset: usize) -> u32 {
    u32::from_be_bytes([
        bytes[offset],
        bytes[offset + 1],
        bytes[offset + 2],
        bytes[offset + 3],
    ])
}

fn push_u16(bytes: &mut Vec<u8>, value: u16) {
    bytes.extend_from_slice(&value.to_be_bytes());
}

fn push_u32(bytes: &mut Vec<u8>, value: u32) {
    bytes.extend_from_slice(&value.to_be_bytes());
}

fn align4(bytes: &mut Vec<u8>) {
    while !bytes.len().is_multiple_of(4) {
        bytes.push(0);
    }
}

fn table_checksum(bytes: &[u8]) -> u32 {
    bytes
        .chunks(4)
        .map(|chunk| {
            let mut word = [0; 4];
            word[..chunk.len()].copy_from_slice(chunk);
            u32::from_be_bytes(word)
        })
        .fold(0u32, u32::wrapping_add)
}

pub(crate) fn weight_font(family: &str, weight: u16) -> Vec<u8> {
    weight_font_with_families(&[(family, 0x0409)], weight)
}

/// Build a single-face font carrying one family name per (name, language)
/// pair, so a face with a secondary family alias can be tested without a
/// host font directory.
pub(crate) fn weight_font_with_families(families: &[(&str, u16)], weight: u16) -> Vec<u8> {
    let base = hex_bytes(DEMO_TTF_HEX);
    let table_count = usize::from(be_u16(&base, 4));
    let mut tables = Vec::<([u8; 4], Vec<u8>)>::with_capacity(table_count + 2);
    for index in 0..table_count {
        let record = 12 + index * 16;
        let mut tag = [0; 4];
        tag.copy_from_slice(&base[record..record + 4]);
        let offset = be_u32(&base, record + 8) as usize;
        let length = be_u32(&base, record + 12) as usize;
        tables.push((tag, base[offset..offset + length].to_vec()));
    }

    let post_script = families[0].0.replace(' ', "");
    let mut encoded: Vec<(u16, u16, Vec<u8>)> = families
        .iter()
        .map(|(name, language)| {
            (
                1u16,
                *language,
                name.encode_utf16().flat_map(u16::to_be_bytes).collect(),
            )
        })
        .collect();
    encoded.push((
        6u16,
        0x0409,
        post_script
            .encode_utf16()
            .flat_map(u16::to_be_bytes)
            .collect(),
    ));
    let mut name = Vec::new();
    push_u16(&mut name, 0); // format
    push_u16(&mut name, encoded.len() as u16); // count
    push_u16(&mut name, 6 + encoded.len() as u16 * 12); // string storage offset
    let mut storage = Vec::new();
    for (name_id, language, bytes) in &encoded {
        push_u16(&mut name, 3); // Windows Unicode BMP
        push_u16(&mut name, 1);
        push_u16(&mut name, *language);
        push_u16(&mut name, *name_id);
        push_u16(&mut name, bytes.len() as u16);
        push_u16(&mut name, storage.len() as u16);
        storage.extend_from_slice(bytes);
    }
    name.extend_from_slice(&storage);
    tables.push((*b"name", name));

    let mut os2 = vec![0; 78];
    os2[0..2].copy_from_slice(&0u16.to_be_bytes()); // version
    os2[4..6].copy_from_slice(&weight.to_be_bytes()); // usWeightClass
    os2[6..8].copy_from_slice(&5u16.to_be_bytes()); // usWidthClass: normal
    tables.push((*b"OS/2", os2));
    tables.sort_by_key(|(tag, _)| *tag);

    let count = tables.len() as u16;
    let mut out =
        Vec::with_capacity(256 + tables.iter().map(|(_, data)| data.len()).sum::<usize>());
    push_u32(&mut out, 0x0001_0000);
    push_u16(&mut out, count);
    push_u16(&mut out, 128); // searchRange for 16 records
    push_u16(&mut out, 3); // entrySelector
    push_u16(&mut out, count * 16 - 128); // rangeShift
    out.resize(12 + usize::from(count) * 16, 0);

    for (index, (tag, data)) in tables.iter().enumerate() {
        align4(&mut out);
        let offset = out.len() as u32;
        out.extend_from_slice(data);
        let record = 12 + index * 16;
        out[record..record + 4].copy_from_slice(tag);
        out[record + 4..record + 8].copy_from_slice(&table_checksum(data).to_be_bytes());
        out[record + 8..record + 12].copy_from_slice(&offset.to_be_bytes());
        out[record + 12..record + 16].copy_from_slice(&(data.len() as u32).to_be_bytes());
    }
    out
}
