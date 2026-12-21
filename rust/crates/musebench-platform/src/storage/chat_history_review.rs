//! Compare retained message content and per-conversation order from the three
//! already qualified SQLite images. Only counts leave this module.
use rusqlite::{Connection, types::ValueRef};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    time::Instant,
};

const DDL: &str = "CREATE TABLE chat_history(seq INTEGER PRIMARY KEY AUTOINCREMENT,task_id TEXT NOT NULL,message_id TEXT NOT NULL,role TEXT NOT NULL,text TEXT NOT NULL,metadata TEXT NOT NULL,UNIQUE(task_id,message_id))";
const COVERAGE_DDL: &str =
    "CREATE TABLE history_coverage(task_id TEXT PRIMARY KEY,coverage TEXT NOT NULL)";
const IMPORT_DDL: &str = "CREATE TABLE imported_chats(id TEXT PRIMARY KEY,fingerprint TEXT NOT NULL UNIQUE,title TEXT NOT NULL,provenance TEXT NOT NULL,created_at TEXT NOT NULL)";
const PROMPT_DDL: &str =
    "CREATE TABLE saved_prompts(id TEXT PRIMARY KEY,owner_key TEXT NOT NULL,json TEXT NOT NULL)";
const SCHEDULE_DDL: &str = "CREATE TABLE code_schedules(id TEXT PRIMARY KEY,json TEXT NOT NULL)";
const MAX_ROWS: usize = 25_000;
const MAX_BYTES: usize = 48 * 1024 * 1024;
type Hash = [u8; 32];
type OwnerOrder = BTreeMap<Hash, Vec<Hash>>;

#[derive(Default)]
struct MessageRows {
    messages: BTreeMap<(Hash, Hash), Hash>,
    order: OwnerOrder,
    attachments: Option<BTreeMap<(Hash, Hash), Hash>>,
}

// Preserve the distinction between absent and present fields. The source
// retains prior metadata on updates, and does not establish that absent and
// empty arrays have the same meaning for every historical record.
fn attachment_hash(metadata: &str) -> Result<Option<Hash>, ()> {
    let mut value: serde_json::Value = serde_json::from_str(metadata).map_err(|_| ())?;
    let fields = value.as_object_mut().ok_or(())?;
    fields.retain(|name, _| matches!(name.as_str(), "images" | "annotations"));
    if fields.is_empty() {
        return Ok(None);
    }
    if fields.values().any(|field| !field.is_array()) {
        return Err(());
    }
    value.sort_all_objects();
    let bytes = serde_json::to_vec(&value).map_err(|_| ())?;
    Ok(Some(Sha256::digest(bytes).into()))
}

pub(super) struct Rows {
    history: Option<MessageRows>,
    coverage: Option<BTreeMap<Hash, Hash>>,
    imported: Option<BTreeMap<Hash, Hash>>,
    prompts: Option<BTreeMap<Hash, Hash>>,
    prompt_order: Option<OwnerOrder>,
    schedules: Option<BTreeMap<Hash, Hash>>,
    checkpoints: Option<BTreeMap<Hash, Hash>>,
    baselines: Option<BTreeMap<Hash, Hash>>,
    restores: Option<BTreeMap<Hash, Hash>>,
    executions: Option<BTreeMap<Hash, Hash>>,
}

fn read_text<'a>(value: ValueRef<'a>, remaining: &mut usize) -> Option<&'a str> {
    let ValueRef::Text(bytes) = value else {
        return None;
    };
    *remaining = remaining.checked_sub(bytes.len())?;
    std::str::from_utf8(bytes).ok()
}

fn key(text: &str) -> Option<Hash> {
    (!text.is_empty() && text.len() <= 1024 && !text.contains('\0'))
        .then(|| Sha256::digest(text.as_bytes()).into())
}

// The controller can create either table independently. An unsupported
// catalog leaves its own comparison unavailable while message rows remain usable.
fn catalog(
    db: &Connection,
    deadline: Instant,
    name: &str,
    ddl: &str,
    query: &str,
    fields: usize,
) -> Option<BTreeMap<Hash, Hash>> {
    let actual: String = db
        .query_row(
            "SELECT sql FROM sqlite_master WHERE type='table' AND name=?",
            [name],
            |r| r.get(0),
        )
        .ok()?;
    if actual != ddl || Instant::now() >= deadline {
        return None;
    }
    let mut stmt = db.prepare(query).ok()?;
    let mut cursor = stmt.query([]).ok()?;
    let mut rows = BTreeMap::new();
    let mut bytes = 8 * 1024 * 1024;
    while let Some(row) = cursor.next().ok()? {
        if rows.len() >= MAX_ROWS || Instant::now() >= deadline {
            return None;
        }
        let id = key(read_text(row.get_ref(0).ok()?, &mut bytes)?)?;
        let mut hash = Sha256::new();
        for index in 1..=fields {
            let field = read_text(row.get_ref(index).ok()?, &mut bytes)?;
            hash.update((field.len() as u64).to_le_bytes());
            hash.update(field.as_bytes());
        }
        if rows.insert(id, hash.finalize().into()).is_some() {
            return None;
        }
    }
    Some(rows)
}

fn read_messages(db: &Connection, deadline: Instant) -> Option<MessageRows> {
    let ddl: String = db
        .query_row(
            "SELECT sql FROM sqlite_master WHERE type='table' AND name='chat_history'",
            [],
            |r| r.get(0),
        )
        .ok()?;
    if ddl != DDL || Instant::now() >= deadline {
        return None;
    }
    let mut stmt = db.prepare("SELECT task_id,message_id,role,text,metadata FROM chat_history ORDER BY seq LIMIT 25001").ok()?;
    let mut cursor = stmt.query([]).ok()?;
    let mut result = MessageRows { attachments: Some(BTreeMap::new()), ..MessageRows::default() };
    let mut remaining = MAX_BYTES;
    while let Some(row) = cursor.next().ok()? {
        if result.messages.len() >= MAX_ROWS || Instant::now() >= deadline {
            return None;
        }
        let task = key(read_text(row.get_ref(0).ok()?, &mut remaining)?)?;
        let id = key(read_text(row.get_ref(1).ok()?, &mut remaining)?)?;
        let role = read_text(row.get_ref(2).ok()?, &mut remaining)?;
        let text = read_text(row.get_ref(3).ok()?, &mut remaining)?;
        let metadata = read_text(row.get_ref(4).ok()?, &mut remaining)?;
        if !matches!(role, "user" | "assistant" | "system") {
            return None;
        }
        if let Some(rows) = result.attachments.as_mut() {
            match attachment_hash(metadata) {
                Ok(Some(hash)) => { rows.insert((task, id), hash); }
                Ok(None) => {}
                Err(()) => result.attachments = None,
            }
        }
        let mut hash = Sha256::new();
        for field in [role, text, metadata] {
            hash.update((field.len() as u64).to_le_bytes());
            hash.update(field.as_bytes());
        }
        if result
            .messages
            .insert((task, id), hash.finalize().into())
            .is_some()
        {
            return None;
        }
        result.order.entry(task).or_default().push(id);
    }
    Some(result)
}

// The original prompt shelf orders by descending rowid within each owner.
// Rebuilding a database may renumber every row without changing that order.
fn prompt_order(db: &Connection, deadline: Instant) -> Option<OwnerOrder> {
    let mut stmt = db
        .prepare("SELECT owner_key,id FROM saved_prompts ORDER BY rowid DESC LIMIT 25001")
        .ok()?;
    let mut cursor = stmt.query([]).ok()?;
    let mut remaining = 8 * 1024 * 1024;
    let mut count = 0;
    let mut order = OwnerOrder::new();
    while let Some(row) = cursor.next().ok()? {
        if count >= MAX_ROWS || Instant::now() >= deadline {
            return None;
        }
        let owner = key(read_text(row.get_ref(0).ok()?, &mut remaining)?)?;
        let id = key(read_text(row.get_ref(1).ok()?, &mut remaining)?)?;
        order.entry(owner).or_default().push(id);
        count += 1;
    }
    Some(order)
}

pub(super) fn read(db: &Connection, deadline: Instant) -> Option<Rows> {
    let history = read_messages(db, deadline);
    let coverage = catalog(
        db,
        deadline,
        "history_coverage",
        COVERAGE_DDL,
        "SELECT task_id,coverage FROM history_coverage LIMIT 25001",
        1,
    );
    let imported = catalog(
        db,
        deadline,
        "imported_chats",
        IMPORT_DDL,
        "SELECT id,fingerprint,title,provenance,created_at FROM imported_chats LIMIT 25001",
        4,
    );
    let prompts = catalog(
        db,
        deadline,
        "saved_prompts",
        PROMPT_DDL,
        "SELECT id,owner_key,json FROM saved_prompts LIMIT 25001",
        2,
    );
    let schedules = catalog(
        db,
        deadline,
        "code_schedules",
        SCHEDULE_DDL,
        "SELECT id,json FROM code_schedules LIMIT 25001",
        1,
    );
    let prompt_order = prompts.as_ref().and_then(|_| prompt_order(db, deadline));
    let checkpoints = catalog(
        db,
        deadline,
        "checkpoints",
        "CREATE TABLE checkpoints(id TEXT PRIMARY KEY,task_id TEXT NOT NULL,revision TEXT NOT NULL,json TEXT NOT NULL)",
        "SELECT id,task_id,revision,json FROM checkpoints LIMIT 25001",
        3,
    );
    let baselines = catalog(
        db,
        deadline,
        "baselines",
        "CREATE TABLE baselines(task_id TEXT PRIMARY KEY,revision TEXT NOT NULL,json TEXT NOT NULL)",
        "SELECT task_id,revision,json FROM baselines LIMIT 25001",
        2,
    );
    let restores = catalog(
        db,
        deadline,
        "restore_operations",
        "CREATE TABLE restore_operations(id TEXT PRIMARY KEY, task_id TEXT NOT NULL, json TEXT NOT NULL)",
        "SELECT id,task_id,json FROM restore_operations LIMIT 25001",
        2,
    );
    let executions = catalog(
        db,
        deadline,
        "execution_receipts",
        "CREATE TABLE execution_receipts(id TEXT PRIMARY KEY,task_id TEXT NOT NULL,json TEXT NOT NULL)",
        "SELECT id,task_id,json FROM execution_receipts LIMIT 25001",
        2,
    );
    (Instant::now() < deadline).then_some(Rows {
        history,
        coverage,
        imported,
        prompts,
        prompt_order,
        schedules,
        checkpoints,
        baselines,
        restores,
        executions,
    })
}

// Ignore insertions, deletions and absolute SQLite sequence numbers when testing
// whether messages present on both sides have changed their relative order.
fn reordered(a: &OwnerOrder, b: &OwnerOrder) -> usize {
    a.iter()
        .filter(|(task, ids)| {
            let Some(other) = b.get(*task) else {
                return false;
            };
            if *ids == other {
                return false;
            }
            let here: BTreeSet<_> = ids.iter().collect();
            let there: BTreeSet<_> = other.iter().collect();
            let first = ids.iter().filter(|id| there.contains(*id));
            let second = other.iter().filter(|id| here.contains(*id));
            !first.eq(second)
        })
        .count()
}

pub(super) fn compare(
    base: Option<&Rows>,
    original: Option<&Rows>,
    candidate: Option<&Rows>,
) -> String {
    let (Some(base), Some(original), Some(candidate)) = (base, original, candidate) else {
        return "Saved chat history comparison unavailable for one or more database images.".into();
    };
    let messages = match (&base.history, &original.history, &candidate.history) {
        (Some(a), Some(b), Some(c)) => {
            let content = super::controller_membership_review::changes(
                "Saved messages",
                &a.messages,
                &b.messages,
                &c.messages,
            );
            format!(
                "{content}\nConversations with reordered shared messages compared with the sealed copy: original {}, candidate {}. The two branches differ in shared-message order in {} conversations. Content comparisons include the exact stored role, text and metadata bytes.\n{}",
                reordered(&a.order, &b.order),
                reordered(&a.order, &c.order),
                reordered(&b.order, &c.order),
                match (&a.attachments, &b.attachments, &c.attachments) {
                    (Some(a), Some(b), Some(c)) => format!("{} Object field order is ignored; array order and absent fields are preserved. Attachment targets are not verified.", super::controller_membership_review::changes("Stored message image and annotation metadata", a, b, c)),
                    _ => "Stored message image and annotation metadata comparison unavailable: malformed or unsupported metadata on at least one side.".into(),
                }
            )
        }
        _ => "Saved message contents and order unavailable for one or more database images.".into(),
    };
    let compare_catalog = |name,
                           a: &Option<BTreeMap<Hash, Hash>>,
                           b: &Option<BTreeMap<Hash, Hash>>,
                           c: &Option<BTreeMap<Hash, Hash>>| {
        match (a, b, c) {
            (Some(a), Some(b), Some(c)) => {
                super::controller_membership_review::changes(name, a, b, c)
            }
            _ => format!("{name}: one or more stored catalogs were unavailable."),
        }
    };
    let coverage = compare_catalog(
        "Stored history coverage records",
        &base.coverage,
        &original.coverage,
        &candidate.coverage,
    );
    let imported = compare_catalog(
        "Saved imported conversation records",
        &base.imported,
        &original.imported,
        &candidate.imported,
    );
    let prompts = compare_catalog(
        "Saved prompt records",
        &base.prompts,
        &original.prompts,
        &candidate.prompts,
    );
    let schedules = compare_catalog(
        "Scheduled chat records",
        &base.schedules,
        &original.schedules,
        &candidate.schedules,
    );
    let shelf_order = match (
        &base.prompt_order,
        &original.prompt_order,
        &candidate.prompt_order,
    ) {
        (Some(a), Some(b), Some(c)) => format!(
            "Prompt shelves with reordered shared prompts compared with the sealed copy: original {}, candidate {}. The two branches differ in shared-prompt order in {} shelves.",
            reordered(a, b),
            reordered(a, c),
            reordered(b, c)
        ),
        _ => "Saved prompt order unavailable for one or more database images.".into(),
    };
    [
        messages, coverage, imported, prompts, shelf_order, schedules,
        compare_catalog("Saved checkpoints", &base.checkpoints, &original.checkpoints, &candidate.checkpoints),
        compare_catalog("Saved task baselines", &base.baselines, &original.baselines, &candidate.baselines),
        compare_catalog("Recorded restore operations", &base.restores, &original.restores, &candidate.restores),
        compare_catalog("Recorded execution receipts", &base.executions, &original.executions, &candidate.executions),
        "Imported records include the fingerprint, title, provenance and creation time. Saved prompts include their owner and stored draft. Scheduled chats include their saved settings and run history. Search indexes and attachment files require separate review.".into(),
    ].join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn metadata_snapshot(metadata: &str) -> Rows {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(DDL).unwrap();
        db.execute(
            "INSERT INTO chat_history(task_id,message_id,role,text,metadata) VALUES('private task','private message','user','private text',?)",
            [metadata],
        ).unwrap();
        read(&db, Instant::now() + Duration::from_secs(2)).unwrap()
    }

    #[test]
    fn structured_attachment_changes_compare_independent_images_without_disclosure() {
        let base = metadata_snapshot(r#"{"images":[{"id":"private image","name":"before"}],"annotations":[]}"#);
        let original = metadata_snapshot(r#"{"annotations":[],"images":[{"name":"before","id":"private image"}]}"#);
        let candidate = metadata_snapshot(r#"{"images":[{"id":"private image","name":"after"}],"annotations":[]}"#);
        let report = compare(Some(&base), Some(&original), Some(&candidate));
        assert!(report.contains("Stored message image and annotation metadata: 1 identities; 0 unchanged, 0 original-only changes, 1 candidate-only changes"));
        assert!(!report.contains("private") && !report.contains("before") && !report.contains("after"));
        let malformed = metadata_snapshot(r#"{"images":null}"#);
        let report = compare(Some(&base), Some(&original), Some(&malformed));
        assert!(report.contains("metadata comparison unavailable"));
        assert!(report.contains("Saved messages:"));
        assert_eq!(attachment_hash(r#"{"source":"other metadata"}"#), Ok(None));
        assert_ne!(attachment_hash("{}"), attachment_hash(r#"{"images":[]}"#));
        assert_ne!(attachment_hash(r#"{"images":[1,2]}"#), attachment_hash(r#"{"images":[2,1]}"#));
    }

    #[test]
    fn compares_prompt_shelf_order_and_detached_recovery_records() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(PROMPT_DDL).unwrap();
        db.execute_batch("CREATE TABLE checkpoints(id TEXT PRIMARY KEY,task_id TEXT NOT NULL,revision TEXT NOT NULL,json TEXT NOT NULL);
            CREATE TABLE baselines(task_id TEXT PRIMARY KEY,revision TEXT NOT NULL,json TEXT NOT NULL);
            CREATE TABLE restore_operations(id TEXT PRIMARY KEY, task_id TEXT NOT NULL, json TEXT NOT NULL);
            CREATE TABLE execution_receipts(id TEXT PRIMARY KEY,task_id TEXT NOT NULL,json TEXT NOT NULL);
            INSERT INTO saved_prompts VALUES ('a','private shelf','{}'),('b','private shelf','{}');
            INSERT INTO checkpoints VALUES ('c','t','rev1','private checkpoint');
            INSERT INTO baselines VALUES ('t','rev1','{}');
            INSERT INTO restore_operations VALUES ('r','t','{}');
            INSERT INTO execution_receipts VALUES ('e','t','{}');").unwrap();
        let snapshot = || read(&db, Instant::now() + Duration::from_secs(2)).unwrap();
        let base = snapshot();
        db.execute_batch(
            "INSERT INTO saved_prompts VALUES ('extra','private shelf','{}');
            UPDATE checkpoints SET revision='rev2';
            UPDATE baselines SET json='private changed baseline';",
        )
        .unwrap();
        let original = snapshot();
        db.execute_batch(
            "DELETE FROM saved_prompts WHERE id='extra';
            UPDATE saved_prompts SET rowid=20 WHERE id='a';
            UPDATE checkpoints SET revision='rev1';
            UPDATE baselines SET json='{}';
            UPDATE execution_receipts SET task_id='other';
            DELETE FROM restore_operations;",
        )
        .unwrap();
        let candidate = snapshot();
        let review = compare(Some(&base), Some(&original), Some(&candidate));
        assert!(review.contains("Prompt shelves with reordered shared prompts compared with the sealed copy: original 0, candidate 1"));
        for catalog in ["Saved checkpoints", "Saved task baselines"] {
            assert!(review.contains(&format!(
                "{catalog}: 1 identities; 0 unchanged, 1 original-only changes"
            )));
        }
        for catalog in ["Recorded execution receipts", "Recorded restore operations"] {
            assert!(review.contains(&format!("{catalog}: 1 identities; 0 unchanged, 0 original-only changes, 1 candidate-only changes")));
        }
        assert!(!review.contains("private"));
    }

    #[test]
    fn reads_saved_prompt_ownership_and_schedule_settings_without_chat_history() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(PROMPT_DDL).unwrap();
        db.execute_batch(SCHEDULE_DDL).unwrap();
        db.execute(
            "INSERT INTO saved_prompts VALUES('p','owner A','private draft')",
            [],
        )
        .unwrap();
        db.execute(
            "INSERT INTO code_schedules VALUES('s','private schedule')",
            [],
        )
        .unwrap();
        let read_current = || read(&db, Instant::now() + Duration::from_secs(2)).unwrap();
        let base = read_current();
        db.execute("UPDATE saved_prompts SET owner_key='owner B'", [])
            .unwrap();
        let original = read_current();
        db.execute("UPDATE saved_prompts SET owner_key='owner A'", [])
            .unwrap();
        db.execute(
            "UPDATE code_schedules SET json='different private schedule'",
            [],
        )
        .unwrap();
        let candidate = read_current();
        let result = compare(Some(&base), Some(&original), Some(&candidate));
        assert!(result.contains("Saved message contents and order unavailable"));
        assert!(
            result.contains(
                "Saved prompt records: 1 identities; 0 unchanged, 1 original-only changes"
            )
        );
        assert!(result.contains("Scheduled chat records: 1 identities; 0 unchanged, 0 original-only changes, 1 candidate-only changes"));
        assert!(
            !result.contains("owner A")
                && !result.contains("private draft")
                && !result.contains("private schedule")
        );
    }

    fn snapshot(messages: &[(&str, &str)], coverage: &str, title: &str) -> Rows {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(DDL).unwrap();
        db.execute_batch(COVERAGE_DDL).unwrap();
        db.execute_batch(IMPORT_DDL).unwrap();
        db.execute(
            "INSERT INTO history_coverage VALUES('private task',?)",
            [coverage],
        )
        .unwrap();
        db.execute(
            "INSERT INTO imported_chats VALUES('import:local','fingerprint',?,'{}','2026-01-01')",
            [title],
        )
        .unwrap();
        for (id, text) in messages {
            db.execute(
                "INSERT INTO chat_history(task_id,message_id,role,text,metadata) VALUES('private task',?1,'user',?2,'{}')",
                rusqlite::params![id, text],
            ).unwrap();
        }
        read(&db, Instant::now() + Duration::from_secs(3)).unwrap()
    }
    #[test]
    fn distinguishes_unequal_content_and_shared_order_from_insertions() {
        let base = snapshot(
            &[("a", "private note"), ("b", "b"), ("c", "c")],
            "app-received",
            "private import",
        );
        let original = snapshot(
            &[("x", "new"), ("a", "left change"), ("b", "b"), ("c", "c")],
            "legacy-partial",
            "private import",
        );
        let candidate = snapshot(
            &[("b", "b"), ("a", "right change"), ("c", "c")],
            "app-received",
            "private changed title",
        );
        let review = compare(Some(&base), Some(&original), Some(&candidate));
        assert!(review.contains("1 different changes on both sides"));
        assert!(review.contains(
            "Stored history coverage records: 1 identities; 0 unchanged, 1 original-only changes"
        ));
        assert!(review.contains("Saved imported conversation records: 1 identities; 0 unchanged, 0 original-only changes, 1 candidate-only changes"));
        assert!(!review.contains("private import") && !review.contains("private changed title"));
        assert!(review.contains("original 0, candidate 1"));
        assert!(review.contains("differ in shared-message order in 1 conversations"));
        assert!(!review.contains("private note") && !review.contains("private task"));
    }
}
