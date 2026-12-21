//! A bounded, inert report attached as a standard single-entry stored ZIP.
//! No executable content, archive extraction, or external data is required.
use serde::{Deserialize, Serialize};

pub const NAME: &str = "MuseBench Office conversion report.zip";
pub const MAX_ARCHIVE: usize = 64 * 1024;
const ENTRY: &[u8] = b"office-conversion-report.json";
const LIMIT: usize = 16 * 1024;
const INVALID: &str = "The saved Office conversion report could not be verified.";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Report {
    version: u8,
    pub original_sha256: String,
    pub original_media_type: String,
    pub summary: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub table_grids: Vec<super::slide_layout::TableGrid>,
}

impl Report {
    pub fn new(original_sha256: &str, original_media_type: &str, summary: &str) -> Result<Self, &'static str> {
        let report = Self { version: 1, original_sha256: original_sha256.into(),
            original_media_type: original_media_type.into(), summary: summary.into(), table_grids: Vec::new() };
        report.validate()?;
        Ok(report)
    }

    pub fn with_table_grids(mut self, grids: Vec<super::slide_layout::TableGrid>) -> Result<Self, &'static str> {
        if grids.is_empty() {
            self.validate()?;
            return if self.version == 1 { Ok(self) } else { Err(INVALID) };
        }
        self.version = if grids.iter().any(|grid| !grid.merges.is_empty()) { 3 } else { 2 };
        self.table_grids = grids;
        self.validate()?;
        Ok(self)
    }

    fn validate(&self) -> Result<(), &'static str> {
        let valid_layout = match self.version {
            1 => self.table_grids.is_empty(),
            2 | 3 => self.original_media_type == "application/vnd.openxmlformats-officedocument.presentationml.presentation"
                && !self.table_grids.is_empty()
                && self.table_grids.iter().any(|grid| !grid.merges.is_empty()) == (self.version == 3)
                && super::slide_layout::valid_grids(&self.table_grids),
            _ => false,
        };
        if !valid_layout || self.original_sha256.len() != 64
            || !self.original_sha256.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            || !matches!(self.original_media_type.as_str(),
                "application/vnd.openxmlformats-officedocument.wordprocessingml.document"
                | "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"
                | "application/vnd.openxmlformats-officedocument.presentationml.presentation")
            || self.summary.trim().is_empty() || self.summary.len() > LIMIT
            || self.summary.chars().any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t')) {
            return Err(INVALID);
        }
        Ok(())
    }

    pub fn encode(&self) -> Result<Vec<u8>, &'static str> {
        self.validate()?;
        let payload = serde_json::to_vec(self).map_err(|_| INVALID)?;
        let size = u32::try_from(payload.len()).map_err(|_| INVALID)?;
        let mut crc = flate2::Crc::new();
        crc.update(&payload);
        let sizes = [crc.sum(), size, size];
        let name_len = ENTRY.len() as u16;
        let mut bytes = Vec::new();
        u32s(&mut bytes, &[0x04034b50]);
        u16s(&mut bytes, &[20, 0, 0, 0, 33]);
        u32s(&mut bytes, &sizes);
        u16s(&mut bytes, &[name_len, 0]);
        bytes.extend_from_slice(ENTRY);
        bytes.extend_from_slice(&payload);
        let directory = bytes.len() as u32;
        u32s(&mut bytes, &[0x02014b50]);
        u16s(&mut bytes, &[20, 20, 0, 0, 0, 33]);
        u32s(&mut bytes, &sizes);
        u16s(&mut bytes, &[name_len, 0, 0, 0, 0]);
        u32s(&mut bytes, &[0, 0]);
        bytes.extend_from_slice(ENTRY);
        let directory_size = bytes.len() as u32 - directory;
        u32s(&mut bytes, &[0x06054b50]);
        u16s(&mut bytes, &[0, 0, 1, 1]);
        u32s(&mut bytes, &[directory_size, directory]);
        u16s(&mut bytes, &[0]);
        if bytes.len() > MAX_ARCHIVE { return Err(INVALID); }
        Ok(bytes)
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, &'static str> {
        if bytes.len() > MAX_ARCHIVE || !bytes.starts_with(b"PK\x03\x04")
            || bytes.get(30..30 + ENTRY.len()) != Some(ENTRY) { return Err(INVALID); }
        let size = u32::from_le_bytes(bytes.get(18..22).ok_or(INVALID)?.try_into().map_err(|_| INVALID)?) as usize;
        if size > MAX_ARCHIVE { return Err(INVALID); }
        let start = 30 + ENTRY.len();
        let result: Self = serde_json::from_slice(bytes.get(start..start + size).ok_or(INVALID)?)
            .map_err(|_| INVALID)?;
        // Re-encoding validates the schema and every ZIP field, including the
        // checksum, directory, exact entry name and lack of extra entries.
        if result.encode()?.as_slice() != bytes { return Err(INVALID); }
        Ok(result)
    }
}

fn u16s(out: &mut Vec<u8>, numbers: &[u16]) {
    for number in numbers { out.extend_from_slice(&number.to_le_bytes()); }
}
fn u32s(out: &mut Vec<u8>, numbers: &[u32]) {
    for number in numbers { out.extend_from_slice(&number.to_le_bytes()); }
}

#[cfg(test)]
#[test]
fn office_conversion_report_roundtrip_and_exact_archive_validation() {
    let media = "application/vnd.openxmlformats-officedocument.wordprocessingml.document";
    let report = Report::new(&"a".repeat(64), media, "Merged cells expanded.\nOriginal retained.").unwrap();
    let bytes = report.encode().unwrap();
    assert_eq!(Report::decode(&bytes).unwrap(), report);
    let mut altered = bytes.clone();
    altered[14] ^= 1; // local CRC
    assert!(Report::decode(&altered).is_err());
    let mut extra = bytes.clone();
    extra.push(0);
    assert!(Report::decode(&extra).is_err());
    assert!(Report::new(&"a".repeat(64), media, &"x".repeat(LIMIT + 1)).is_err());
    assert!(Report::new(&"G".repeat(64), media, "Visible summary").is_err());
}

#[cfg(test)]
#[test]
fn table_grids_require_v2_valid_presentation_and_v1_bytes_stay_unchanged() {
    let pptx = "application/vnd.openxmlformats-officedocument.presentationml.presentation";
    let docx = "application/vnd.openxmlformats-officedocument.wordprocessingml.document";
    let v1 = Report::new(&"a".repeat(64), pptx, "Original retained.").unwrap();
    let encoded = v1.encode().unwrap();
    let payload = br#"{"version":1,"original_sha256":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","original_media_type":"application/vnd.openxmlformats-officedocument.presentationml.presentation","summary":"Original retained."}"#;
    let start = 30 + ENTRY.len();
    assert_eq!(&encoded[start..start + payload.len()], payload);
    assert_eq!(Report::decode(&encoded).unwrap(), v1);
    let grid = super::slide_layout::TableGrid { ordinal: 1, columns: vec![100, 200], rows: vec![300, 400], merges: vec![] };
    let v2 = v1.clone().with_table_grids(vec![grid.clone()]).unwrap();
    let v2_bytes = v2.encode().unwrap();
    let v2_payload = br#"{"version":2,"original_sha256":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","original_media_type":"application/vnd.openxmlformats-officedocument.presentationml.presentation","summary":"Original retained.","table_grids":[{"ordinal":1,"columns":[100,200],"rows":[300,400]}]}"#;
    assert_eq!(&v2_bytes[start..start + v2_payload.len()], v2_payload);
    assert_eq!(Report::decode(&v2_bytes).unwrap(), v2);
    let mut merged = grid.clone();
    merged.merges.push(super::slide_layout::TableMerge { row: 0, col: 0, width: 2, height: 1 });
    let v3 = v1.clone().with_table_grids(vec![merged.clone()]).unwrap();
    assert_eq!(v3.version, 3);
    assert_eq!(Report::decode(&v3.encode().unwrap()).unwrap(), v3);
    let mut wrong_version = v3.clone(); wrong_version.version = 2;
    assert!(wrong_version.encode().is_err());
    wrong_version = v2.clone(); wrong_version.version = 3;
    assert!(wrong_version.encode().is_err());
    merged.merges[0].width = 3;
    assert!(v1.clone().with_table_grids(vec![merged]).is_err());
    assert_eq!(v1.clone().with_table_grids(vec![]).unwrap(), v1);
    assert!(Report::new(&"a".repeat(64), docx, "Original retained.").unwrap().with_table_grids(vec![grid.clone()]).is_err());
    let mut invalid = v1.clone(); invalid.version = 1; invalid.table_grids = vec![grid.clone()];
    assert!(invalid.encode().is_err());
    invalid.version = 2; invalid.table_grids.clear();
    assert!(invalid.encode().is_err());
    let mut broken = grid; broken.columns[0] = 0;
    assert!(v1.with_table_grids(vec![broken]).is_err());
}
