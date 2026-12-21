use flate2::{Decompress, FlushDecompress, Status};

/// Decode exactly one complete zlib stream. Refuse truncated, concatenated,
/// trailing-data or oversized streams before returning any bytes to the caller.
pub fn decode_zlib(input: &[u8], max_output: usize) -> Option<Vec<u8>> {
    let capacity = max_output.checked_add(1)?;
    let mut output = Vec::new();
    output.try_reserve_exact(capacity).ok()?;
    output.resize(capacity,0);
    let mut decoder = Decompress::new(true);
    if decoder.decompress(input,&mut output,FlushDecompress::Finish).ok()? != Status::StreamEnd
        || decoder.total_in() != input.len() as u64 || decoder.total_out() > max_output as u64 {
        return None;
    }
    output.truncate(decoder.total_out() as usize);
    Some(output)
}

/// Compress one bounded native Git object, with the complete header supplied
/// by the caller. Limit memory independently of the checkout size.
pub fn encode_git_object(bytes: &[u8]) -> Option<Vec<u8>> {
    use std::io::Write;
    if bytes.is_empty() || bytes.len() > 2 * 1024 * 1024 {
        return None;
    }
    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(bytes).ok()?;
    encoder.finish().ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn bounded_zlib_refuses_truncation_trailing_and_oversize() {
        let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(),flate2::Compression::default());
        encoder.write_all(b"hello").unwrap();
        let encoded = encoder.finish().unwrap();
        assert_eq!(decode_zlib(&encoded,5).as_deref(),Some(b"hello".as_slice()));
        assert!(decode_zlib(&encoded,4).is_none());
        assert!(decode_zlib(&encoded[..encoded.len()-1],5).is_none());
        let mut trailing = encoded.clone();
        trailing.push(0);
        assert!(decode_zlib(&trailing,5).is_none());
    }
}