// Included inside index_status_tests; all checks use synthetic index bytes.
#[::core::prelude::v1::test]
fn version_four_multibyte_offsets_and_malformed_inputs() {
    fn fixture(offset: &[u8], length: usize, suffix: &[u8]) -> Vec<u8> {
        fn entry(out: &mut Vec<u8>, length: usize, offset: &[u8], suffix: &[u8]) {
            let mut header = [0u8; 62];
            header[24..28].copy_from_slice(&0o100644u32.to_be_bytes());
            header[40] = 1;
            header[60..62].copy_from_slice(&(length as u16).to_be_bytes());
            out.extend_from_slice(&header);
            out.extend_from_slice(offset);
            out.extend_from_slice(suffix);
            out.push(0);
        }
        let mut bytes = b"DIRC".to_vec();
        bytes.extend_from_slice(&4u32.to_be_bytes());
        bytes.extend_from_slice(&2u32.to_be_bytes());
        entry(&mut bytes, 256, &[0], &vec![b'a'; 256]);
        entry(&mut bytes, length, offset, suffix);
        let checksum = digest(&SHA1_FOR_LEGACY_USE_ONLY, &bytes);
        bytes.extend_from_slice(checksum.as_ref());
        bytes
    }
    for (offset, removal) in [(&[0x80, 0x00][..], 128), (&[0x80, 0x01], 129),
        (&[0x80, 0x7f], 255), (&[0x81, 0x00], 256)] {
        let expected = format!("{}b", "a".repeat(256 - removal));
        let mut inventory = Inventory::default();
        inventory.index(&fixture(offset, expected.len(), b"b")).unwrap();
        assert!(inventory.index_blobs.contains_key(&expected));
    }
    assert!(Inventory::default().index(&fixture(&[0x81, 0x01], 1, b"b")).is_err());
    assert!(Inventory::default().index(&fixture(&[0xff; 20], 1, b"b")).is_err());
    // Continuation at end of the verified body must not read the checksum.
    let mut truncated = fixture(&[0x80], 1, b"");
    truncated.truncate(truncated.len() - 21);
    let checksum = digest(&SHA1_FOR_LEGACY_USE_ONLY, &truncated);
    truncated.extend_from_slice(checksum.as_ref());
    assert!(Inventory::default().index(&truncated).is_err());
}
