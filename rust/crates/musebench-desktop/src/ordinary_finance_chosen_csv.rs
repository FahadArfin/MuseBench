use crate::{
    native_file_io::CHUNK_BYTES, native_file_name::import_file_name,
    platform_runtime::FileGrantCapability,
};
use musebench_bridge::HostError;
use musebench_platform::services::FilePurpose;
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom},
};
use zeroize::Zeroizing;

pub(crate) const MAX_FINANCE_CSV_BYTES: u64 = 2 * 1024 * 1024;

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum FinanceCsvReadError {
    TooLarge,
    Unreadable,
    Empty,
    InvalidUtf8,
    Changed,
}
impl From<HostError> for FinanceCsvReadError {
    fn from(_: HostError) -> Self { Self::Unreadable }
}
impl From<FinanceCsvReadError> for HostError {
    fn from(_: FinanceCsvReadError) -> Self { Self::Rejected }
}

pub(crate) struct ChosenFinanceCsv {
    pub name: String,
    pub sha256: String,
    bytes: Zeroizing<Vec<u8>>,
}
fn checked_length(file: &File) -> Result<u64, FinanceCsvReadError> {
    let length = file.metadata().map_err(|_| FinanceCsvReadError::Unreadable)?.len();
    if length > MAX_FINANCE_CSV_BYTES {
        return Err(FinanceCsvReadError::TooLarge);
    }
    if length == 0 {
        return Err(FinanceCsvReadError::Empty);
    }
    Ok(length)
}

impl ChosenFinanceCsv {
    pub fn read(file: &mut File, grant: &FileGrantCapability) -> Result<Self, FinanceCsvReadError> {
        if grant.purpose() != FilePurpose::FinanceCsv || !grant.is_current() {
            return Err(FinanceCsvReadError::Unreadable);
        }
        let name = import_file_name(file, "financeCsv").map_err(|_| HostError::Rejected)?;
        let length = checked_length(file)?;
        file.seek(SeekFrom::Start(0))
            .map_err(|_| HostError::Rejected)?;
        let mut bytes = Zeroizing::new(Vec::with_capacity(length as usize));
        (&mut *file)
            .take(length + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| HostError::Rejected)?;
        if bytes.len() as u64 != length || !grant.is_current() {
            return Err(FinanceCsvReadError::Changed);
        }
        if std::str::from_utf8(&bytes).is_err() {
            return Err(FinanceCsvReadError::InvalidUtf8);
        }
        let digest = Sha256::digest(bytes.as_slice());
        file.seek(SeekFrom::Start(0))
            .map_err(|_| HostError::Rejected)?;
        let mut check = Sha256::new();
        let mut buffer = Zeroizing::new([0u8; CHUNK_BYTES]);
        let mut count = 0;
        loop {
            let n = file.read(&mut *buffer).map_err(|_| HostError::Rejected)?;
            if n == 0 {
                break;
            }
            count += n as u64;
            if count > length || !grant.is_current() {
                return Err(FinanceCsvReadError::Changed);
            }
            check.update(&buffer[..n]);
        }
        if count != length || check.finalize() != digest || !grant.is_current() {
            return Err(FinanceCsvReadError::Changed);
        }
        Ok(Self {
            name,
            sha256: format!("{digest:x}"),
            bytes,
        })
    }
    pub fn text(&self) -> Result<&str, HostError> {
        std::str::from_utf8(&self.bytes).map_err(|_| HostError::Rejected)
    }
    pub fn len(&self) -> usize {
        self.bytes.len()
    }
}
pub(crate) use crate::platform_runtime::chosen::Choice;
pub(crate) type CsvChooser=crate::platform_runtime::chosen::Chooser<crate::platform_runtime::chosen::FinanceCsv>;

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn finance_csv_file_size_boundary_is_checked_before_reading() {
        use std::fs::OpenOptions;
        use std::time::{SystemTime, UNIX_EPOCH};
        let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let path = std::env::temp_dir().join(format!("musebench-finance-size-{}-{nonce}.csv", std::process::id()));
        let file = OpenOptions::new().read(true).write(true).create_new(true).open(&path).unwrap();
        assert_eq!(checked_length(&file), Err(FinanceCsvReadError::Empty));
        file.set_len(MAX_FINANCE_CSV_BYTES).unwrap();
        assert_eq!(checked_length(&file), Ok(MAX_FINANCE_CSV_BYTES));
        file.set_len(MAX_FINANCE_CSV_BYTES + 1).unwrap();
        assert_eq!(checked_length(&file), Err(FinanceCsvReadError::TooLarge));
        drop(file);
        std::fs::remove_file(path).unwrap();
    }
}
