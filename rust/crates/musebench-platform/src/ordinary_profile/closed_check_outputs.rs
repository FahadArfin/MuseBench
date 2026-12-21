use super::*;
use musebench_core::history_find::LiteralQuery;

mod named_runs {
    include!("closed_named_action_history.rs");
}

const CAPTURE_LIMIT: usize = 1_048_576;
const PAGE: usize = 12_000;

#[derive(Clone, PartialEq, Eq)]
pub struct SavedOutputEntry {
    pub id: String,
    pub label: String,
    pub status: String,
    pub received: usize,
    pub length: usize,
    pub capture_truncated: bool,
    pub source_truncated: bool,
}
pub struct SavedOutputPage {
    pub id: String,
    pub offset: usize,
    pub units: Vec<u16>,
    pub readable_length: usize,
    pub display_text: String,
    pub found: Option<usize>,
}
pub struct SavedCheckOutputs {
    roots: OrdinarySourceRoots,
    workspace: OrdinaryModelWorkspace,
    project: String,
    task: String,
    file: Identity,
    stamp: DatabaseStamp,
    epoch: u64,
    items: Vec<SavedOutputEntry>,
    actions: Vec<named_runs::Run>,
}
impl SavedCheckOutputs {
    pub fn inspect(
        profile: Arc<OrdinaryProfile>,
        project: &str,
        task: &str,
        deadline: Instant,
    ) -> Result<Self> {
        let roots = OrdinarySourceRoots::prepare(profile)?;
        let (file, stamp, epoch, (root, items, actions)) = read_closed_db(&roots, deadline, |db| {
            let (selected, root) = history_tools::selected(db, project, task)?;
            let actions = named_runs::recent(&selected, project, task, &root);
            let mut statement = db.prepare("SELECT CASE WHEN length(CAST(id AS BLOB))<=2000 THEN id END,
                CASE WHEN length(CAST(label AS BLOB))<=800 THEN label END,
                CASE WHEN length(CAST(status AS BLOB))<=256 THEN status END,received,
                capture_truncated,source_truncated FROM captured_outputs WHERE task_id=?1 ORDER BY seq DESC LIMIT 32")?;
            let mut rows = statement.query([task])?;
            let mut items = Vec::new();
            while let Some(r) = rows.next()? {
                let id: String = r.get(0)?;
                let mut label: String = r.get(1)?;
                if let Some(nul) = label.find('\0') {
                    label.truncate(nul);
                }
                let status: String = r.get(2)?;
                let received = usize::try_from(r.get::<_, i64>(3)?).map_err(|_| Unsupported)?;
                if id.is_empty()
                    || id.contains('\0')
                    || status.contains('\0')
                    || id.encode_utf16().count() > 500
                    || label.encode_utf16().count() > 200
                    || status.is_empty()
                {
                    return Err(Unsupported);
                }
                items.push(SavedOutputEntry {
                    id,
                    label,
                    length: if status == "expired" {
                        0
                    } else {
                        received.min(CAPTURE_LIMIT)
                    },
                    status,
                    received,
                    capture_truncated: r.get(4)?,
                    source_truncated: r.get(5)?,
                });
            }
            Ok((root, items, actions))
        })?;
        let workspace = roots.hold_project_workspace(&root)?;
        let source = Self {
            roots,
            workspace,
            project: project.into(),
            task: task.into(),
            file,
            stamp,
            epoch,
            items,
            actions,
        };
        source.check()?;
        Ok(source)
    }
    fn check(&self) -> Result<()> {
        clean(&self.roots)?;
        self.roots.check_project_workspace(&self.workspace)?;
        let held = database_file(&self.roots, 1)?;
        check_regular(&held, self.file)?;
        if database_stamp(&held)? != self.stamp
            || self.roots.handles.code_write_epoch.load(Ordering::Acquire) != self.epoch
        {
            return Err(Stale);
        }
        Ok(())
    }
    pub fn items(&self) -> &[SavedOutputEntry] {
        &self.items
    }
    pub fn action_history(&self) -> impl ExactSizeIterator<Item = &str> {
        self.actions.iter().map(|run| run.label.as_str())
    }

    pub fn action_details(&self, index: usize) -> Result<String> {
        self.check()?;
        let run = self.actions.get(index).ok_or(Stale)?;
        Ok(run.details.clone())
    }
    pub fn read(
        &self,
        id: &str,
        offset: usize,
        query: &str,
        deadline: Instant,
    ) -> Result<SavedOutputPage> {
        if offset > CAPTURE_LIMIT || query.encode_utf16().count() > 200 {
            return Err(Unsupported);
        }
        let item = self.items.iter().find(|row| row.id == id).ok_or(Stale)?;
        self.check()?;
        let (file, stamp, epoch, text) = read_closed_db(&self.roots, deadline, |db| {
            history_tools::selected(db, &self.project, &self.task)?;
            db.query_row("SELECT body FROM captured_outputs WHERE task_id=?1 AND id=?2 AND length(CAST(body AS BLOB))<=4194304",
                params![self.task, id], |r| r.get::<_, String>(0)).optional()?.ok_or(Stale)
        })?;
        if file != self.file || stamp != self.stamp || epoch != self.epoch {
            return Err(Stale);
        }
        // The original node:sqlite TEXT reader stops at the first embedded NUL.
        // Its independently stored received count can still include the remaining bytes.
        let visible = text
            .split_once('\0')
            .map_or(text.as_str(), |(prefix, _)| prefix);
        let units: Vec<_> = visible.encode_utf16().collect();
        if units.len() > item.length {
            return Err(Unsupported);
        }
        let offset = offset.min(units.len());
        let found = if query.is_empty() {
            None
        } else {
            // A search string entered in the native UI cannot match a lone low surrogate.
            // When an original page splits a pair, exclude that single unit from the searchable suffix.
            let base = offset
                + usize::from(
                    units
                        .get(offset)
                        .is_some_and(|u| (0xDC00..=0xDFFF).contains(u)),
                );
            let suffix = String::from_utf16(&units[base..]).map_err(|_| Unsupported)?;
            LiteralQuery::new(query)
                .and_then(|q| q.find(&suffix, true, None).flatten())
                .map(|(at, _)| base + at)
        };
        let start = found.map_or(offset, |at| at.saturating_sub(80));
        let end = units.len().min(start + PAGE);
        // Keep the original JS page separately. Render a split emoji exactly once, on
        // the page containing its low surrogate, so GPUI always receives valid Unicode.
        let display_start = start.saturating_sub(usize::from(
            units
                .get(start)
                .is_some_and(|u| (0xDC00..=0xDFFF).contains(u)),
        ));
        let display_end = if end > start && (0xD800..=0xDBFF).contains(&units[end - 1]) {
            end - 1
        } else {
            end
        };
        let display_text =
            String::from_utf16(&units[display_start..display_end]).map_err(|_| Unsupported)?;
        let page = SavedOutputPage {
            id: id.into(),
            offset: start,
            readable_length: units.len(),
            units: units[start..end].to_vec(),
            display_text,
            found,
        };
        self.check()?;
        if Instant::now() >= deadline {
            return Err(Stale);
        }
        Ok(page)
    }
}
