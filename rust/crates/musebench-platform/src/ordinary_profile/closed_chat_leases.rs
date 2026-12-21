//! In-process grouping of independently reviewed chat executions.
//!
//! One group retains the same exclusive OS slot used by legacy execution.
//! Names here identify an already reviewed owner; they never grant access to a
//! task or replace the caller's source and transaction verification.
use super::*;
use std::sync::{Arc, Mutex, Weak};

const MAX_CHATS: usize = 4;

#[derive(Default)]
pub(in super::super) struct ChatOwners {
    group: Weak<Group>,
}

struct Group {
    roots: OrdinarySourceRoots,
    _slot: File,
    members: Mutex<Vec<Weak<Member>>>,
}

struct Member {
    group: Arc<Group>,
    workspace: Arc<OrdinaryModelWorkspace>,
    project: String,
    task: String,
    // Exact retained directory identities, from the authorized base to cwd.
    ancestry: Vec<Identity>,
}

#[derive(Clone)]
pub(in super::super) struct ChatLease(Arc<Member>);

#[derive(Clone)]
pub(in super::super) struct WeakChatLease(Weak<Member>);

/// Revalidate the original handle chain, including its base and each parent
/// relation. Identity comparison detects aliases without trusting path names.
fn ancestry(
    roots: &OrdinarySourceRoots,
    workspace: &OrdinaryModelWorkspace,
) -> Result<Vec<Identity>> {
    roots.check_model_workspace(workspace)?;
    let base = roots.handles.directories[1..=2]
        .iter()
        .find(|base| {
            if let Some(first) = workspace.held.first() {
                check_parent(&base.facts, &first.facts).is_ok()
            } else {
                normalized_path(&base.file, 0)
                    .ok()
                    .as_deref()
                    .zip(workspace.cwd.to_str())
                    .is_some_and(|(a, b)| same_path(a, b))
            }
        })
        .ok_or(Stale)?;
    let mut ids = Vec::with_capacity(workspace.held.len() + 1);
    ids.push(base.facts.identity);
    let mut parent = base;
    for child in &workspace.held {
        child.revalidate()?;
        check_parent(&parent.facts, &child.facts)?;
        ids.push(child.facts.identity);
        parent = child;
    }
    let actual = normalized_path(&parent.file, 0)?;
    if !workspace
        .cwd
        .to_str()
        .is_some_and(|cwd| same_path(&actual, cwd))
    {
        return Err(Stale);
    }
    Ok(ids)
}

fn overlaps(a: &[Identity], b: &[Identity]) -> bool {
    // A project's leaf appears in the other chain exactly when they are the
    // same directory or one is an ancestor of the other.
    a.last().is_none_or(|leaf| b.contains(leaf)) || b.last().is_none_or(|leaf| a.contains(leaf))
}

impl ChatLease {
    pub(in super::super) fn acquire(
        roots: &OrdinarySourceRoots,
        workspace: Arc<OrdinaryModelWorkspace>,
        project: &str,
        task: &str,
    ) -> Result<Self> {
        if !valid_id(project) || !valid_id(task) {
            return Err(Unsupported);
        }
        let ids = ancestry(roots, &workspace)?;
        let mut registry = roots.handles.chat_leases.lock().map_err(|_| Unknown)?;
        roots.revalidate()?;
        let group = match registry.group.upgrade() {
            Some(group) => {
                if !Arc::ptr_eq(&group.roots.handles, &roots.handles) {
                    return Err(Stale);
                }
                group
            }
            None => {
                let slot = super::exec_turn::offline_slot(roots)?;
                let group = Arc::new(Group {
                    roots: roots.clone(),
                    _slot: slot,
                    members: Mutex::new(Vec::new()),
                });
                registry.group = Arc::downgrade(&group);
                group
            }
        };
        let mut members = group.members.lock().map_err(|_| Unknown)?;
        members.retain(|member| member.strong_count() > 0);
        let mut live = Vec::with_capacity(members.len());
        for weak in members.iter() {
            if let Some(member) = weak.upgrade() {
                live.push(member);
            }
        }
        if live.len() >= MAX_CHATS {
            return Err(Unsupported);
        }
        for other in &live {
            if ancestry(roots, &other.workspace)? != other.ancestry {
                return Err(Stale);
            }
            if other.task == task || other.project == project || overlaps(&ids, &other.ancestry) {
                return Err(Unsupported);
            }
        }
        if ancestry(roots, &workspace)? != ids {
            return Err(Stale);
        }
        let member = Arc::new(Member {
            group: group.clone(),
            workspace,
            project: project.into(),
            task: task.into(),
            ancestry: ids,
        });
        members.push(Arc::downgrade(&member));
        drop(members);
        drop(registry);
        Ok(Self(member))
    }

    pub(in super::super) fn current(&self) -> bool {
        let member = &self.0;
        let Ok(registry) = member.group.roots.handles.chat_leases.lock() else {
            return false;
        };
        if !registry
            .group
            .upgrade()
            .is_some_and(|group| Arc::ptr_eq(&group, &member.group))
        {
            return false;
        }
        let Ok(members) = member.group.members.lock() else {
            return false;
        };
        let registered = members.iter().any(|weak| {
            weak.upgrade()
                .is_some_and(|other| Arc::ptr_eq(&other, member))
        });
        registered
            && ancestry(&member.group.roots, &member.workspace)
                .is_ok_and(|ids| ids == member.ancestry)
    }

    pub(in super::super) fn matches(
        &self,
        roots: &OrdinarySourceRoots,
        project: &str,
        task: &str,
    ) -> bool {
        Arc::ptr_eq(&self.0.group.roots.handles, &roots.handles)
            && self.0.project == project
            && self.0.task == task
            && self.current()
    }

    pub(in super::super) fn same_group(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0.group, &other.0.group) && self.current() && other.current()
    }

    pub(in super::super) fn target(&self) -> (&str, &str, &std::path::Path) {
        (&self.0.project, &self.0.task, &self.0.workspace.cwd)
    }

    pub(in super::super) fn active(&self) -> Result<Vec<(String, String)>> {
        if !self.current() {
            return Err(Stale);
        }
        let members = self.0.group.members.lock().map_err(|_| Unknown)?;
        let mut result = Vec::new();
        for member in members.iter().filter_map(Weak::upgrade) {
            if ancestry(&self.0.group.roots, &member.workspace)? != member.ancestry {
                return Err(Stale);
            }
            result.push((member.project.clone(), member.task.clone()));
        }
        Ok(result)
    }

    pub(in super::super) fn downgrade(&self) -> WeakChatLease {
        WeakChatLease(Arc::downgrade(&self.0))
    }
}

impl WeakChatLease {
    pub(in super::super) fn upgrade(&self) -> Option<ChatLease> {
        let lease = ChatLease(self.0.upgrade()?);
        lease.current().then_some(lease)
    }
}

#[cfg(test)]
pub(in super::super) fn legacy_slot(roots: &OrdinarySourceRoots) -> Result<File> {
    super::exec_turn::offline_slot(roots)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(volume: u64, file: u64) -> Identity {
        Identity { volume, file }
    }

    #[test]
    fn directory_identity_overlap_includes_ancestors_and_aliases() {
        let base = id(1, 1);
        let a = id(1, 2);
        let child = id(1, 3);
        let b = id(1, 4);
        assert!(overlaps(&[base, a], &[base, a]));
        assert!(overlaps(&[base, a], &[base, a, child]));
        assert!(overlaps(&[base, a, child], &[base, a]));
        assert!(!overlaps(&[base, a], &[base, b]));
        assert!(!overlaps(&[base, a], &[id(2, 1), id(2, 2)]));
        assert!(overlaps(&[], &[base]));
    }
}
