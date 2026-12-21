mod saved_task_details {
    use super::*;
    include!("ordinary_saved_task_details.rs");
}

// A project page is a read-only projection. Visiting one does not change
// the persisted selected task, read a transcript or run a package script.
impl OrdinarySourceRoots {
    pub(crate) fn read_project_overview(
        &self, project:&str, archived:bool, start:usize, expected:Option<&str>, deadline:Instant,
    ) -> Result<Option<Value>,ProfileError> {
        const PAGE:usize = 48;
        if project.is_empty() || project.len()>800 || project.contains('\0') || start>100000
            || !start.is_multiple_of(PAGE) || start>0 && expected.is_none() {
            return Err(ProfileError::InvalidRequest);
        }
        self.read_bootstrap_project_db(project,deadline,|db| {
            use sha2::{Digest,Sha256};
            check_table(db,"tasks","CREATE TABLE tasks(id TEXT PRIMARY KEY,json TEXT NOT NULL)")?;
            let raw:String = db.query_row(
                "SELECT json FROM projects WHERE id=?1 AND length(CAST(json AS BLOB))<=524288
                 AND json_extract(json,'$.id')=id AND EXISTS(
                   SELECT 1 FROM app,json_each(app.json,'$.projects') p WHERE app.id=1
                   AND json_extract(p.value,'$.id')=?1 AND json_extract(p.value,'$.name')=json_extract(projects.json,'$.name'))",
                 [project],|r|r.get(0))?;
            let owner:Value=serde_json::from_str(&raw).map_err(|_|ReadError::Stale)?;
            let name=owner["name"].as_str().filter(|s|s.len()<=4096).ok_or(ReadError::Stale)?;
            let mut digest=Sha256::new();
            digest.update((raw.len() as u64).to_le_bytes());
            digest.update(raw.as_bytes());
            let mut scripts=Vec::new();
            if let Some(items)=owner["scripts"].as_object() {
                for (key,value) in items.iter().take(100) {
                    if let Some(command)=value.as_str() {
                        if key.len()<=512 && command.len()<=8192 { scripts.push((key,command)); }
                    }
                }
            }
            let mut stmt=db.prepare(
                "SELECT t.id,json_extract(t.json,'$.title'),json_extract(t.json,'$.updatedAt'),
                  coalesce(json_extract(t.json,'$.pinned'),0),coalesce(json_extract(t.json,'$.archived'),0),
                  coalesce(json_extract(t.json,'$.mode'),'manual'),json_extract(t.json,'$.acceptedRevision') IS NOT NULL,
                  json_extract(t.json,'$.id')=t.id AND json_extract(t.json,'$.projectId')=?1
                  AND json_extract(s.value,'$.title') IS json_extract(t.json,'$.title')
                  AND json_extract(s.value,'$.updatedAt') IS json_extract(t.json,'$.updatedAt')
                  AND coalesce(json_extract(s.value,'$.pinned'),0)=coalesce(json_extract(t.json,'$.pinned'),0)
                  AND coalesce(json_extract(s.value,'$.archived'),0)=coalesce(json_extract(t.json,'$.archived'),0)
                  ,t.rowid,coalesce(json_extract(t.json,'$.chatRelation.kind')='side',0)
                 FROM app a,json_each(a.json,'$.tasks') s LEFT JOIN tasks t
                    ON t.id=json_extract(s.value,'$.id') AND length(CAST(t.json AS BLOB))<=16777216
                 WHERE a.id=1 AND length(CAST(a.json AS BLOB))<=16777216 AND json_extract(s.value,'$.projectId')=?1
                 ORDER BY json_extract(s.value,'$.updatedAt') DESC,t.rowid DESC LIMIT 100001")?;
            let mut rows=stmt.query([project])?;
            let mut seen=std::collections::BTreeSet::new();
            let mut counts=[0usize;2];
            let mut items=Vec::new();
            // Prefer a pinned main thread, then the earliest active main thread.
            // Starting a side conversation must not promote it to project lead.
            let mut lead: Option<(bool, i64, Value)> = None;
            while let Some(row)=rows.next()? {
                if Instant::now()>=deadline || seen.len()>=100000 {return Err(ReadError::Compatibility);}
                let id:String=row.get(0)?;
                let title:String=row.get(1)?;
                let updated:String=row.get(2)?;
                let pinned:bool=row.get(3)?;
                let hidden:bool=row.get(4)?;
                let mode:String=row.get(5)?;
                let checkpoint:bool=row.get(6)?;
                if !row.get::<_,bool>(7)? || id.is_empty() || id.len()>800 || id.contains('\0')
                    || title.len()>4096 || updated.len()>128 || mode.len()>128 || !seen.insert(id.clone()) {
                    return Err(ReadError::Stale);
                }
                for v in [&id,&title,&updated,&mode] {
                    digest.update((v.len() as u64).to_le_bytes());
                    digest.update(v.as_bytes());
                }
                let side: bool = row.get(9)?;
                digest.update([pinned as u8,hidden as u8,checkpoint as u8,side as u8]);
                let n=&mut counts[hidden as usize];
                let ordinal: i64 = row.get(8)?;
                let lead_candidate = !hidden && !side && lead.as_ref().is_none_or(|(was_pinned, prior, _)| {
                    (pinned && !was_pinned) || (pinned == *was_pinned && ordinal < *prior)
                });
                let visible = hidden == archived && (start..start+PAGE).contains(n);
                if lead_candidate || visible {
                    let entry = json!({"id":id,"title":title,"projectId":project,"projectName":name,
                        "updatedAt":updated,"pinned":pinned,"archived":hidden,"mode":mode,"checkpoint":checkpoint,"side":side,"snippet":title});
                    if lead_candidate { lead = Some((pinned, ordinal, entry.clone())); }
                    if visible { items.push(entry); }
                }
                *n+=1;
            }
            let revision=format!("{:x}",digest.finalize());
            if expected.is_some_and(|r|r!=revision) || start>0 && start>=counts[archived as usize] {
                return Err(ReadError::Stale);
            }
            let remote = owner["repositoryUrl"].as_str().unwrap_or_default();
            let (repo, gitlab) = overview_repository_paths(remote);
            Ok(json!({"id":project,"name":name,"root":owner["root"],"repository":repo,"gitlab":gitlab,
                "branch":owner["branch"].as_str().filter(|s|s.len()<=512),"scripts":scripts,
                "lead":lead.map(|(_,_,entry)|entry),"counts":counts,"items":items,"start":start,"revision":revision}))
        })
    }
}

// Display paths only. Do not pass through arbitrary origins, credentials,
// query strings, or GitLab's /-/ routes as project identifiers.
fn overview_repository_paths(remote: &str) -> (Option<&str>, Option<&str>) {
    if remote.len() > 512 { return (None, None); }
    let (gitlab, raw) = if let Some(path) = remote.strip_prefix("https://github.com/") {
        (false, path)
    } else if let Some(path) = remote.strip_prefix("https://gitlab.com/")
        .or_else(|| remote.strip_prefix("git@gitlab.com:"))
        .or_else(|| remote.strip_prefix("ssh://git@gitlab.com/"))
    {
        (true, path)
    } else {
        return (None, None);
    };
    let raw = raw.strip_suffix('/').unwrap_or(raw);
    let path = raw.strip_suffix(".git").unwrap_or(raw);
    let depth = path.split('/').count();
    if path.len() > 240 || !(2..=if gitlab { 21 } else { 2 }).contains(&depth)
        || path.split('/').any(|part| {
            matches!(part, "" | "." | ".." | "-")
                || !part.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
                || gitlab && (part.starts_with(['.', '-']) || part.ends_with(['.', '-'])
                    || part.ends_with(".git") || part.ends_with(".atom"))
        })
    {
        return (None, None);
    }
    if gitlab { (None, Some(path)) } else { (Some(path), None) }
}

#[cfg(test)]
mod overview_remote_tests {
    use super::overview_repository_paths as paths;

    #[test]
    fn overview_only_projects_the_matching_provider_path() {
        assert_eq!(paths("https://github.com/org/Repo.git/"), (Some("org/Repo"), None));
        assert_eq!(paths("https://github.com/org/group/repo"), (None, None));
        for origin in ["https://gitlab.com/", "git@gitlab.com:", "ssh://git@gitlab.com/"] {
            assert_eq!(paths(&format!("{origin}Group/sub_group/lib-v1.2.git/")),
                (None, Some("Group/sub_group/lib-v1.2")));
        }
        assert_eq!(paths("https://gitlab.com/group/repo"), (None, Some("group/repo")));
    }

    #[test]
    fn overview_rejects_ambiguous_or_unbounded_remotes() {
        for remote in [
            "https://gitlab.com.attacker.test/a/b", "https://gitlab.com@other.test/a/b",
            "https://token@gitlab.com/a/b", "http://gitlab.com/a/b", "ssh://admin@gitlab.com/a/b",
            "https://gitlab.com/a/b/-/issues", "https://gitlab.com/a/../b", "https://gitlab.com/a//b",
            "https://gitlab.com/a/%2f/b", "https://gitlab.com/a/b?token=private",
            "https://gitlab.com/a/b#secret", "https://gitlab.com/a/.git", "https://gitlab.com/a",
            "https://gitlab.com/a/b.git.git", "https://gitlab.com/a/b//",
        ] {
            assert_eq!(paths(remote), (None, None));
        }
        assert_eq!(paths(&format!("https://gitlab.com/{}repo", "a/".repeat(21))), (None, None));
        assert_eq!(paths(&format!("https://gitlab.com/a/{}", "x".repeat(239))), (None, None));
    }
}
