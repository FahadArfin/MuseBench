use std::collections::HashMap;
use std::time::{SystemTime, UNIX_EPOCH};

const DAY_MS: i64 = 86_400_000;
const KINDS: [&str; 4] = ["messages", "tools", "agents", "skills"];
pub const COVERAGE: &str = "Recorded Muse Code activity on this device. Earlier history and trimmed activity may be incomplete. Tool and skill dates use the parent turn start; agent counts are observed activity entries, not billing. Meta AI website and Work activity are not included.";

#[derive(Default, Debug, serde::Serialize)]
pub struct Counts {
    pub messages: u64,
    pub tools: u64,
    pub agents: u64,
    pub skills: u64,
}
impl Counts {
    fn record(&mut self, kind: usize) {
        match kind {
            0 => self.messages += 1,
            1 => self.tools += 1,
            2 => self.agents += 1,
            _ => self.skills += 1,
        }
    }
}
#[derive(Debug, serde::Serialize)]
pub struct Day {
    pub date: String,
    #[serde(flatten)]
    pub counts: Counts,
}
#[derive(Debug, serde::Serialize)]
pub struct Chat {
    pub id: String,
    pub title: String,
    #[serde(flatten)]
    pub counts: Counts,
    #[serde(skip)]
    project: String,
}
#[derive(Debug, serde::Serialize)]
pub struct NamedCount {
    pub name: String,
    pub count: u64,
}
#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedUsageAnalytics {
    pub days: u8,
    pub offset: u8,
    pub start: String,
    pub end: String,
    pub totals: Counts,
    pub daily: Vec<Day>,
    pub top_chats: Vec<Chat>,
    pub tools: Vec<NamedCount>,
    pub skills: Vec<NamedCount>,
    pub coverage: &'static str,
}

impl SavedUsageAnalytics {
    pub fn read(
        profile: Arc<OrdinaryProfile>,
        days: u8,
        offset: u8,
        deadline: Instant,
    ) -> Result<Self, ProfileError> {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| ProfileError::IdentityChanged)?;
        let millis = i64::try_from(now.as_millis()).map_err(|_| ProfileError::IdentityChanged)?;
        Self::read_at(profile, days, offset, millis, deadline)
    }
    pub(in super::super) fn read_at(
        profile: Arc<OrdinaryProfile>,
        days: u8,
        offset: u8,
        now: i64,
        deadline: Instant,
    ) -> Result<Self, ProfileError> {
        if !matches!(days, 7 | 30) || offset > 52 || !(0..253_402_214_400_000).contains(&now) {
            return Err(ProfileError::InvalidRequest);
        }
        OrdinarySourceRoots::prepare(profile)?
            .read_chat_inventory_db(
                deadline,
                |db| read_window(db, days, offset, now, deadline),
                |report| report.top_chats.iter().map(|c| c.project.clone()).collect(),
            )?
            .ok_or(ProfileError::MissingEntry)
    }
}

fn accumulate(labels: &mut HashMap<String, (usize, u64)>, label: &str) -> Result<(), ReadError> {
    if let Some((_, count)) = labels.get_mut(label) {
        *count += 1;
    } else {
        // Bound distinct names held for ranking independently of how many times each occurs.
        let first = labels.len();
        if first >= 250_000 { return Err(ReadError::Compatibility); }
        labels.insert(label.to_owned(), (first, 1));
    }
    Ok(())
}

fn ranked(labels: HashMap<String, (usize, u64)>) -> Vec<NamedCount> {
    let mut values: Vec<_> = labels.into_iter().collect();
    values.sort_unstable_by_key(|(_, (order, count))| (std::cmp::Reverse(*count), *order));
    values
        .into_iter()
        .take(20)
        .map(|(name, (_, count))| NamedCount { name, count })
        .collect()
}

fn read_window(
    db: &Connection,
    days: u8,
    offset: u8,
    now: i64,
    deadline: Instant,
) -> Result<SavedUsageAnalytics, ReadError> {
    check_table(
        db,
        "analytics_events",
        "CREATE TABLE analytics_events(task_id TEXT NOT NULL,event_id TEXT NOT NULL,kind TEXT NOT NULL,at TEXT NOT NULL,label TEXT NOT NULL,PRIMARY KEY(task_id,event_id,kind))",
    )?;
    check_table(
        db,
        "analytics_chats",
        "CREATE TABLE analytics_chats(task_id TEXT PRIMARY KEY,title TEXT NOT NULL)",
    )?;
    let end_ms = (now.div_euclid(DAY_MS) + 1 - i64::from(days) * i64::from(offset)) * DAY_MS;
    let start_ms = end_ms - i64::from(days) * DAY_MS;
    let mut iso = db.prepare("SELECT strftime('%Y-%m-%dT%H:%M:%fZ',?1/1000.0,'unixepoch')")?;
    let mut date = |millis: i64| iso.query_row([millis], |row| row.get::<_, String>(0));
    let start = date(start_ms)?;
    let end = date(end_ms - 1)?;
    let current = date(now)?;
    let exclusive = date(end_ms)?;
    let mut daily = Vec::with_capacity(days.into());
    for day in 0..days {
        let d = date(start_ms + i64::from(day) * DAY_MS)?;
        daily.push(Day {
            date: d[..10].to_owned(),
            counts: Counts::default(),
        });
    }
    // Only original task summaries establish membership. Never project message bodies or tool arguments.
    let mut members = HashMap::new();
    let mut admitted=db.prepare("SELECT r.value->>'$.id',r.value->>'$.projectId' FROM app,json_each(app.json,'$.tasks') r WHERE app.id=1 LIMIT 25001")?;
    let mut saved = admitted.query([])?;
    while let Some(r) = saved.next()? {
        let id: String = r.get(0)?;
        let project: String = r.get(1)?;
        if members.len() >= 25000
            || [id.as_str(), project.as_str()]
                .iter()
                .any(|v| v.is_empty() || v.len() > 4096 || v.contains('\0'))
            || members.insert(id, project).is_some()
        {
            return Err(ReadError::Stale);
        }
    }
    let mut statement=db.prepare("SELECT e.task_id,c.title,e.kind,e.at,e.label FROM analytics_events e JOIN analytics_chats c USING(task_id)
        WHERE e.at>=?1 AND e.at<?2 AND e.at<=?3 AND e.kind IN ('messages','tools','agents','skills') ORDER BY e.at,e.rowid")?;
    let mut rows = statement.query(params![start, exclusive, current])?;
    let mut totals = Counts::default();
    let mut chats: Vec<Chat> = Vec::new();
    let mut by_id = HashMap::new();
    let (mut tools, mut skills) = (HashMap::new(), HashMap::new());
    while let Some(row) = rows.next()? {
        if Instant::now() >= deadline {
            return Err(ReadError::Compatibility);
        }
        let id = row
            .get_ref(0)?
            .as_str()
            .map_err(|_| ReadError::Compatibility)?;
        let project = members.get(id).ok_or(ReadError::Stale)?;
        let title = row
            .get_ref(1)?
            .as_str()
            .map_err(|_| ReadError::Compatibility)?;
        let kind = row
            .get_ref(2)?
            .as_str()
            .map_err(|_| ReadError::Compatibility)?;
        let at = row
            .get_ref(3)?
            .as_str()
            .map_err(|_| ReadError::Compatibility)?;
        let label = row
            .get_ref(4)?
            .as_str()
            .map_err(|_| ReadError::Compatibility)?;
        if !sortable_chat_timestamp(at)
            || label.encode_utf16().count() > 160
            || title.encode_utf16().count() > 200
        {
            return Err(ReadError::Compatibility);
        }
        let k = KINDS
            .iter()
            .position(|name| *name == kind)
            .ok_or(ReadError::Compatibility)?;
        let index = daily
            .binary_search_by(|day| day.date.as_str().cmp(&at[..10]))
            .map_err(|_| ReadError::Compatibility)?;
        totals.record(k);
        daily[index].counts.record(k);
        let ix = *by_id.entry(id.to_owned()).or_insert_with(|| {
            let ix = chats.len();
            chats.push(Chat {
                id: id.to_owned(),
                project: project.clone(),
                // The original Node SQLite reader stops at a NUL in a TEXT result.
                title: title
                    .split_once('\0')
                    .map_or(title, |(before, _)| before)
                    .to_owned(),
                counts: Counts::default(),
            });
            ix
        });
        chats[ix].counts.record(k);
        match k {
            1 => accumulate(&mut tools, label)?,
            3 => accumulate(&mut skills, label)?,
            _ => {}
        }
    }
    chats.sort_by_key(|c| {
        (
            std::cmp::Reverse(c.counts.messages),
            std::cmp::Reverse(c.counts.tools),
        )
    });
    chats.truncate(50);
    Ok(SavedUsageAnalytics {
        days,
        offset,
        start,
        end,
        totals,
        daily,
        top_chats: chats,
        tools: ranked(tools),
        skills: ranked(skills),
        coverage: COVERAGE,
    })
}
