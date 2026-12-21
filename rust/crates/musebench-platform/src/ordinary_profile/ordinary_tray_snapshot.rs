use crate::native_background::{TrayMenu, TrayRow};
use std::collections::{BTreeMap, HashMap};

#[derive(Default, Clone)]
pub struct SavedTraySnapshot {
    pub menu: TrayMenu,
    projects: HashMap<String, String>,
}
impl SavedTraySnapshot {
    pub fn project(&self, task: &str) -> Option<&str> {
        self.projects.get(task).map(String::as_str)
    }
    pub fn read(
        profile: Arc<OrdinaryProfile>,
        enabled: bool,
        deadline: Instant,
    ) -> Result<Self, ProfileError> {
        let roots = OrdinarySourceRoots::prepare(profile)?;
        roots.read_chat_inventory_db(deadline,|db|{
            check_table(db,"activity_inbox","CREATE TABLE activity_inbox(id TEXT PRIMARY KEY,task_id TEXT NOT NULL,source TEXT NOT NULL,source_id TEXT NOT NULL,kind TEXT NOT NULL,at TEXT NOT NULL,read_at TEXT)")?;
            let mut unread_by_task:HashMap<String,Vec<String>>=HashMap::new();
            let mut unread=db.prepare("SELECT id,task_id FROM (SELECT id,task_id,read_at,at,rowid AS seq FROM activity_inbox ORDER BY at DESC,rowid DESC LIMIT 200) WHERE read_at IS NULL AND at >= strftime('%Y-%m-%dT%H:%M:%fZ','now','-30 days') ORDER BY at DESC,seq DESC")?;
            let mut rows=unread.query([])?;
            while let Some(r)=rows.next()?{
                let id:String=r.get(0)?;
                if id.len()==64&&id.bytes().all(|b|b.is_ascii_digit()||matches!(b,b'a'..=b'f')) {
                    unread_by_task.entry(r.get(1)?).or_default().push(id);
                }
            }
            let mut statement=db.prepare("SELECT t.value->>'$.id',t.value->>'$.title',t.value->>'$.projectId',p.json->>'$.name',t.value->>'$.updatedAt'
                FROM app a,json_each(a.json,'$.tasks') t JOIN projects p ON p.id=t.value->>'$.projectId'
                WHERE a.id=1 AND json_type(t.value,'$.archived') IS NOT 'true' LIMIT 25001")?;
            let mut rows=statement.query([])?;
            let mut menus:[BTreeMap<_,_>;2]=Default::default();
            let mut counts=[0usize;2];
            while let Some(r)=rows.next()?{
                if Instant::now()>=deadline || counts[0]+counts[1]>=25000{return Err(ReadError::Compatibility);}
                let task:String=r.get(0)?;let project:String=r.get(2)?;let updated:String=r.get(4)?;
                if !sortable_chat_timestamp(&updated)||task.is_empty()||task.len()>200||!task.is_ascii(){return Err(ReadError::Compatibility);}
                let activity=unread_by_task.remove(&task).unwrap_or_default();
                let i=usize::from(activity.is_empty());counts[i]+=1;
                let key=(std::cmp::Reverse(updated),task.clone());
                if menus[i].len()==20 {
                    if menus[i].last_key_value().is_some_and(|(end,_)|end<=&key){continue;}
                    menus[i].pop_last();
                }
                let label=|s:Option<String>,fallback,max|{
                    let v=s.filter(|v|!v.is_empty()).unwrap_or_else(||String::from(fallback));
                    let s=v.replace(|c:char|c<' '||c=='\u{7f}'," ");
                    let short:Vec<_>=s.trim().encode_utf16().take(max).collect();
                    String::from_utf16_lossy(&short).replace('&',"&&")
                };
                let title=label(r.get(1)?,"New chat",64);let name=label(r.get(3)?,"Project",28);
                menus[i].insert(key,(project,TrayRow{task_id:task,label:format!("{title} · {name}"),activity_ids:activity}));
            }
            let mut snapshot=Self::default();
            let [unread,recent]=menus;
            for (map,rows) in [(unread,&mut snapshot.menu.unread),(recent,&mut snapshot.menu.recent)]{
                for (p,row) in map.into_values(){snapshot.projects.insert(row.task_id.clone(),p);rows.push(row);}
            }
            snapshot.menu.unread_count=counts[0] as u32;
            snapshot.menu.unread_omitted=counts[0].saturating_sub(20) as u32;
            snapshot.menu.recent_omitted=counts[1].saturating_sub(20) as u32;
            snapshot.menu.background_enabled=enabled;
            Ok(snapshot)
        },|v|v.projects.values().cloned().collect())?.ok_or(ProfileError::MissingEntry)
    }
}
