use super::{label, ChildInspectionView, VerifiedChildInspection};
use serde_json::{json, Value};

fn field(out: &mut Value, key: &str, value: Option<&str>) {
    if let Some(s) = value { out[key] = s.into(); }
}

impl VerifiedChildInspection {
    /// Projects the same reviewed read shown in the desktop onto the ordinary Code wire.
    /// A JS UTF-16 slice which ends between surrogates cannot be represented as a Rust string.
    pub fn public_data(&self, mut timestamp: impl FnMut(&str) -> Option<String>) -> Option<(ChildInspectionView, Value)> {
        let mut exact = true;
        let view = self.view(&mut exact);
        let mut session = json!({"sessionId":view.session_id});
        for (k,v) in [("kind",&view.kind),("status",&view.status),("modelId",&view.model),("providerId",&view.provider)] {
            field(&mut session,k,v.as_deref());
        }
        let mut history = json!({"mode":view.mode,"available":view.available,"shortened":view.shortened});
        field(&mut history,"reason",view.reason.as_deref());
        if view.available {
            history["totalItems"]=view.total.into();
            history["omittedItems"]=view.omitted.into();
        }
        let mut items=Vec::with_capacity(view.items.len());
        for item in &view.items {
            let mut row=json!({"itemId":item.item_id,"kind":item.kind});
            field(&mut row,"status",item.status.as_deref());
            field(&mut row,"tool",item.tool.as_deref());
            row["text"]=item.text.as_str().into();
            row["shortened"]=item.shortened.into();
            if let Some(value)=&item.recorded_at_source {row["recordedAt"]=timestamp(value)?.into();}
            items.push(row);
        }
        history["items"]=Value::Array(items);
        let tokens=view.tokens.map_or_else(||json!({}),|[prompt,output,total]|json!({"promptTokens":prompt,"outputTokens":output,"totalTokens":total}));
        let mut worktree=json!({});
        for k in ["baseCommit","headCommit","ownership","cleanupPolicy","cleanupState"]{
            field(&mut worktree,k,label(&self.original_read["worktree"][k],&mut exact).as_deref());
        }
        if let Some(flag)=self.original_read["worktree"]["parentDirtyExcluded"].as_bool(){worktree["parentDirtyExcluded"]=flag.into();}
        exact.then(|| (view,json!({"session":session,"history":history,"tokens":tokens,"worktree":worktree})))
    }
}
