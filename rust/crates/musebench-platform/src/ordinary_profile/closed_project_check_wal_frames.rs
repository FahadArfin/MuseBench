use super::*;

// SQLite's WAL-index header in this pinned Windows build has two little-endian
// 48-byte copies (sqlite3.c WalIndexHdr). Only SQLite applies frames. This
// check prevents its automatic recovery from silently dropping a damaged
// committed prefix before the application has proved which check owns it.
fn word(bytes: &[u8], big: bool) -> u32 {
    let value = bytes[..4].try_into().expect("fixed SQLite word");
    if big {
        u32::from_be_bytes(value)
    } else {
        u32::from_le_bytes(value)
    }
}
fn sums(bytes: &[u8], big: bool, mut pair: [u32; 2]) -> [u32; 2] {
    // SQLite checksum input is processed in complete pairs of 32-bit words.
    // The remainder is intentionally ignored, matching chunks_exact semantics.
    for words in bytes.as_chunks::<8>().0 {
        pair[0] = pair[0].wrapping_add(word(words, big)).wrapping_add(pair[1]);
        pair[1] = pair[1]
            .wrapping_add(word(&words[4..], big))
            .wrapping_add(pair[0]);
    }
    pair
}
fn pair(bytes: &[u8], big: bool) -> [u32; 2] {
    [word(bytes, big), word(&bytes[4..], big)]
}
fn read(file: &File, offset: u64, buf: &mut [u8]) -> Result<()> {
    if file.seek_read(buf, offset).map_err(|_| Unsupported)? != buf.len() {
        return Err(Stale);
    }
    Ok(())
}
pub(super) fn committed_prefix(held: &Held, deadline: Instant) -> Result<()> {
    let mut wal = [0u8; 32];
    read(&held.wal, 0, &mut wal)?;
    let mut index = [0u8; 96];
    read(&held.index, 0, &mut index)?;
    let big = word(&wal, true) == 0x377f0683;
    let size = word(&wal[8..], true) as usize;
    let frames = word(&index[16..], false) as usize;
    let index_page = u16::from_le_bytes([index[14], index[15]]);
    if index[..48] != index[48..]
        || word(&index, false) != 3_007_000
        || index[12] != 1
        || index[13] != u8::from(big)
        || index[32..40] != wal[16..24]
        || sums(&index[..40], false, [0, 0]) != pair(&index[40..], false)
        || frames == 0
        || !size.is_power_of_two()
        || !(512..=65536).contains(&size)
        || size
            != if index_page == 1 {
                65536
            } else {
                usize::from(index_page)
            }
    {
        return Err(Unsupported);
    }
    let mut digest = sums(&wal[..24], big, [0, 0]);
    if digest != pair(&wal[24..], true) {
        return Err(Stale);
    }
    let len = usize::try_from(held.wal.metadata().map_err(|_| Unsupported)?.len())
        .map_err(|_| Unsupported)?;
    let stride = size + 24;
    // The WAL can shrink between the header read and metadata query.
    let full = len.checked_sub(32).ok_or(Stale)? / stride;
    if frames > full {
        return Err(Stale);
    }
    let mut data = zeroize::Zeroizing::new(vec![0u8; stride]);
    for frame in 0..full {
        if Instant::now() >= deadline {
            return Err(Stale);
        }
        read(&held.wal, (32 + frame * stride) as u64, &mut data)?;
        if data[8..16] != wal[16..24] {
            if frame >= frames {
                break;
            } // unused space from an older WAL cycle
            return Err(Stale);
        }
        if word(&data, true) == 0 {
            return Err(Stale);
        }
        digest = sums(&data[..8], big, digest);
        digest = sums(&data[24..], big, digest);
        if digest != pair(&data[16..24], true) {
            return Err(Stale);
        }
        let pages = word(&data[4..8], true);
        if frame + 1 == frames
            && (pages == 0
                || pages != word(&index[20..], false)
                || digest != pair(&index[24..], false))
        {
            return Err(Stale);
        }
        if frame >= frames && pages != 0 {
            return Err(Stale);
        } // unindexed commit needs separate review
    }
    Ok(())
}

#[cfg(test)]
mod checksum_tests {
    use super::sums;
    #[test]
    fn wal_checksum_pairs_keep_endianness_and_ignore_incomplete_tail() {
        let little = [1, 0, 0, 0, 2, 0, 0, 0, 3, 0, 0, 0, 4, 0, 0, 0, 99];
        let big = [0, 0, 0, 1, 0, 0, 0, 2, 0, 0, 0, 3, 0, 0, 0, 4, 99];
        assert_eq!(sums(&little, false, [0, 0]), [7, 14]);
        assert_eq!(sums(&big, true, [0, 0]), [7, 14]);
        assert_eq!(sums(&little[..7], false, [9, 8]), [9, 8]);
    }
}
