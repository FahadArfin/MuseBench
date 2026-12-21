use chrono::{DateTime, Datelike, Days, Local, NaiveDate, TimeZone, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Deserialize)]
pub(super) struct Source {
    #[serde(rename="projectCount",default)]
    project_count: Option<usize>,
    #[serde(rename="reportedTokens", default)]
    reported_tokens: Option<u64>,
    #[serde(rename="reportCount", default)]
    report_count: usize,
    pub projects: Vec<Project>,
    tasks: Vec<Task>,
}
#[derive(Deserialize)]
pub(super) struct Project {
    pub id: String,
    pub name: String,
    #[serde(skip)]
    pub chats: usize,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Task {
    project_id: Option<String>,
    created_at: Option<String>,
    archived: bool,
    pinned: bool,
}
#[derive(Serialize)]
pub(super) struct Day {
    pub date: String,
    pub count: usize,
    pub future: bool,
}
#[derive(Serialize)]
pub(super) struct Week {
    pub date: String,
    pub count: usize,
    pub cumulative: usize,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Stats {
    pub total: usize,
    pub this_month: usize,
    pub longest: usize,
    pub current: usize,
    pub active_days: usize,
    pub days: Vec<Day>,
    pub weeks: Vec<Week>,
}
pub(super) struct Review {
    pub project_count:usize,
    pub ranked: Vec<Project>,
    pub pinned: usize,
    pub archived: usize,
    pub stats: Stats,
    pub tokens: Option<u64>,
    pub reports: usize,
}

pub(super) fn timestamp(value: &str) -> Option<DateTime<Local>> {
    // The controller writes toISOString(). Date-only strings follow JavaScript's UTC rule.
    DateTime::parse_from_rfc3339(value)
        .or_else(|_| DateTime::parse_from_rfc2822(value))
        .ok()
        .map(|t| t.with_timezone(&Local))
        .or_else(|| {
            let day = NaiveDate::parse_from_str(value, "%Y-%m-%d").ok()?;
            Some(
                Utc.from_utc_datetime(&day.and_hms_opt(0, 0, 0)?)
                    .with_timezone(&Local),
            )
        })
}

impl Review {
    pub(super) fn from_source(mut source: Source, now: DateTime<Local>) -> Option<Self> {
        let today = now.date_naive();
        let mut activity = BTreeMap::<NaiveDate, usize>::new();
        let mut project_counts = BTreeMap::new();
        let mut pinned = 0;
        let mut archived = 0;
        let mut this_month = 0;
        for task in &source.tasks {
            if let Some(project) = &task.project_id {
                *project_counts.entry(project).or_insert(0) += 1;
            }
            pinned += usize::from(task.pinned && !task.archived);
            archived += usize::from(task.archived);
            let Some(time) = task.created_at.as_deref().and_then(timestamp) else {
                continue;
            };
            if time > now {
                continue;
            }
            let date = time.date_naive();
            *activity.entry(date).or_insert(0) += 1;
            this_month += usize::from(date.year() == today.year() && date.month() == today.month());
        }
        for project in &mut source.projects {
            project.chats = project_counts.get(&project.id).copied().unwrap_or(0);
        }
        // The original showcase uses a stable sort with the controller's project order for ties.
        source.projects.sort_by_key(|p| std::cmp::Reverse(p.chats));
        let mut longest = 0;
        let mut previous = None;
        let mut streak = 0;
        for date in activity.keys() {
            streak = if previous == date.pred_opt() {
                streak + 1
            } else {
                1
            };
            longest = longest.max(streak);
            previous = Some(*date);
        }
        let mut current = 0;
        let mut cursor = if activity.contains_key(&today) {
            today
        } else {
            today.pred_opt()?
        };
        while activity.contains_key(&cursor) {
            current += 1;
            cursor = cursor.pred_opt()?;
        }
        let start = today.checked_sub_days(Days::new(
            364 + u64::from(today.weekday().num_days_from_sunday()),
        ))?;
        let mut days = Vec::with_capacity(371);
        for offset in 0..371 {
            let date = start.checked_add_days(Days::new(offset))?;
            days.push(Day {
                date: date.to_string(),
                count: activity.get(&date).copied().unwrap_or(0),
                future: date > today,
            });
        }
        let mut cumulative = 0;
        let weeks = days
            .chunks_exact(7)
            .map(|week| {
                let count = week.iter().map(|d| d.count).sum::<usize>();
                cumulative += count;
                Week {
                    date: week[0].date.clone(),
                    count,
                    cumulative,
                }
            })
            .collect();
        let stats = Stats {
            total: source.tasks.len(),
            this_month,
            longest,
            current,
            active_days: activity.len(),
            days,
            weeks,
        };
        Some(Self {
            project_count:source.project_count.unwrap_or(source.projects.len()),
            tokens: source.reported_tokens,
            reports: source.report_count,
            ranked: source.projects,
            pinned,
            archived,
            stats,
        })
    }
}
