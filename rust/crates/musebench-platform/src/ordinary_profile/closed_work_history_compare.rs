//! Bounded count-only comparisons of reviewed Work revisions and held heads.
use super::*;

fn summary(before: &Value, after: &Value) -> Option<String> {
    fn blocks(value: &Value) -> Option<(BTreeMap<String, Value>, Vec<String>)> {
        let mut map = BTreeMap::new();
        let mut order = Vec::new();
        for block in value["data"]["blocks"].as_array()? {
            let id = block["id"].as_str()?.to_owned();
            if map.insert(id.clone(), block.clone()).is_some() { return None; }
            order.push(id);
        }
        Some((map, order))
    }
    let (old, old_order) = blocks(before)?;
    let (new, new_order) = blocks(after)?;
    let added = new.keys().filter(|id| !old.contains_key(*id)).count();
    let removed = old.keys().filter(|id| !new.contains_key(*id)).count();
    let mut changed = 0;
    let mut text = 0;
    let mut cells = 0;
    for (id, left) in &old {
        if let Some(right) = new.get(id) {
            changed += usize::from(left != right);
            text += usize::from(left.get("text") != right.get("text") || left.get("runs") != right.get("runs"));
            if left["type"] == "table" && right["type"] == "table" {
                let a = left["rows"].as_array()?;
                let b = right["rows"].as_array()?;
                for i in 0..a.len().max(b.len()) {
                    let empty = Vec::new();
                    let x = a.get(i).and_then(Value::as_array).unwrap_or(&empty);
                    let y = b.get(i).and_then(Value::as_array).unwrap_or(&empty);
                    for j in 0..x.len().max(y.len()) { cells += usize::from(x.get(j) != y.get(j)); }
                }
            }
        }
    }
    let common_old: Vec<_> = old_order.iter().filter(|id| new.contains_key(*id)).collect();
    let common_new: Vec<_> = new_order.iter().filter(|id| old.contains_key(*id)).collect();
    Some(format!("Blocks added: {added} · removed: {removed} · changed: {changed}\nBlocks with text changes: {text}\nChanged table cells by position: {cells}\nBlock order changed: {}\nTitle changed: {}",
        if common_old != common_new { "Yes" } else { "No" }, if before["title"] != after["title"] { "Yes" } else { "No" }))
}

fn scene_summary(before: &Value, after: &Value, collection: &str, label: &str) -> Option<String> {
    fn surfaces<'a>(value: &'a Value, collection: &str) -> Option<(BTreeMap<String, &'a Value>, Vec<String>)> {
        let mut map = BTreeMap::new();
        let mut order = Vec::new();
        for surface in value["data"][collection].as_array()? {
            let id = surface["id"].as_str()?.to_owned();
            if map.insert(id.clone(), surface).is_some() { return None; }
            order.push(id);
        }
        Some((map, order))
    }
    let (old, old_order) = surfaces(before, collection)?;
    let (new, new_order) = surfaces(after, collection)?;
    let added = new.keys().filter(|id| !old.contains_key(*id)).count();
    let removed = old.keys().filter(|id| !new.contains_key(*id)).count();
    let changed = old.iter().filter(|(id, item)| new.get(*id).is_some_and(|next| next != *item)).count();
    let (mut nodes_added, mut nodes_removed, mut nodes_changed) = (0, 0, 0);
    for (id, left) in &old {
        let Some(right) = new.get(id) else { continue; };
        let make = |v: &Value| -> Option<BTreeMap<String, Value>> {
            let mut nodes = BTreeMap::new();
            for node in v["nodes"].as_array()? {
                if nodes.insert(node["id"].as_str()?.to_owned(), node.clone()).is_some() { return None; }
            }
            Some(nodes)
        };
        let a = make(left)?; let b = make(right)?;
        nodes_added += b.keys().filter(|key| !a.contains_key(*key)).count();
        nodes_removed += a.keys().filter(|key| !b.contains_key(*key)).count();
        nodes_changed += a.iter().filter(|(key, value)| b.get(*key).is_some_and(|next| next != *value)).count();
    }
    let common_old: Vec<_> = old_order.iter().filter(|id| new.contains_key(*id)).collect();
    let common_new: Vec<_> = new_order.iter().filter(|id| old.contains_key(*id)).collect();
    Some(format!("{label} added: {added} · removed: {removed} · changed: {changed}\nElements in retained {label}: added {nodes_added} · removed {nodes_removed} · changed {nodes_changed}\nOrder changed: {}\nTitle changed: {}",
        if common_old != common_new { "Yes" } else { "No" }, if before["title"] != after["title"] { "Yes" } else { "No" }))
}

fn timeline_summary(before: &Value, after: &Value, motion: bool) -> Option<String> {
    fn index<'a>(rows: &'a [Value]) -> Option<BTreeMap<&'a str, &'a Value>> {
        let mut out = BTreeMap::new();
        for row in rows { if out.insert(row["id"].as_str()?, row).is_some() { return None; } }
        Some(out)
    }
    let (parent, child, parent_label, child_label) = if motion {
        ("scenes", "tracks", "Scenes", "Tracks")
    } else { ("tracks", "clips", "Tracks", "Clips") };
    let old = index(before["data"][parent].as_array()?)?;
    let new = index(after["data"][parent].as_array()?)?;
    let added = new.keys().filter(|k| !old.contains_key(*k)).count();
    let removed = old.keys().filter(|k| !new.contains_key(*k)).count();
    let changed = old.iter().filter(|(k,v)| new.get(*k).is_some_and(|n| n != *v)).count();
    let (mut child_added, mut child_removed, mut child_changed, mut timing) = (0,0,0,0);
    for (id, a) in &old {
        let Some(b) = new.get(id) else { continue; };
        if motion && (a["startTicks"] != b["startTicks"] || a["durationTicks"] != b["durationTicks"]) { timing += 1; }
        let left = index(a[child].as_array()?)?;
        let right = index(b[child].as_array()?)?;
        child_added += right.keys().filter(|k| !left.contains_key(*k)).count();
        child_removed += left.keys().filter(|k| !right.contains_key(*k)).count();
        for (key, x) in &left {
            if let Some(y) = right.get(key) {
                child_changed += usize::from(*x != *y);
                if !motion && (x["start"] != y["start"] || x["duration"] != y["duration"]
                    || x["sourceIn"] != y["sourceIn"] || x["speed"] != y["speed"]) { timing += 1; }
                if motion {
                    let akeys = index(x["keyframes"].as_array()?)?;
                    let bkeys = index(y["keyframes"].as_array()?)?;
                    timing += akeys.iter().filter(|(k,v)| bkeys.get(*k).is_some_and(|n| v["tick"] != n["tick"])).count();
                }
            }
        }
    }
    Some(format!("{parent_label} added: {added} · removed: {removed} · changed: {changed}\n{child_label} in retained {parent_label}: added {child_added} · removed {child_removed} · changed {child_changed}\nTiming changes in retained items: {timing}\nTitle changed: {}",
        if before["title"] != after["title"] { "Yes" } else { "No" }))
}

// Report only bounded ordinal locations. IDs, text and media metadata never leave
// the held comparison. The existing preview independently revalidates its owner.
fn change_locations(before:&Value, after:&Value, kind:&str) -> Option<String> {
    let (field, label) = match kind {
        "document" => ("blocks", "Block"), "slides" => ("slides", "Slide"),
        "design" | "image" => ("artboards", "Artboard"),
        "motion" => ("scenes", "Scene"), "video" => ("tracks", "Track"), _ => return None,
    };
    let old=before["data"][field].as_array()?;
    let new=after["data"][field].as_array()?;
    let mut old_by_id=BTreeMap::new(); let mut new_by_id=BTreeMap::new();
    for (i,row) in old.iter().enumerate() {
        if old_by_id.insert(row["id"].as_str()?,(i,row)).is_some() {return None;}
    }
    for (i,row) in new.iter().enumerate() {
        if new_by_id.insert(row["id"].as_str()?,(i,row)).is_some() {return None;}
    }
    // Compare the relative order of retained document blocks. A mere insertion
    // or removal must not make every later block appear to have moved.
    let moved = if kind == "document" {
        let old_common: Vec<_> = old.iter().filter_map(|row| row["id"].as_str())
            .filter(|id| new_by_id.contains_key(*id)).collect();
        let new_positions: BTreeMap<_, _> = new.iter().filter_map(|row| row["id"].as_str())
            .filter(|id| old_by_id.contains_key(*id)).enumerate().map(|(i,id)|(id,i)).collect();
        old_common.into_iter().enumerate().filter_map(|(i,id)|
            (new_positions.get(id).copied() != Some(i)).then_some(id)).collect::<BTreeSet<_>>()
    } else { BTreeSet::new() };
    let mut shown=Vec::new(); let mut count=0usize;
    let mut push=|line:String| {count+=1; if shown.len()<20 {shown.push(line);}};
    for (i,row) in old.iter().enumerate() {
        let id=row["id"].as_str()?;
        match new_by_id.get(id) {
            None => push(format!("{label} {} in earlier revision: removed",i+1)),
            Some((j,next)) if row != *next => push(format!("{label} {} earlier → {} current: {}",i+1,j+1,if moved.contains(id) {"changed and moved"} else {"changed"})),
            Some((j,_)) if moved.contains(id) => push(format!("{label} {} earlier → {} current: moved",i+1,j+1)),
            _ => (),
        }
    }
    for (i,row) in new.iter().enumerate() {
        if !old_by_id.contains_key(row["id"].as_str()?) {push(format!("{label} {} in current revision: added",i+1));}
    }
    if count==0 {return Some("No changed locations in this collection.".into());}
    let mut result=shown.join("\n");
    if count>20 {result.push_str(&format!("\n{} more locations omitted.",count-20));}
    Some(result)
}

#[cfg(test)]
#[test]
fn locations_are_bounded_and_never_include_content_or_ids() {
    let old=serde_json::json!({"data":{"blocks":[{"id":"private-id","text":"secret"}]}});
    let mut rows=vec![serde_json::json!({"id":"private-id","text":"changed"})];
    for i in 0..25 {rows.push(serde_json::json!({"id":format!("new-{i}"),"text":"private"}));}
    let new=serde_json::json!({"data":{"blocks":rows}});
    let text=change_locations(&old,&new,"document").unwrap();
    assert!(text.contains("Block 1 earlier → 1 current: changed"));
    assert!(text.contains("6 more locations omitted"));
    assert!(!text.contains("secret") && !text.contains("private"));
    let slide=serde_json::json!({"data":{"slides":[{"id":"s","nodes":[]}]}});
    assert!(change_locations(&slide,&slide,"slides").unwrap().contains("No changed"));
}

#[cfg(test)]
#[test]
fn document_locations_report_reordering_without_false_moves_from_insertions() {
    let old=serde_json::json!({"data":{"blocks":[{"id":"a"},{"id":"b"}]}});
    let moved=serde_json::json!({"data":{"blocks":[{"id":"b"},{"id":"a"}]}});
    let inserted=serde_json::json!({"data":{"blocks":[{"id":"x"},{"id":"a"},{"id":"b"}]}});
    let text=change_locations(&old,&moved,"document").unwrap();
    assert!(text.contains("Block 1 earlier → 2 current: moved"));
    assert!(text.contains("Block 2 earlier → 1 current: moved"));
    let text=change_locations(&old,&inserted,"document").unwrap();
    assert!(text.contains("Block 1 in current revision: added"));
    assert!(!text.contains("moved"));
}
// The target is selected from the already validated earlier snapshot, never
// accepted as an arbitrary ID or page from the UI.
fn first_changed(before:&Value, after:&Value, field:&str) -> Option<String> {
    let old=before["data"][field].as_array()?;
    let new=after["data"][field].as_array()?;
    old.iter().find_map(|slide| {
        let id=slide["id"].as_str()?;
        let next=new.iter().find(|row|row["id"]==id);
        (next != Some(slide)).then(||id.to_owned())
    })
}

#[cfg(test)]
#[test]
fn slide_jump_targets_only_changed_or_removed_earlier_slides() {
    let old=serde_json::json!({"data":{"slides":[{"id":"a","nodes":[]},{"id":"b","nodes":[]}]}});
    let changed=serde_json::json!({"data":{"slides":[{"id":"a","nodes":[]},{"id":"b","nodes":[{"id":"n"}]}]}});
    assert_eq!(first_changed(&old,&changed,"slides").as_deref(),Some("b"));
    assert_eq!(first_changed(&old,&old,"slides"),None);
    let added=serde_json::json!({"data":{"slides":[{"id":"a","nodes":[]},{"id":"b","nodes":[]},{"id":"c","nodes":[]}]}});
    assert_eq!(first_changed(&old,&added,"slides"),None);
}

// An empty earlier block has no preview text page. Continue to the next
// changed block whose start can actually be projected instead of hiding it.
fn first_projectable_block(before:&Value, after:&Value, bytes:&[u8], id:&str, revision:u64) -> Option<String> {
    let current: BTreeMap<&str,&Value> = after["data"]["blocks"].as_array()?.iter()
        .map(|row| Some((row["id"].as_str()?,row))).collect::<Option<_>>()?;
    let mut attempts=0usize;
    before["data"]["blocks"].as_array()?.iter().find_map(|row| {
        let target=row["id"].as_str()?;
        if current.get(target).copied()==Some(row) || attempts>=20 {return None;}
        attempts+=1;
        musebench_core::work::document_preview::page_for_block(bytes,id,revision,target).map(|_|target.to_owned())
    })
}

#[cfg(test)]
#[test]
fn first_empty_changed_block_does_not_hide_later_projectable_change() {
    let mut before:Value=serde_json::from_slice(include_bytes!("../../../../../test/fixtures/rust-work-golden-supported-v2/projects/document.json")).unwrap();
    before["data"]["blocks"][0]["runs"][0]["text"]=serde_json::json!("");
    let mut after=before.clone();
    after["data"]["blocks"][0]["runs"][0]["text"]=serde_json::json!("new");
    after["data"]["blocks"][1]["rows"][0][0]=serde_json::json!("changed");
    let bytes=serde_json::to_vec(&before).unwrap();
    assert_eq!(first_projectable_block(&before,&after,&bytes,"8376e721-6f65-4a61-8079-533bad8cf79e",0).as_deref(),Some("table"));
}

impl OrdinaryWorkLibrary {
    /// Compare a listed retained revision to the exact currently reviewed head.
    pub fn compare_document_version(&mut self, id: &str, head: u64, revision: u64) -> Result<(String, bool)> {
        if let Some(reviewed)=self.viewed.as_mut().and_then(|v|v.versions.as_mut()) { reviewed.compare_slide=None; }
        let scope = self.current_revision(id, head)?;
        if !matches!(scope.kind.as_str(), "document" | "slides" | "design" | "image" | "motion" | "video") || revision >= head { return Err(Rejected); }
        let old = self.historical_file(id, &scope, revision)?;
        let before: Value = serde_json::from_slice(&old.bytes).map_err(|_| Compatibility)?;
        let after: Value = serde_json::from_slice(&scope.snapshot.bytes).map_err(|_| Compatibility)?;
        musebench_core::work::validate_work_document(&after).map_err(|_| Compatibility)?;
        let mut result = match scope.kind.as_str() {
            "document" => summary(&before, &after),
            "slides" => scene_summary(&before, &after, "slides", "Slides"),
            "design" | "image" => scene_summary(&before, &after, "artboards", "Artboards"),
            "motion" => timeline_summary(&before, &after, true),
            "video" => timeline_summary(&before, &after, false),
            _ => None,
        }.ok_or(Compatibility)?;
        let locations = change_locations(&before, &after, &scope.kind).ok_or(Compatibility)?;
        result.push_str("\n\nChanged locations (up to 20):\n");
        result.push_str(&locations);
        let slide = match scope.kind.as_str() {
            "slides" => first_changed(&before,&after,"slides"),
            "document" => first_projectable_block(&before,&after,&old.bytes,id,revision),
            _ => None,
        };
        let fresh = self.current_revision(id, head)?;
        if fresh.sha != scope.sha || fresh.snapshot.bytes != scope.snapshot.bytes { return Err(Rejected); }
        let can_jump=slide.is_some();
        let reviewed=self.viewed.as_mut().and_then(|v|v.versions.as_mut()).filter(|v|v.hash==scope.sha).ok_or(Rejected)?;
        reviewed.compare_slide=slide.map(|id|(revision,id));
        Ok((result,can_jump))
    }
    /// Reopen the first changed earlier slide issued by the current comparison.
    pub fn preview_compared_slide(&mut self, id:&str, head:u64, revision:u64) -> Result<WorkVersionText> {
        let scope=self.current_revision(id,head)?;
        if !matches!(scope.kind.as_str(),"slides"|"document") {return Err(Rejected);}
        let target=self.viewed.as_ref().and_then(|v|v.versions.as_ref())
            .filter(|v|v.hash==scope.sha).and_then(|v|v.compare_slide.as_ref())
            .filter(|(n,_)|*n==revision).map(|(_,id)|id.clone()).ok_or(Rejected)?;
        let file=self.historical_file(id,&scope,revision)?;
        let (index, page)=if scope.kind=="slides" {
            let view=musebench_core::work::creative_preview::from_snapshot(
                &file.bytes,id,"slides",revision,0,0,None,Some(&target)).ok_or(Compatibility)?;
            if view.slide_id.as_deref()!=Some(target.as_str()) {return Err(Rejected);}
            (view.text_index,view.page)
        } else {
            let index=musebench_core::work::document_preview::page_for_block(&file.bytes,id,revision,&target).ok_or(Rejected)?;
            let page=musebench_core::work::document_preview::from_snapshot(&file.bytes,id,revision,index,0).ok_or(Compatibility)?;
            (index,page)
        };
        let fresh=self.current_revision(id,head)?;
        if fresh.sha!=scope.sha || fresh.snapshot.bytes!=scope.snapshot.bytes {return Err(Rejected);}
        let reviewed=self.viewed.as_mut().and_then(|v|v.versions.as_mut()).filter(|v|v.hash==scope.sha).ok_or(Rejected)?;
        reviewed.text=Some((revision,index+usize::from(page.more_text)));
        Ok(WorkVersionText {title:page.title,text:page.text,index,more:page.more_text})
    }

}

#[cfg(test)]
#[test]
fn counts_structural_and_text_changes() {
    let before = serde_json::json!({"title":"Before","data":{"blocks":[{"id":"a","text":"old"},{"id":"b","text":"same"}]}});
    let after = serde_json::json!({"title":"After","data":{"blocks":[{"id":"b","text":"same"},{"id":"a","text":"new"},{"id":"c","text":"added"}]}});
    let result = summary(&before, &after).unwrap();
    assert!(result.contains("added: 1 · removed: 0 · changed: 1"));
    assert!(result.contains("text changes: 1"));
    assert!(result.contains("order changed: Yes"));
    let duplicate = serde_json::json!({"title":"Bad","data":{"blocks":[{"id":"a"},{"id":"a"}]}});
    assert!(summary(&duplicate, &after).is_none());
    assert!(summary(&before, &before).unwrap().contains("added: 0 · removed: 0 · changed: 0"));
}

#[cfg(test)]
#[test]
fn counts_table_cells_and_scene_elements() {
    let table = |cell| serde_json::json!({"title":"T","data":{"blocks":[{"id":"a","type":"table","rows":[[cell,"same"]]}]}});
    assert!(summary(&table("old"), &table("new")).unwrap().contains("Changed table cells by position: 1"));
    for (key, label) in [("slides", "Slides"), ("artboards", "Artboards")] {
        let before = serde_json::json!({"title":"T","data":{(key):[{"id":"one","nodes":[{"id":"n","x":1}]}]}});
        let after = serde_json::json!({"title":"T","data":{(key):[{"id":"one","nodes":[{"id":"n","x":2},{"id":"m"}]},{"id":"two","nodes":[]}]}});
        let result = scene_summary(&before, &after, key, label).unwrap();
        assert!(result.contains(&format!("{label} added: 1 · removed: 0 · changed: 1")));
        assert!(result.contains("added 1 · removed 0 · changed 1"));
    }
}

#[cfg(test)]
#[test]
fn counts_motion_and_video_timing_without_content() {
    let motion = |tick| serde_json::json!({"title":"T","data":{"scenes":[{"id":"s","startTicks":0,"durationTicks":10,"tracks":[{"id":"t","keyframes":[{"id":"k","tick":tick}]}]}]}});
    let result = timeline_summary(&motion(1), &motion(2), true).unwrap();
    assert!(result.contains("Timing changes in retained items: 1"));
    let video = |start| serde_json::json!({"title":"T","data":{"tracks":[{"id":"v","clips":[{"id":"c","start":start,"duration":5,"sourceIn":0,"speed":1,"text":"private"}]}]}});
    let result = timeline_summary(&video(1), &video(2), false).unwrap();
    assert!(result.contains("Timing changes in retained items: 1"));
    assert!(!result.contains("private"));
}
