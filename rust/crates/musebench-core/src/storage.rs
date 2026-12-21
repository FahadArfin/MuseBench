//! Private storage inventory contracts, never filesystem or SQL capabilities.
use serde::{Deserialize, Deserializer, Serialize};

pub const MAX_PAGE_ROWS: usize = 200;
pub const MAX_RESPONSE_BYTES: usize = 1024 * 1024;
pub const MAX_CURSOR_BYTES: usize = 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum StoreId {
    Controller,
    WorkController,
    SitesController,
    SpacesHub,
    WorkDocuments,
    WorkAssets,
    WorkJournals,
    WorkJobs,
    SourceObjects,
    CodeImages,
    SitesLibrary,
    SitesBundles,
    Finance,
    BrowserLogin,
    CodeBilling,
    DiscoveryOauth,
    SpacesConnections,
    SitesHosting,
    MobilePairing,
    NativeControl,
    Preferences,
    ExternalReferences,
    OtherPreserved,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ControllerTable {
    App,
    Projects,
    Tasks,
    Baselines,
    Checkpoints,
    RestoreOperations,
    ChatHistory,
    HistoryCoverage,
    HistoryTerms,
    HistoryImages,
    CodeDrafts,
    SavedPrompts,
    CapturedOutputs,
    ExecutionReceipts,
    ActivityInbox,
    AnalyticsChats,
    AnalyticsEvents,
    RunChanges,
    ImportedChats,
    CodeSchedules,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum StorageErrorCode {
    Invalid,
    PathUnsafe,
    Busy,
    StaleOwner,
    Unsupported,
    Corrupt,
    Conflict,
    Cancelled,
    Unknown,
    Io,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String")]
pub struct BoundCursor(String);
impl TryFrom<String> for BoundCursor {
    type Error = &'static str;
    fn try_from(value: String) -> Result<Self, Self::Error> {
        if value.is_empty() || value.len() > MAX_CURSOR_BYTES {
            return Err("invalid storage cursor");
        }
        Ok(Self(value))
    }
}
impl BoundCursor {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

// Missing and explicit null are distinct: these fields must occur on the wire.
fn nullable<'de, D, T>(d: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(d)
}
fn version<'de, D: Deserializer<'de>>(d: D) -> Result<u8, D::Error> {
    let value = u8::deserialize(d)?;
    if value == 1 {
        Ok(value)
    } else {
        Err(serde::de::Error::custom("unsupported schema version"))
    }
}
fn page_limit<'de, D: Deserializer<'de>>(d: D) -> Result<u16, D::Error> {
    let value = u16::deserialize(d)?;
    if value > 0 && usize::from(value) <= MAX_PAGE_ROWS {
        Ok(value)
    } else {
        Err(serde::de::Error::custom("invalid page limit"))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TablePageRequest {
    pub table: ControllerTable,
    #[serde(deserialize_with = "nullable")]
    pub cursor: Option<BoundCursor>,
    #[serde(deserialize_with = "page_limit")]
    pub limit: u16,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "lowercase",
    deny_unknown_fields,
    try_from = "RawSqlValue"
)]
pub enum SqlValue {
    Null,
    Integer { value: String },
    Real { value: f64 },
    Text { value: String },
    Blob { value: String },
}
#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "lowercase", deny_unknown_fields)]
enum RawSqlValue {
    Null {},
    Integer { value: String },
    Real { value: f64 },
    Text { value: String },
    Blob { value: String },
}
fn decimal_i64(value: &str) -> bool {
    value.parse::<i64>().is_ok_and(|v| v.to_string() == value)
}
fn base64(value: &str) -> bool {
    if !value.len().is_multiple_of(4) {
        return false;
    }
    let plain = value.trim_end_matches('=');
    let padding = value.len() - plain.len();
    if padding > 2
        || !plain
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'+' || b == b'/')
    {
        return false;
    }
    let digit = |b: u8| match b {
        b'A'..=b'Z' => b - b'A',
        b'a'..=b'z' => b - b'a' + 26,
        b'0'..=b'9' => b - b'0' + 52,
        b'+' => 62,
        b'/' => 63,
        _ => 255,
    };
    match padding {
        0 => true,
        1 => plain.as_bytes().last().is_some_and(|b| digit(*b) % 4 == 0),
        2 => plain.as_bytes().last().is_some_and(|b| digit(*b) % 16 == 0),
        _ => false,
    }
}
impl TryFrom<RawSqlValue> for SqlValue {
    type Error = &'static str;
    fn try_from(raw: RawSqlValue) -> Result<Self, Self::Error> {
        match raw {
            RawSqlValue::Null {} => Ok(Self::Null),
            RawSqlValue::Integer { value } if decimal_i64(&value) => Ok(Self::Integer { value }),
            RawSqlValue::Real { value } if value.is_finite() => Ok(Self::Real { value }),
            RawSqlValue::Text { value } => Ok(Self::Text { value }),
            RawSqlValue::Blob { value } if base64(&value) => Ok(Self::Blob { value }),
            _ => Err("invalid SQL cell"),
        }
    }
}
fn rowid<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let value = Option::<String>::deserialize(d)?;
    if value.as_ref().is_some_and(|v| !decimal_i64(v)) {
        return Err(serde::de::Error::custom("invalid rowid"));
    }
    Ok(value)
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SqlRow {
    #[serde(deserialize_with = "rowid")]
    pub rowid: Option<String>,
    pub values: Vec<SqlValue>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", try_from = "RawTablePage")]
pub struct TablePage {
    pub rows: Vec<SqlRow>,
    pub next_cursor: Option<BoundCursor>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RawTablePage {
    rows: Vec<SqlRow>,
    #[serde(deserialize_with = "nullable")]
    next_cursor: Option<BoundCursor>,
}
impl TryFrom<RawTablePage> for TablePage {
    type Error = &'static str;
    fn try_from(raw: RawTablePage) -> Result<Self, Self::Error> {
        let page = Self {
            rows: raw.rows,
            next_cursor: raw.next_cursor,
        };
        if page.rows.len() > MAX_PAGE_ROWS
            || serde_json::to_vec(&page).map_err(|_| "invalid page")?.len() > MAX_RESPONSE_BYTES
        {
            return Err("invalid page size");
        }
        Ok(page)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SchemaObject {
    #[serde(rename = "type")]
    pub object_type: String,
    pub name: String,
    pub table_name: String,
    #[serde(deserialize_with = "nullable")]
    pub sql: Option<String>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TableCount {
    pub name: String,
    pub row_count: String,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SchemaInventory {
    #[serde(deserialize_with = "version")]
    pub schema_version: u8,
    pub store_id: StoreId,
    pub sqlite_version: String,
    pub journal_mode: String,
    pub user_version: i32,
    pub ddl_fingerprint: String,
    pub objects: Vec<SchemaObject>,
    pub tables: Vec<TableCount>,
    pub unsupported_objects: Vec<String>,
}
impl SchemaInventory {
    /// Necessary compatibility condition, not a complete write-open approval.
    pub fn require_supported(&self) -> Result<(), StorageErrorCode> {
        if self.unsupported_objects.is_empty() {
            Ok(())
        } else {
            Err(StorageErrorCode::Unsupported)
        }
    }
}
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Disposition {
    Snapshot,
    PreserveOpaque,
    Regenerate,
    ReauthRequired,
    ExternalReference,
}
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StoreKind {
    Sqlite,
    Files,
    Encrypted,
    Ephemeral,
    External,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StoreDescriptor {
    pub store_id: StoreId,
    pub kind: StoreKind,
    pub relative_paths: Vec<String>,
    pub owner: String,
    #[serde(deserialize_with = "nullable")]
    pub format_version: Option<u32>,
    pub disposition: Disposition,
    pub required: bool,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StoreInventory {
    #[serde(deserialize_with = "version")]
    pub schema_version: u8,
    pub fixture_id: String,
    pub registry_fingerprint: String,
    pub stores: Vec<StoreDescriptor>,
    pub unknown_paths: Vec<String>,
}

/// Journal protocol states; these do not represent a SQLite schema version.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StageState {
    Inventoried,
    Leased,
    Quiesced,
    Snapshotted,
    Validated,
    Migrated,
    Ready,
    Interrupted,
    Failed,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StageValidationReceipt {
    #[serde(deserialize_with = "version")]
    pub schema_version: u8,
    pub transaction_id: String,
    pub source_generation: String,
    pub source_manifest_sha256: String,
    pub stage_manifest_sha256: String,
    pub migration_id: String,
    pub min_reader_version: u32,
    pub status: StageState,
    pub journal_head_hash: String,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StageRecovery {
    #[serde(deserialize_with = "version")]
    pub schema_version: u8,
    pub transaction_id: String,
    pub source_generation: String,
    pub status: StageState,
    pub journal_head_hash: String,
    pub promotable: bool,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RollbackPlan {
    #[serde(deserialize_with = "version")]
    pub schema_version: u8,
    pub transaction_id: String,
    pub expected_generation: String,
    pub predecessor_hash: String,
    pub divergent: bool,
    pub merged: bool,
    pub min_reader_version: u32,
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn table_requests_are_closed_and_bounded() {
        let request: TablePageRequest =
            serde_json::from_str(r#"{"table":"tasks","cursor":null,"limit":200}"#).unwrap();
        assert_eq!(
            serde_json::to_value(request).unwrap()["cursor"],
            serde_json::Value::Null
        );
        for bad in [
            r#"{"table":"sqlite_schema","cursor":null,"limit":1}"#.to_string(),
            r#"{"table":"tasks","cursor":null,"limit":201}"#.to_string(),
            r#"{"table":"tasks","limit":1}"#.to_string(),
            r#"{"table":"tasks","cursor":null,"limit":1,"sql":"SELECT 1"}"#.to_string(),
            format!(
                r#"{{"table":"tasks","cursor":"{}","limit":1}}"#,
                "x".repeat(1025)
            ),
        ] {
            assert!(
                serde_json::from_str::<TablePageRequest>(&bad).is_err(),
                "accepted invalid request"
            );
        }
    }
    #[test]
    fn typed_rows_preserve_raw_cells_and_null() {
        let raw = r#"{"rows":[{"rowid":"9007199254740993","values":[{"type":"integer","value":"9223372036854775807"},{"type":"blob","value":"AP8="},{"type":"null"},{"type":"text","value":"{broken JSON "},{"type":"real","value":1.5}]}],"nextCursor":null}"#;
        let page: TablePage = serde_json::from_str(raw).unwrap();
        assert_eq!(
            serde_json::to_value(page).unwrap(),
            serde_json::from_str::<serde_json::Value>(raw).unwrap()
        );
        for bad in [
            r#"{"type":"integer","value":9007199254740993}"#,
            r#"{"type":"integer","value":"9223372036854775808"}"#,
            r#"{"type":"null","value":null}"#,
            r#"{"type":"blob","value":"not base64?"}"#,
        ] {
            assert!(serde_json::from_str::<SqlValue>(bad).is_err());
        }
    }
    #[test]
    fn schema_and_registry_reject_unknown_fields() {
        let schema = r#"{"schemaVersion":1,"storeId":"controller","sqliteVersion":"3.50.0","journalMode":"delete","userVersion":37,"ddlFingerprint":"abc","objects":[{"type":"table","name":"tasks","tableName":"tasks","sql":null}],"tables":[{"name":"tasks","rowCount":"0"}],"unsupportedObjects":[]}"#;
        let dto: SchemaInventory = serde_json::from_str(schema).unwrap();
        assert_eq!(
            serde_json::to_value(dto).unwrap(),
            serde_json::from_str::<serde_json::Value>(schema).unwrap()
        );
        let bad = schema.replace("\"sql\":null", "\"sql\":null,\"extra\":true");
        assert!(serde_json::from_str::<SchemaInventory>(&bad).is_err());
        assert!(serde_json::from_str::<StoreId>("\"../../private\"").is_err());
    }

    #[test]
    fn real_node_fixture_round_trips_through_rust() {
        // Real node:sqlite output is the wire oracle; no production/profile data.
        let script = r#"
import {mkdtempSync,writeFileSync,rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import path from 'node:path';
import {DatabaseSync} from 'node:sqlite';
import {openMigrationFixture} from './src/migration/contracts.mjs';
import {inventoryProfile} from './src/migration/store-registry.mjs';
import {openControllerInspection,inventoryController,readTablePage} from './src/controller/storage-service.mjs';
const root=mkdtempSync(path.join(tmpdir(),'musebench-storage-wire-'));
let db,owner;
try {
 writeFileSync(path.join(root,'migration-fixture.json'),JSON.stringify({schemaVersion:1,purpose:'MuseBench disposable storage migration fixture'}));
 db=new DatabaseSync(path.join(root,'musebench.sqlite'));
 db.exec("CREATE TABLE tasks(id TEXT PRIMARY KEY,raw TEXT,n INTEGER,b BLOB,r REAL); INSERT INTO tasks(rowid,id,raw,n,b,r) VALUES(9007199254740993,'a','{invalid',9223372036854775807,X'00FF',1.5); CREATE TABLE unknown(x);");db.close();db=null;
 const capability=openMigrationFixture(root);owner=openControllerInspection(capability,{storeId:'controller'});
 console.log(JSON.stringify({schema:inventoryController(owner),profile:inventoryProfile(capability),page:readTablePage(owner,{table:'tasks',cursor:null,limit:200})}));
} finally {owner?.close();db?.close();if(!root.startsWith(path.resolve(tmpdir())+path.sep))throw Error('unsafe cleanup');rmSync(root,{recursive:true,force:true});}
"#;
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
        let output = std::process::Command::new("node")
            .args(["--input-type=module", "-e", script])
            .current_dir(root)
            .output()
            .expect("fixture Node runtime");
        assert!(
            output.status.success(),
            "fixture failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let source: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        let schema: SchemaInventory = serde_json::from_value(source["schema"].clone()).unwrap();
        assert_eq!(
            schema.require_supported(),
            Err(StorageErrorCode::Unsupported)
        );
        assert_eq!(serde_json::to_value(schema).unwrap(), source["schema"]);
        let profile: StoreInventory = serde_json::from_value(source["profile"].clone()).unwrap();
        assert_eq!(serde_json::to_value(profile).unwrap(), source["profile"]);
        let page: TablePage = serde_json::from_value(source["page"].clone()).unwrap();
        assert_eq!(page.rows[0].rowid.as_deref(), Some("9007199254740993"));
        assert_eq!(serde_json::to_value(page).unwrap(), source["page"]);
    }

    #[test]
    fn oversized_and_missing_nullable_responses_are_rejected() {
        let row = serde_json::json!({"rowid":null,"values":[{"type":"text","value":"x".repeat(MAX_RESPONSE_BYTES)}]});
        assert!(serde_json::from_value::<TablePage>(
            serde_json::json!({"rows":[row],"nextCursor":null})
        )
        .is_err());
        assert!(serde_json::from_value::<TablePage>(serde_json::json!({"rows":vec![serde_json::json!({"rowid":null,"values":[]});201],"nextCursor":null})).is_err());
        assert!(serde_json::from_str::<TablePage>(r#"{"rows":[]}"#).is_err());
        assert!(serde_json::from_str::<SqlRow>(r#"{"values":[]}"#).is_err());
    }
}
