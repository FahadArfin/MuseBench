use crate::ordinary_profile::SidebarSection;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

const PAGE: usize = 24;

#[derive(Clone)]
pub struct SidebarChat {
    pub id: String,
    pub project_id: String,
    pub project_name: String,
    pub title: String,
    pub updated_at: String,
    pub pinned: bool,
}
pub struct SidebarCollection {
    pub section: SidebarSection,
    pub rows: Vec<SidebarChat>,
    pub start: usize,
    pub total: usize,
    revision: [u8; 32],
}

impl SidebarCollection {
    pub fn containing(
        profile: Arc<OrdinaryProfile>,
        section: SidebarSection,
        position: usize,
        deadline: Instant,
    ) -> Result<Self, ProfileError> {
        Self::load(profile, section, None, position - position % PAGE, deadline)
    }
    pub fn more(&self) -> bool {
        self.start + self.rows.len() < self.total
    }
    pub fn open(
        profile: Arc<OrdinaryProfile>,
        section: SidebarSection,
        deadline: Instant,
    ) -> Result<Self, ProfileError> {
        Self::load(profile, section, None, 0, deadline)
    }
    pub fn page(
        &self,
        profile: Arc<OrdinaryProfile>,
        forward: bool,
        deadline: Instant,
    ) -> Result<Self, ProfileError> {
        let offset = if forward && self.more() {
            self.start.checked_add(PAGE)
        } else if !forward {
            self.start.checked_sub(PAGE)
        } else {
            None
        }
        .ok_or(ProfileError::InvalidRequest)?;
        Self::load(
            profile,
            self.section.clone(),
            Some(self.revision),
            offset,
            deadline,
        )
    }
    fn load(
        profile: Arc<OrdinaryProfile>,
        section: SidebarSection,
        revision: Option<[u8; 32]>,
        offset: usize,
        deadline: Instant,
    ) -> Result<Self, ProfileError> {
        let roots = OrdinarySourceRoots::prepare(profile)?;
        roots.read_projected_bootstrap_db(deadline,|db|{
            check_table(db,"tasks","CREATE TABLE tasks(id TEXT PRIMARY KEY,json TEXT NOT NULL)")?;
            let (key,project,pinned)=match &section{
                SidebarSection::Pinned=>("pinned".to_owned(),None,Some(true)),
                SidebarSection::Recents=>("recents".to_owned(),None,Some(false)),
                SidebarSection::Chats(p) if !p.is_empty() && p.len()<=800 && !p.contains('\0')=>
                    (format!("project:{p}"),Some(p.as_str()),None),
                _=>return Err(ReadError::Compatibility)
            };
            let mut statement=db.prepare(
                "WITH ranks AS MATERIALIZED (
                    SELECT x.value id,MAX(CAST(x.key AS INTEGER)) position
                    FROM app a,json_each(a.json,'$.sidebarOrder') s,json_each(CASE WHEN s.type='array' THEN s.value ELSE '[]' END) x
                    WHERE a.id=1 AND s.key=?1 AND x.type='text' GROUP BY x.value
                ), members AS MATERIALIZED (
                    SELECT j.value->>'$.id' id,j.value->>'$.projectId' owner,j.value->>'$.updatedAt' stamp,
                        coalesce(j.value->>'$.pinned',0) pinned,j.key ordinal,
                        COUNT(*) OVER(PARTITION BY j.value->>'$.id') copies
                    FROM app a,json_each(a.json,'$.tasks') j
                    WHERE a.id=1 AND octet_length(a.json)<=16777216 AND coalesce(j.value->>'$.archived',0)=0
                )
                SELECT m.id,m.owner,m.stamp,m.pinned,m.copies FROM members m LEFT JOIN ranks r USING(id)
                WHERE (?2 IS NULL OR m.owner=?2) AND (?3 IS NULL OR m.pinned=?3)
                ORDER BY r.position IS NULL,r.position,m.stamp DESC,m.ordinal"
            )?;
            let mut rows=statement.query(params![key,project,pinned])?;
            let mut digest=Sha256::new();
            let mut total=0;
            let mut visible=Vec::new();
            while let Some(row)=rows.next()?{
                if Instant::now()>=deadline{return Err(ReadError::Compatibility);}
                let id:String=row.get(0)?;
                let owner:String=row.get(1)?;
                let stamp:String=row.get(2)?;
                let pin:i64=row.get(3)?;
                if row.get::<_,i64>(4)?!=1 || !matches!(pin,0|1) || !sortable_chat_timestamp(&stamp)
                    || [&id,&owner].iter().any(|s|s.is_empty()||s.len()>800||s.contains('\0')){return Err(ReadError::Stale);}
                for value in [&id,&owner,&stamp]{
                    digest.update((value.len() as u64).to_le_bytes());
                    digest.update(value.as_bytes());
                }
                digest.update([pin as u8]);
                if total>=offset && visible.len()<PAGE{visible.push((id,owner,stamp,pin==1));}
                total+=1;
            }
            let actual:[u8;32]=digest.finalize().into();
            if revision.is_some_and(|v|v!=actual) || offset>0 && offset>=total{return Err(ReadError::Stale);}
            let mut budget=384*1024;
            let mut names=BTreeMap::new();
            let mut output=Vec::new();
            for (id,owner,stamp,pin) in visible{
                let row=snapshot_task_rows(db,&[json!(id)],Some(&owner),deadline,&mut budget)?
                    .pop().ok_or(ReadError::Stale)?;
                if row["updatedAt"]!=stamp || row["pinned"]!=pin {return Err(ReadError::Stale);}
                let name=names.entry(owner.clone()).or_insert_with(String::new);
                if name.is_empty(){
                    *name=db.query_row("SELECT json->>'$.name' FROM projects WHERE id=?1 AND id=json->>'$.id' AND octet_length(json)<=524288",
                        [&owner],|r|r.get(0))?;
                    if name.len()>4096{return Err(ReadError::Compatibility);}
                }
                let title=row["title"].as_str().filter(|v|v.len()<=4096).ok_or(ReadError::Compatibility)?;
                output.push(SidebarChat{id,project_id:owner,project_name:name.clone(),title:title.into(),updated_at:stamp,pinned:pin});
            }
            Ok(Self{section:section.clone(),rows:output,start:offset,total,revision:actual})
        },|page,_|{
            let mut ids:Vec<_>=page.rows.iter().map(|r|r.project_id.clone()).collect();
            if let SidebarSection::Chats(id)=&page.section {ids.push(id.clone());}
            Ok(ids)
        })?.ok_or(ProfileError::MissingEntry)
    }
}
